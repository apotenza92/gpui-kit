use std::rc::Rc;

use gpui::{
    App, DefiniteLength, Edges, Entity, IntoElement, Pixels, RenderOnce, SharedString,
    StyleRefinement, Styled, Window, prelude::FluentBuilder as _,
};

use super::{Input, TextareaRotation, TextareaState};
use crate::native_menu::NativeMenu;
use crate::{RoleOverride, StyledExt as _};

/// A styled ordinary multi-line text field.
#[derive(IntoElement)]
pub struct Textarea {
    state: Entity<TextareaState>,
    style: StyleRefinement,
    height: Option<DefiniteLength>,
    appearance: bool,
    bordered: bool,
    disabled: bool,
    readonly: bool,
    tab_index: isize,
    role: RoleOverride,
    aria_label: Option<SharedString>,
    editor_paddings: Option<Edges<Pixels>>,
    rotation: Option<TextareaRotation>,

    /// An optional context menu builder to allow a custom context menu.
    ///
    /// If set, this overrides the built-in context menu.
    context_menu_builder: Option<Rc<dyn Fn(NativeMenu, &mut Window, &mut App) -> NativeMenu>>,
}

impl Textarea {
    pub fn new(state: &Entity<TextareaState>) -> Self {
        Self {
            state: state.clone(),
            style: StyleRefinement::default(),
            height: None,
            appearance: true,
            bordered: true,
            disabled: false,
            readonly: false,
            tab_index: 0,
            role: RoleOverride::default(),
            aria_label: None,
            editor_paddings: None,
            rotation: None,
            context_menu_builder: None,
        }
    }

    pub fn h(mut self, height: impl Into<DefiniteLength>) -> Self {
        self.height = Some(height.into());
        self
    }

    pub fn appearance(mut self, appearance: bool) -> Self {
        self.appearance = appearance;
        self
    }

    pub fn bordered(mut self, bordered: bool) -> Self {
        self.bordered = bordered;
        self
    }

    /// Override the internal editor padding used for multiline text layout.
    pub fn editor_paddings(mut self, paddings: Edges<Pixels>) -> Self {
        self.editor_paddings = Some(paddings);
        self
    }

    /// Rotate the editor content clockwise around its centre.
    ///
    /// The enclosing element must use [`TextareaRotation::frame_size`] while text layout retains
    /// the rotation's untransformed content size.
    pub fn rotation(mut self, rotation: TextareaRotation) -> Self {
        self.rotation = Some(rotation);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Set the textarea to read-only, default is `false`.
    ///
    /// Unlike [`Self::disabled`], a read-only textarea keeps the normal appearance
    /// and still can be focused, selected and copied, it only rejects the changes
    /// made by the user.
    pub fn readonly(mut self, readonly: bool) -> Self {
        self.readonly = readonly;
        self
    }

    pub fn tab_index(mut self, index: isize) -> Self {
        self.tab_index = index;
        self
    }

    pub fn role(mut self, role: impl Into<RoleOverride>) -> Self {
        self.role = role.into();
        self
    }

    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.aria_label = Some(label.into());
        self
    }

    /// Replace the built-in context menu shown on right-click.
    ///
    /// The closure receives an empty menu and returns the one to show, so it
    /// decides entirely what appears — the default items are not added.
    pub fn context_menu(
        mut self,
        f: impl Fn(NativeMenu, &mut Window, &mut App) -> NativeMenu + 'static,
    ) -> Self {
        self.context_menu_builder = Some(Rc::new(f));
        self
    }
}

impl Styled for Textarea {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Textarea {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        Input::from_state(self.state.clone())
            .appearance(self.appearance)
            .bordered(self.bordered)
            .disabled(self.disabled)
            .readonly(self.readonly)
            .tab_index(self.tab_index)
            .role(self.role)
            .textarea_rotation(self.rotation)
            .when_some(self.editor_paddings, |this, paddings| {
                this.editor_paddings(paddings)
            })
            .when_some(self.height, |this, height| this.h(height))
            .when_some(self.aria_label, |this, label| this.aria_label(label))
            .when_some(self.context_menu_builder, |this, build| {
                this.context_menu(move |menu, window, cx| build(menu, window, cx))
            })
            .refine_style(&self.style)
    }
}

#[cfg(test)]
mod tests {
    use gpui::{
        AppContext as _, Context, Entity, IntoElement, Modifiers, MouseButton, MouseDownEvent,
        MouseUpEvent, ParentElement as _, Pixels, Render, Styled as _, TestAppContext,
        VisualTestContext, Window, div, point, px,
    };

    use super::{Textarea, TextareaState};

    struct Harness {
        state: Entity<TextareaState>,
        line_height: Pixels,
    }

