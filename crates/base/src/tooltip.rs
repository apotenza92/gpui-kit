use std::{rc::Rc, time::Duration};

use gpui::{
    AnyElement, AnyView, App, Bounds, Context, DispatchPhase, Div, ElementId, InteractiveElement,
    IntoElement, MouseExitEvent, MouseMoveEvent, ParentElement, Pixels, Render, RenderOnce, Role,
    Size, Stateful, StatefulInteractiveElement, Styled, Task, Window, canvas, deferred, div,
    prelude::FluentBuilder as _, px,
};

use crate::{Placement, Positioner};

const TOOLTIP_PRIORITY: usize = 200;
const WINDOW_MARGIN: Pixels = px(4.);
const GRACE_PERIOD: Duration = Duration::from_millis(300);
const SHOW_DELAY: Duration = Duration::from_millis(500);

type TooltipBuilder = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;
type TooltipRenderer = Rc<dyn Fn(AnyView, TooltipTransition, &mut Window, &mut App) -> AnyElement>;

/// An unstyled tooltip popup.
///
/// This corresponds to Base UI's `Tooltip.Popup`: it owns the accessible
/// tooltip role and accepts application-owned content and presentation.
#[derive(IntoElement)]
pub struct Tooltip {
    base: Stateful<Div>,
}

impl Tooltip {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            base: div().id(id).role(Role::Tooltip),
        }
    }
}

impl Styled for Tooltip {
    fn style(&mut self) -> &mut gpui::StyleRefinement {
        self.base.style()
    }
}

impl ParentElement for Tooltip {
    fn extend(&mut self, children: impl IntoIterator<Item = AnyElement>) {
        self.base.extend(children);
    }
}

impl RenderOnce for Tooltip {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.base
    }
}

/// Content requested by a tooltip trigger.
#[derive(Clone)]
pub struct TooltipRequest {
    build: TooltipBuilder,
    trigger_bounds: Bounds<Pixels>,
    preferred_placement: Option<Placement>,
}

impl TooltipRequest {
    pub fn new(
        trigger_bounds: Bounds<Pixels>,
        build: impl Fn(&mut Window, &mut App) -> AnyView + 'static,
    ) -> Self {
        Self {
            build: Rc::new(build),
            trigger_bounds,
            preferred_placement: None,
        }
    }

    pub fn placement(mut self, placement: Placement) -> Self {
        self.preferred_placement = Some(placement);
        self
    }
}

/// Presentation transition requested by the Base tooltip lifecycle.
#[derive(Clone, Copy, Debug)]
pub enum TooltipTransition {
    Enter {
        epoch: usize,
    },
    Switch {
        epoch: usize,
        previous: Bounds<Pixels>,
        current: Bounds<Pixels>,
    },
}

/// Per-window tooltip provider and overlay.
pub struct TooltipOverlay {
    content: Option<TooltipRequest>,
    /// The trigger whose tooltip waits for the show delay.
    pending_bounds: Option<Bounds<Pixels>>,
    previous_bounds: Option<Bounds<Pixels>>,
    epoch: usize,
    had_recent_tooltip: bool,
    animation_epoch: usize,
    is_switching: bool,
    show_task: Option<Task<()>>,
    hide_task: Option<Task<()>>,
    renderer: TooltipRenderer,
    /// The window's size when the trigger asked; a resize lays the window
    /// out again, so the tooltip hides.
    viewport_size: Option<Size<Pixels>>,
    /// Whether the trigger reported its paint since it asked
    /// ([`Self::note_trigger_painted`]), and whether it did in the frame
    /// being drawn.
    trigger_reports_paint: bool,
    trigger_painted: bool,
}

impl TooltipOverlay {
    pub fn new() -> Self {
        Self {
            content: None,
            pending_bounds: None,
            previous_bounds: None,
            epoch: 0,
            had_recent_tooltip: false,
            animation_epoch: 0,
            is_switching: false,
            show_task: None,
            hide_task: None,
            renderer: Rc::new(|view, _, _, _| div().child(view).into_any_element()),
            viewport_size: None,
            trigger_reports_paint: false,
            trigger_painted: false,
        }
    }

