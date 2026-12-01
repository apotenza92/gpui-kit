use gpui::{App, Entity, Global};

use crate::text::TextViewState;

pub use gpui_base::GlobalState;

pub(crate) fn init(cx: &mut App) {
    // Preserve the legacy initialization point while `gpui_base::init` remains
    // after Root initialization for focus-trap ordering compatibility.
    GlobalState::init(cx);
    cx.set_global(UiGlobalState::new());
}

/// UI-only global state whose types cannot cross into `gpui-base`.
pub(crate) struct UiGlobalState {
    pub(crate) text_view_state_stack: Vec<Entity<TextViewState>>,
    selection_document_order: u64,
}

impl Global for UiGlobalState {}

impl UiGlobalState {
    fn new() -> Self {
        Self {
            text_view_state_stack: Vec::new(),
            selection_document_order: 1,
        }
    }

    pub(crate) fn global(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    pub(crate) fn global_mut(cx: &mut App) -> &mut Self {
        cx.global_mut::<Self>()
    }

    pub(crate) fn text_view_state(&self) -> Option<&Entity<TextViewState>> {
        self.text_view_state_stack.last()
    }

    pub(crate) fn begin_selection_frame(&mut self) {
        self.selection_document_order = 1;
    }

    pub(crate) fn next_selection_document_order(&mut self) -> u64 {
        let order = self.selection_document_order;
        self.selection_document_order = self.selection_document_order.wrapping_add(1);
        order
    }
}

/// Whether a window shows hover styles: GPUI keeps the pointer's last
/// position when the pointer leaves the window, so the element under it
/// stays hovered.
///
/// Windows sends no `MouseExitEvent` when the pointer leaves the window in
/// one jump; the window only stops being hovered, and GPUI draws a frame
/// for that change. A window that changed from hovered to not hovered shows
/// no hover styles until it is hovered again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PointerPresence {
    /// Whether the window was hovered when last observed.
    hovered: Option<bool>,
    /// Whether the pointer left the window since it was last hovered.
    left: bool,
}

impl PointerPresence {
    /// Notes whether the window is hovered in the frame being drawn, and
    /// returns whether hover styles show in it.
    pub(crate) fn observe(&mut self, window_hovered: bool) -> bool {
        if window_hovered {
            self.left = false;
        } else if self.hovered == Some(true) {
            self.left = true;
        }
        self.hovered = Some(window_hovered);
        !self.left
    }
}

#[derive(Default)]
struct WindowPointerPresence(std::collections::HashMap<gpui::WindowId, PointerPresence>);

impl Global for WindowPointerPresence {}

/// Whether `window` shows hover styles in the frame being drawn: not after
/// the pointer left it, until the pointer is over it again (see
/// [`PointerPresence`]). macOS reports a window as hovered only while it is
/// active, and sends `MouseExitEvent`, so there it is always `true`.
pub fn hover_styles_shown(window: &gpui::Window, cx: &mut App) -> bool {
    if cfg!(target_os = "macos") {
        return true;
    }
    let hovered = window.is_window_hovered();
    cx.default_global::<WindowPointerPresence>()
        .0
        .entry(window.window_handle().window_id())
        .or_default()
        .observe(hovered)
}

#[cfg(test)]
mod tests {
    use super::PointerPresence;

    #[test]
    fn hover_styles_stop_when_the_pointer_leaves_the_window_until_it_returns() {
        let mut presence = PointerPresence::default();
        // A window never seen hovered (as a test window) keeps its styles.
        assert!(presence.observe(false));
        assert!(presence.observe(true));
        // The pointer leaves in one jump: no hover styles, frame after frame.
        assert!(!presence.observe(false));
        assert!(!presence.observe(false));
        // It comes back.
        assert!(presence.observe(true));
    }
}
