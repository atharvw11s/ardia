use ardia_state::tabs::Tab;
use ardia_theme::layout::panel;
use ardia_theme::tokens::popover_width;
use gpui::{AnyElement, IntoElement, ParentElement, SharedString, Styled, div};

use crate::msg::Msg;
use crate::scale::px;
use crate::site::parts::{PromptBody, emit_click, pill, prompt_body, prompt_popover};
use crate::window::chrome::Chrome;
use crate::window::layout::Rect;

pub const WIDTH: f32 = popover_width::M;

pub fn request_id(tab: &Tab, index: usize) -> String {
    format!("{}#{index}", tab.id)
}

pub fn downloads_warning(active: usize, cancelled: usize) -> (SharedString, &'static str) {
    let (count, message) = match (active, cancelled) {
        (_, 1) => (1, "Closing this window cancels it."),
        (_, 2..) => (cancelled, "Closing this window cancels them."),
        (0 | 1, _) => (1, "It keeps downloading after you close this window."),
        _ => (active, "They keep downloading after you close this window."),
    };
    let title = if count == 1 {
        SharedString::new_static("A download is still in progress")
    } else {
        format!("{count} downloads are still in progress").into()
    };
    (title, message)
}

pub fn close_with_downloads(c: &Chrome, page: Rect) -> AnyElement {
    let downloads = c.state.downloads.items();
    let (title, message) = downloads_warning(
        downloads.iter().filter(|d| d.is_active()).count(),
        ardia_state::downloads::downloads_closing_cancels(c.state, &c.window.id),
    );
    let body = prompt_body(
        c,
        PromptBody {
            icons: vec!["arrow.down.circle"],
            image: None,
            title,
            message: Some(message.into()),
            detail: Vec::new(),
            buttons: vec![
                pill(
                    c,
                    "close-downloads-cancel",
                    "Keep Window",
                    false,
                    emit_click(c, vec![Msg::ConfirmClose(false)]),
                ),
                pill(
                    c,
                    "close-downloads-confirm",
                    "Close Window",
                    true,
                    emit_click(c, vec![Msg::ConfirmClose(true)]),
                ),
            ],
        },
    );
    let left = crate::window::overlay_stage::centred_left(c.layout, page, WIDTH);
    let edge =
        crate::window::caption_buttons::page_top_clear_of_corner(c.layout, left, WIDTH, page.y);
    div()
        .absolute()
        .left(px(left))
        .top(px(edge + panel::POPOVER_MARGIN))
        .child(prompt_popover(
            c,
            "close-downloads",
            WIDTH,
            body,
            Some(emit_click(c, vec![Msg::ConfirmClose(false)])),
        ))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::downloads_warning;

    #[test]
    fn the_download_warning_says_what_closing_really_does() {
        let words = |active, cancelled| {
            let (title, message) = downloads_warning(active, cancelled);
            format!("{title}: {message}")
        };
        assert_eq!(
            words(1, 0),
            "A download is still in progress: It keeps downloading after you close this window."
        );
        assert_eq!(
            words(3, 0),
            "3 downloads are still in progress: They keep downloading after you close this window."
        );
        assert_eq!(
            words(1, 1),
            "A download is still in progress: Closing this window cancels it."
        );
        assert_eq!(
            words(5, 2),
            "2 downloads are still in progress: Closing this window cancels them."
        );
    }
}