    pub fn render_with(
        mut self,
        renderer: impl Fn(AnyView, TooltipTransition, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        self.renderer = Rc::new(renderer);
        self
    }

    fn next_epoch(&mut self) -> usize {
        self.epoch += 1;
        self.epoch
    }

    pub fn request_show(
        &mut self,
        content: TooltipRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hide_task = None;
        self.viewport_size = Some(window.viewport_size());
        self.trigger_reports_paint = false;
        self.trigger_painted = false;
        let was_visible = self.content.is_some();
        if was_visible || self.had_recent_tooltip {
            self.previous_bounds = self.content.as_ref().map(|content| content.trigger_bounds);
            self.content = Some(content);
            self.pending_bounds = None;
            self.show_task = None;
            self.is_switching = was_visible;
            self.animation_epoch += 1;
            cx.notify();
            return;
        }

        let epoch = self.next_epoch();
        self.pending_bounds = Some(content.trigger_bounds);
        self.show_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SHOW_DELAY).await;
            let _ = this.update_in(cx, |this, _, cx| {
                if this.epoch == epoch {
                    this.pending_bounds = None;
                    this.content = Some(content);
                    this.previous_bounds = None;
                    this.is_switching = false;
                    this.animation_epoch += 1;
                    cx.notify();
                }
            });
        }));
    }

    /// Hides the tooltip after a grace period, unless a trigger is hovered
    /// again first.
    pub fn request_hide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_task = None;
        self.pending_bounds = None;
        if self.content.is_none() {
            return;
        }
        let epoch = self.next_epoch();
        self.had_recent_tooltip = true;
        self.hide_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(GRACE_PERIOD).await;
            let _ = this.update_in(cx, |this, _, cx| {
                if this.epoch == epoch {
                    this.content = None;
                    this.previous_bounds = None;
                    this.had_recent_tooltip = false;
                    cx.notify();
                }
            });
        }));
    }

    /// Hides the tooltip when the pointer leaves the trigger at
    /// `trigger_bounds`.
    ///
    /// Between two adjacent triggers, the pointer can enter the next trigger
    /// in the same event that it leaves this one, and the next trigger's
    /// request can come first. If so, the tooltip now belongs to that trigger,
    /// which is still under the pointer, and this request does nothing.
    pub fn request_hide_from(
        &mut self,
        trigger_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pointer = window.mouse_position();
        let taken_over =
            |bounds: Bounds<Pixels>| bounds != trigger_bounds && bounds.contains(&pointer);
        let requested = self
            .content
            .as_ref()
            .map(|content| content.trigger_bounds)
            .or(self.pending_bounds);
        if requested.is_some_and(taken_over) {
            return;
        }
        self.request_hide(window, cx);
    }

    /// Hides the tooltip, or drops the one waiting to show, once the
    /// pointer is outside its trigger. A trigger that is removed or moved
    /// while the pointer is over it sends no hover end, so the pointer's
    /// next move checks the trigger's last bounds here.
    pub fn hide_if_pointer_left(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pointer = window.mouse_position();
        let trigger = self
            .content
            .as_ref()
            .map(|content| content.trigger_bounds)
            .or(self.pending_bounds);
        if self.hide_task.is_none() && trigger.is_some_and(|bounds| !bounds.contains(&pointer)) {
            self.request_hide(window, cx);
        }
    }

    /// The bounds of the trigger whose tooltip shows or waits to show.
    fn trigger_bounds(&self) -> Option<Bounds<Pixels>> {
        self.content
            .as_ref()
            .map(|content| content.trigger_bounds)
            .or(self.pending_bounds)
    }

    /// Whether a tooltip shows or waits to show.
    pub fn is_active(&self) -> bool {
        self.trigger_bounds().is_some()
    }

    /// Records that a trigger painted at `bounds` in the frame being drawn.
    /// A trigger calls it each time it is laid out. Once its trigger has
    /// reported, a frame that does not paint it where it asked from (it is
    /// no longer drawn, or it moved) hides the tooltip.
    pub fn note_trigger_painted(&mut self, bounds: Bounds<Pixels>) {
        if self.trigger_bounds() == Some(bounds) {
            self.trigger_reports_paint = true;
            self.trigger_painted = true;
        }
    }

    /// After each frame drawn while a tooltip shows or waits to show: hides
    /// it when the window changed size, or when its trigger reports its
    /// paint and was not painted where it asked from.
    fn check_drawn_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_active() {
            return;
        }
        let resized = self
            .viewport_size
            .is_some_and(|size| size != window.viewport_size());
        let trigger_gone = self.trigger_reports_paint && !self.trigger_painted;
        self.trigger_painted = false;
        if resized || trigger_gone {
            self.hide(cx);
        }
    }

    pub fn hide(&mut self, cx: &mut Context<Self>) {
        let changed = self.content.is_some()
            || self.previous_bounds.is_some()
            || self.had_recent_tooltip
            || self.show_task.is_some()
            || self.hide_task.is_some();
        self.content = None;
        self.pending_bounds = None;
        self.previous_bounds = None;
        self.had_recent_tooltip = false;
        self.is_switching = false;
        self.show_task = None;
        self.hide_task = None;
        self.viewport_size = None;
        self.trigger_reports_paint = false;
        self.trigger_painted = false;
        if changed {
            cx.notify();
        }
    }
}

