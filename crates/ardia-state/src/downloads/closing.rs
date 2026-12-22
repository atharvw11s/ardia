use super::{download_session, private_session};
use crate::ids::WindowId;
use crate::state::BrowserState;
use crate::windows::WindowKind;

pub fn downloads_closing_cancels(state: &BrowserState, window: &WindowId) -> usize {
    let private = |id: &WindowId| {
        state
            .window(id.as_str())
            .filter(|w| w.kind == WindowKind::Incognito)
            .and_then(|w| private_session(state, &w.profile_id))
    };
    let Some(session) = private(window) else {
        return 0;
    };
    if state
        .windows
        .keys()
        .any(|other| other != window && private(other).as_deref() == Some(session.as_str()))
    {
        return 0;
    }
    state
        .downloads
        .items()
        .iter()
        .filter(|d| {
            d.is_active() && download_session(state, d).as_deref() == Some(session.as_str())
        })
        .count()
}
