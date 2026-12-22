use std::cell::RefCell;
use std::sync::Arc;

use ardia_theme::IconTheme;
use ardia_theme::icon_theme::{IconPixels, classify_icon};
use gpui::{SharedString, TextSystem, px};

use super::BoundedLru;

const SIDE: f32 = 16.0;
const SCALE: f32 = 2.0;
const KEPT: usize = 256;

thread_local! {
    static TEXT: RefCell<Option<Arc<TextSystem>>> = const { RefCell::new(None) };
    static THEMES: RefCell<BoundedLru<SharedString, IconTheme>> = RefCell::new(BoundedLru::new(KEPT));
}

pub fn draw_emoji_with(text: &Arc<TextSystem>) {
    TEXT.with(|slot| *slot.borrow_mut() = Some(Arc::clone(text)));
}

pub fn emoji_theme(emoji: &SharedString) -> IconTheme {
    if let Some(theme) = THEMES.with(|themes| themes.borrow_mut().get(emoji).copied()) {
        return theme;
    }
    let Some(text) = TEXT.with(|slot| slot.borrow().clone()) else {
        return IconTheme::Default;
    };
    let theme = text
        .emoji_pixels(emoji, &gpui::font(crate::look::ui_font()), px(SIDE), SCALE)
        .map_or(IconTheme::Default, |(size, mut pixels)| {
            for pixel in pixels.chunks_exact_mut(4) {
                pixel.swap(0, 2);
            }
            theme_of_drawn(&IconPixels {
                width: usize::try_from(size.width.0).unwrap_or(0),
                height: usize::try_from(size.height.0).unwrap_or(0),
                rgba: &pixels,
            })
        });
    remember(emoji, theme);
    theme
}

pub(crate) fn remember(emoji: &SharedString, theme: IconTheme) {
    THEMES.with(|themes| themes.borrow_mut().insert(emoji.clone(), theme));
}

fn theme_of_drawn(pixels: &IconPixels<'_>) -> IconTheme {
    match classify_icon(*pixels) {
        IconTheme::Template { mean, spread } => IconTheme::Blur { mean, spread },
        theme => theme,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_emoji_is_themed_by_its_colours_and_never_turned_into_a_white_glyph() {
        let theme = |rgba: &[u8]| {
            theme_of_drawn(&IconPixels {
                width: rgba.len() / 4,
                height: 1,
                rgba,
            })
        };
        let red = theme(&[220, 30, 40, 255, 220, 30, 40, 255]);
        assert!(
            matches!(red, IconTheme::Blur { mean, .. } if mean.r > 0.8 && mean.g < 0.2),
            "one flat colour still gives a ring: {red:?}"
        );
        let mixed = theme(&[0, 180, 0, 255, 255, 255, 255, 255]);
        assert!(matches!(mixed, IconTheme::Blur { mean, .. } if mean.g > mean.r));
        assert_eq!(theme(&[0, 0, 0, 0]), IconTheme::Default);
    }
}