impl Default for TooltipOverlay {
    fn default() -> Self {
        Self::new()
    }
}

impl Render for TooltipOverlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // While a tooltip shows or waits to show, each pointer move checks
        // that the pointer is still over its trigger, the pointer leaving
        // the window hides it, and after each frame drawn the trigger and
        // the window's size are checked.
        let pointer_check = self.is_active().then(|| {
            let overlay = cx.entity().downgrade();
            canvas(
                |_, _, _| {},
                move |_, _, window, cx| {
                    let moved = overlay.clone();
                    window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
                        if phase != DispatchPhase::Bubble {
                            return;
                        }
                        let _ = moved.update(cx, |overlay, cx| {
                            overlay.hide_if_pointer_left(window, cx);
                        });
                    });
                    let exited = overlay.clone();
                    window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
                        if phase != DispatchPhase::Bubble {
                            return;
                        }
                        let _ = exited.update(cx, |overlay, cx| overlay.hide(cx));
                    });
                    let drawn = overlay.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = drawn.update(cx, |overlay, cx| {
                            overlay.check_drawn_frame(window, cx);
                        });
                    });
                },
            )
        });
        let Some(content) = self.content.as_ref() else {
            return div().children(pointer_check).into_any_element();
        };
        let view = (content.build)(window, cx);
        let transition = match (self.is_switching, self.previous_bounds) {
            (true, Some(previous)) => TooltipTransition::Switch {
                epoch: self.animation_epoch,
                previous,
                current: content.trigger_bounds,
            },
            _ => TooltipTransition::Enter {
                epoch: self.animation_epoch,
            },
        };
        let rendered = (self.renderer)(view, transition, window, cx);
        let rendered = deferred(
            TooltipPositioner::new(content.trigger_bounds)
                .when_some(content.preferred_placement, |this, placement| {
                    this.placement(placement)
                })
                .child(rendered),
        )
        .with_priority(TOOLTIP_PRIORITY)
        .into_any_element();
        div()
            .child(rendered)
            .children(pointer_check)
            .into_any_element()
    }
}

/// An unstyled tooltip positioner with viewport-aware flipping and clamping.
///
/// This is a tooltip-named view of [`crate::Positioner`]'s side placement. It
/// adds no element of its own; the shared positioner is what gets rendered.
pub struct TooltipPositioner(Positioner);

impl TooltipPositioner {
    pub fn new(trigger_bounds: Bounds<Pixels>) -> Self {
        Self(Positioner::side(trigger_bounds).margin(WINDOW_MARGIN))
    }