    impl Render for Harness {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(
                Textarea::new(&self.state)
                    .appearance(false)
                    .bordered(false)
                    .size_full()
                    .text_size(px(12.))
                    .line_height(self.line_height),
            )
        }
    }

    fn open<'a>(
        cx: &'a mut TestAppContext,
        text: &str,
        line_height: Pixels,
    ) -> (Entity<TextareaState>, &'a mut VisualTestContext) {
        cx.update(crate::init);
        let mut state = None;
        let text = text.to_owned();
        let (_, cx) = cx.add_window_view(|window, cx| {
            let textarea = cx.new(|cx| TextareaState::new(window, cx).default_value(text));
            state = Some(textarea.clone());
            Harness {
                state: textarea,
                line_height,
            }
        });
        let state = state.unwrap();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        (state, cx)
    }

    /// GPUI rounds a line height to a whole pixel. Exact, the lines lie at
    /// the line height given, so they line up with text drawn at it
    /// elsewhere, however many lines there are.
    #[gpui::test]
    fn an_exact_line_height_is_not_rounded(cx: &mut TestAppContext) {
        let (state, cx) = open(cx, "one\ntwo", px(13.8));
        assert_eq!(cx.read(|cx| state.read(cx).line_height()), Some(px(14.)));
        state.update(cx, |state, cx| state.set_exact_line_height(true, cx));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(cx.read(|cx| state.read(cx).line_height()), Some(px(13.8)));
    }

    fn double_click(cx: &mut VisualTestContext, at: gpui::Point<Pixels>) {
        for click_count in [1, 2] {
            cx.simulate_event(MouseDownEvent {
                position: at,
                button: MouseButton::Left,
                modifiers: Modifiers::default(),
                click_count,
                first_mouse: false,
            });
            cx.simulate_event(MouseUpEvent {
                position: at,
                button: MouseButton::Left,
                modifiers: Modifiers::default(),
                click_count,
            });
        }
    }

    /// A double-click past the end of a line selects the line's last word,
    /// not the space or line break there; one on the space between two
    /// words selects that space, as in the text fields of macOS and
    /// Windows.
    #[gpui::test]
    fn a_double_click_past_a_line_end_selects_its_last_word(cx: &mut TestAppContext) {
        let (state, cx) = open(cx, "The     contractor\nwill place", px(20.));
        let selected =
            |cx: &mut VisualTestContext| cx.read(|cx| state.read(cx).selected_text().to_string());
        // Far right of the first line, past "contractor".
        double_click(cx, point(px(400.), px(10.)));
        assert_eq!(selected(cx), "contractor");
        // Far right of the last line, past the end of the text.
        double_click(cx, point(px(400.), px(30.)));
        assert_eq!(selected(cx), "place");
        // On the spaces between "The" and "contractor" (each character is
        // 7.2 px wide in the test text system).
        double_click(cx, point(px(5.5 * 7.2), px(10.)));
        assert_eq!(selected(cx), "     ");
    }

    /// In narrow soft-wrapped text, a press anywhere right of a visual
    /// line's last word, over the space the wrap leaves or out to the text
    /// area's edge, belongs to that line: a double-click selects the word,
    /// and a click puts the caret after it on the same line.
    #[gpui::test]
    fn a_press_right_of_a_soft_wrapped_line_stays_on_that_line(cx: &mut TestAppContext) {
        let text = "The contractor will place the formwork";
        let (state, cx) = open(cx, text, px(20.));
        // Visual lines "The ", "contractor ", "will place ", "the formwork".
        let breaker: crate::input::LineBreaker = std::rc::Rc::new(|line: &str| {
            ["contractor", "will", "the "]
                .iter()
                .filter_map(|word| line.find(word))
                .collect()
        });
        state.update(cx, |state, cx| state.set_line_breaker(Some(breaker), cx));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(
            cx.read(|cx| state.read(cx).wrapped_line_ranges()),
            vec![0..4, 4..15, 15..26, 26..38]
        );
        let selected =
            |cx: &mut VisualTestContext| cx.read(|cx| state.read(cx).selected_text().to_string());
        let place_end = text.find("place").unwrap() + "place".len();
        // Each character is 7.2 px wide in the test text system, after a
        // 10 px padding: over the wrap space after "place", just past it,
        // and far right. The third line's middle is 8 + 50 px down.
        let x = |characters: f32| 10. + characters * 7.2;
        let y = px(58.);
        for x in [x(10.5), x(11.5), x(15.), 400.] {
            double_click(cx, point(px(x), y));
            assert_eq!(selected(cx), "place", "a double-click at x {x}");
            cx.simulate_event(MouseDownEvent {
                position: point(px(x), y),
                button: MouseButton::Left,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            });
            cx.simulate_event(MouseUpEvent {
                position: point(px(x), y),
                button: MouseButton::Left,
                modifiers: Modifiers::default(),
                click_count: 1,
            });
            assert_eq!(
                cx.read(|cx| state.read(cx).selected_range()),
                place_end..place_end,
                "a click at x {x}"
            );
        }
        // The space between "will" and "place" stays a space.
        double_click(cx, point(px(x(4.5)), y));
        assert_eq!(selected(cx), " ");
    }
}