    pub fn placement(mut self, placement: Placement) -> Self {
        self.0 = self.0.placement(placement);
        self
    }
}

impl ParentElement for TooltipPositioner {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.0.extend(elements);
    }
}

impl IntoElement for TooltipPositioner {
    type Element = Positioner;

    fn into_element(self) -> Self::Element {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext as _, point, size};

    fn bounds(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
    }

    #[gpui::test]
    fn provider_owns_grace_switch_and_dismiss(cx: &mut gpui::TestAppContext) {
        let state = cx.update(|cx| cx.new(|_| TooltipOverlay::new()));
        let cx = cx.add_empty_window();
        cx.update(|window, cx| {
            state.update(cx, |tooltip, cx| {
                tooltip.had_recent_tooltip = true;
                tooltip.request_show(
                    TooltipRequest::new(bounds(0., 0., 20., 20.), |_, _| {
                        panic!("content is not rendered by this lifecycle test")
                    }),
                    window,
                    cx,
                );
            });
        });
        cx.update(|_, cx| assert!(state.read(cx).content.is_some()));

        cx.update(|_, cx| {
            state.update(cx, |tooltip, cx| tooltip.hide(cx));
        });
        cx.update(|_, cx| assert!(state.read(cx).content.is_none()));
    }

    #[gpui::test]
    fn leaving_a_trigger_keeps_the_adjacent_triggers_tooltip(cx: &mut gpui::TestAppContext) {
        let first = bounds(0., 0., 20., 20.);
        let next = bounds(20., 0., 20., 20.);
        let request = |bounds| {
            TooltipRequest::new(bounds, |_, _| {
                panic!("content is not rendered by this lifecycle test")
            })
        };
        let state = cx.update(|cx| cx.new(|_| TooltipOverlay::new()));
        let cx = cx.add_empty_window();

        // A shown tooltip: the pointer moves onto the next trigger, which
        // asks first, then the first trigger reports that the pointer left.
        cx.update(|window, cx| {
            state.update(cx, |tooltip, cx| {
                tooltip.had_recent_tooltip = true;
                tooltip.request_show(request(first), window, cx);
            });
        });
        cx.simulate_mouse_move(point(px(30.), px(10.)), None, gpui::Modifiers::default());
        cx.update(|window, cx| {
            state.update(cx, |tooltip, cx| {
                tooltip.request_show(request(next), window, cx);
                tooltip.request_hide_from(first, window, cx);
            });
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            let tooltip = state.read(cx);
            assert_eq!(
                tooltip.content.as_ref().map(|c| c.trigger_bounds),
                Some(next)
            );
            assert!(tooltip.hide_task.is_none());
        });

        // A tooltip that waits for the show delay is not cancelled either.
        cx.update(|window, cx| {
            state.update(cx, |tooltip, cx| {
                tooltip.hide(cx);
                tooltip.request_show(request(next), window, cx);
                tooltip.request_hide_from(first, window, cx);
            });
        });
        cx.update(|_, cx| {
            let tooltip = state.read(cx);
            assert!(tooltip.show_task.is_some());
            assert_eq!(tooltip.pending_bounds, Some(next));
        });

        // When the pointer leaves the trigger that owns the tooltip, the
        // request ends.
        cx.simulate_mouse_move(point(px(100.), px(100.)), None, gpui::Modifiers::default());
        cx.update(|window, cx| {
            state.update(cx, |tooltip, cx| {
                tooltip.request_hide_from(next, window, cx)
            });
        });
        cx.update(|_, cx| {
            let tooltip = state.read(cx);
            assert!(tooltip.show_task.is_none());
            assert!(tooltip.pending_bounds.is_none());
        });
    }

    /// A window whose view is the overlay, with a tooltip shown for the
    /// trigger at `trigger` under the pointer.
    fn shown_tooltip(
        trigger: Bounds<Pixels>,
        cx: &mut gpui::TestAppContext,
    ) -> (gpui::Entity<TooltipOverlay>, &mut gpui::VisualTestContext) {
        let (state, cx) = cx.add_window_view(|_, _| TooltipOverlay::new());
        cx.simulate_mouse_move(point(px(10.), px(10.)), None, gpui::Modifiers::default());
        cx.update(|window, cx| {
            state.update(cx, |tooltip, cx| {
                tooltip.had_recent_tooltip = true;
                tooltip.request_show(
                    TooltipRequest::new(trigger, |_, cx| cx.new(|_| gpui::Empty).into()),
                    window,
                    cx,
                );
            });
        });
        (state, cx)
    }

    /// One frame: the trigger painted at `painted`, or not at all.
    fn frame(
        state: &gpui::Entity<TooltipOverlay>,
        cx: &mut gpui::VisualTestContext,
        painted: Option<Bounds<Pixels>>,
    ) {
        cx.update(|window, cx| {
            state.update(cx, |tooltip, cx| {
                if let Some(bounds) = painted {
                    tooltip.note_trigger_painted(bounds);
                }
                tooltip.check_drawn_frame(window, cx);
            });
        });
    }

    fn shown(state: &gpui::Entity<TooltipOverlay>, cx: &mut gpui::VisualTestContext) -> bool {
        cx.update(|_, cx| state.read(cx).content.is_some())
    }

    /// A trigger painted where it asked from keeps its tooltip; one that
    /// never reports its paint keeps the pointer checks alone.
    #[gpui::test]
    fn a_painted_trigger_keeps_its_tooltip(cx: &mut gpui::TestAppContext) {
        let trigger = bounds(0., 0., 20., 20.);
        let (state, cx) = shown_tooltip(trigger, cx);
        frame(&state, cx, None);
        assert!(shown(&state, cx), "a trigger that never reports");
        frame(&state, cx, Some(trigger));
        frame(&state, cx, Some(trigger));
        assert!(shown(&state, cx));
    }

    /// A trigger that reported its paint and is not painted in a frame, or
    /// is painted elsewhere (the layout changed under the pointer), hides
    /// its tooltip.
    #[gpui::test]
    fn a_trigger_no_longer_painted_hides_its_tooltip(cx: &mut gpui::TestAppContext) {
        let trigger = bounds(0., 0., 20., 20.);
        let (state, cx) = shown_tooltip(trigger, cx);
        frame(&state, cx, Some(trigger));
        frame(&state, cx, None);
        assert!(!shown(&state, cx));
    }

    #[gpui::test]
    fn a_trigger_painted_elsewhere_hides_its_tooltip(cx: &mut gpui::TestAppContext) {
        let trigger = bounds(0., 0., 20., 20.);
        let (state, cx) = shown_tooltip(trigger, cx);
        frame(&state, cx, Some(trigger));
        frame(&state, cx, Some(bounds(40., 0., 20., 20.)));
        assert!(!shown(&state, cx));
    }

    /// A resize of the window hides the tooltip.
    #[gpui::test]
    fn a_resize_hides_the_tooltip(cx: &mut gpui::TestAppContext) {
        let (state, cx) = shown_tooltip(bounds(0., 0., 20., 20.), cx);
        cx.simulate_resize(size(px(320.), px(240.)));
        frame(&state, cx, None);
        assert!(!shown(&state, cx));
    }

    /// The pointer leaving the window hides the tooltip.
    #[gpui::test]
    fn the_pointer_leaving_the_window_hides_the_tooltip(cx: &mut gpui::TestAppContext) {
        let (state, cx) = shown_tooltip(bounds(0., 0., 20., 20.), cx);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(shown(&state, cx));
        cx.simulate_event(MouseExitEvent {
            position: point(px(-5.), px(10.)),
            pressed_button: None,
            modifiers: gpui::Modifiers::default(),
        });
        assert!(!shown(&state, cx));
    }

    #[test]
    fn tooltip_priority_exceeds_popup_layer() {
        assert!(TOOLTIP_PRIORITY > crate::POPUP_PRIORITY);
    }
}
