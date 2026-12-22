use std::time::Duration;

use ardia_engine::EngineTabId;
use ardia_state::actions::Action;
use ardia_state::downloads::{Download, DownloadState};
use ardia_state::store::now_ms;
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, TabId};

use crate::coordinator::AppCoordinator;
use crate::counted::Counted;
use crate::download_watch::closes_little_on_download;

const UNLISTED_WAIT: Duration = Duration::from_secs(3);
const STARTED_BEFORE_THE_PAGE_SAID_SO_MS: f64 = 1000.0;

pub(crate) struct LittleDownload {
    urls: [String; 2],
    noted_at: f64,
}

#[derive(Clone, Debug, PartialEq)]
enum Place {
    Unlisted,
    Asking,
    Decided(Box<Download>),
}

impl LittleDownload {
    fn is(&self, download: &Download) -> bool {
        self.urls
            .iter()
            .any(|url| !url.is_empty() && *url == download.url)
            && download
                .start_time
                .is_some_and(|at| at >= self.noted_at - STARTED_BEFORE_THE_PAGE_SAID_SO_MS)
    }

    fn place(&self, state: &BrowserState) -> Place {
        let mut place = Place::Unlisted;
        for download in state.downloads.iter().filter(|download| self.is(download)) {
            if download.state == DownloadState::Downloading && download.path.is_empty() {
                return Place::Asking;
            }
            place = Place::Decided(Box::new(download.clone()));
        }
        place
    }
}

impl AppCoordinator {
    fn little_tab_to_close(&self, engine_tab: EngineTabId) -> Option<TabId> {
        let tab = self.state_tab(engine_tab)?;
        let state = self.store().snapshot();
        let window = state.tab(tab.as_str())?.window_id.clone();
        let kind = state.window(window.as_str())?.kind;
        let tabs = state
            .tabs
            .values()
            .filter(|other| other.window_id == window)
            .count();
        let others = state
            .windows
            .values()
            .filter(|other| other.kind != WindowKind::LittleArdia)
            .count();
        let info = self.engine()?.tab_info(engine_tab).ok()?;
        closes_little_on_download(kind, tabs, others, &info).then_some(tab)
    }

    pub(crate) fn little_page_became_download(&self, engine_tab: EngineTabId, url: String) {
        let Some(tab) = self.little_tab_to_close(engine_tab) else {
            return;
        };
        let asked = self
            .store()
            .snapshot()
            .tab(tab.as_str())
            .map(|tab| tab.url.clone())
            .unwrap_or_default();
        let download = LittleDownload {
            urls: [url, asked],
            noted_at: now_ms(),
        };
        self.bridge
            .lock()
            .little_downloads
            .insert(engine_tab, Counted::new(download));
        self.later_under(
            "ardia-little-download",
            crate::counted::token(),
            UNLISTED_WAIT,
            move |me| me.settle_little_download(engine_tab, true),
        );
        self.settle_little_download(engine_tab, false);
    }

    pub(crate) fn settle_little_downloads(&self) {
        let waiting: Vec<EngineTabId> = self
            .bridge
            .lock()
            .little_downloads
            .keys()
            .copied()
            .collect();
        for engine_tab in waiting {
            self.settle_little_download(engine_tab, false);
        }
    }

    fn settle_little_download(&self, engine_tab: EngineTabId, overdue: bool) {
        let state = self.store().snapshot();
        let place = {
            let bridge = self.bridge.lock();
            let Some(waiting) = bridge.little_downloads.get(&engine_tab) else {
                return;
            };
            waiting.get().place(&state)
        };
        if place == Place::Asking || (place == Place::Unlisted && !overdue) {
            return;
        }
        let Some(waiting) = self.bridge.lock().little_downloads.remove(&engine_tab) else {
            return;
        };
        waiting.run(|_| {
            if let Some(tab) = self.little_tab_to_close(engine_tab) {
                ardia_telemetry::counts::count("little_ardia_download_closed_window");
                self.dispatch_quietly(Action::CloseTabs {
                    tabs: vec![tab],
                    last_closes_window: true,
                });
            }
            if let Place::Decided(download) = place {
                self.open_downloads_panel_for(None, &download);
            }
        });
    }

    pub(crate) fn little_page_waits_for(&self, download: &Download) -> bool {
        self.bridge
            .lock()
            .little_downloads
            .values()
            .any(|waiting| waiting.get().is(download))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ardia_engine::{DownloadEvent, DownloadItem, EngineEvent, MockBrowserEngine};
    use ardia_state::WindowId;
    use ardia_state::windows::Popover;

    use super::*;

    const LINK: &str = "https://dl.example/file.pdf";

    struct Scene {
        app: Arc<AppCoordinator>,
        engine: Arc<MockBrowserEngine>,
        main: WindowId,
        little: WindowId,
        page: EngineTabId,
    }

    fn scene() -> Scene {
        let store = Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("little-downloads"),
        ));
        let engine = Arc::new(MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine.clone(), crate::CoordinatorConfig::default());
        app.start();
        app.pump();
        let main = app.focused_window().expect("a window");
        let little = app
            .dispatch_action(Action::OpenWindow {
                kind: WindowKind::LittleArdia,
                profile: None,
                url: Some(LINK.into()),
                frame: None,
            })
            .ok()
            .and_then(|outcome| outcome.window)
            .expect("Little Ardia");
        app.pump();
        let state = app.store().snapshot();
        let tab = state
            .tabs
            .values()
            .find(|tab| tab.window_id == little)
            .expect("its tab")
            .id
            .clone();
        let page = app.engine_tab(&tab).expect("its page");
        engine.set_committed_page(page, "about:blank").unwrap();
        app.pump();
        Scene {
            app,
            engine,
            main,
            little,
            page,
        }
    }

    impl Scene {
        fn became_download(&self) {
            self.engine.emit(EngineEvent::NavigationBecameDownload {
                tab: self.page,
                url: LINK.into(),
            });
            self.app.pump();
        }

        fn download(&self, id: &str, path: &str, state: &str, start_time: f64) {
            self.engine
                .emit(EngineEvent::Download(DownloadEvent::Changed {
                    profile: None,
                    item: Box::new(DownloadItem {
                        id: id.into(),
                        url: LINK.into(),
                        path: path.into(),
                        state: state.into(),
                        start_time,
                        ..DownloadItem::default()
                    }),
                }));
            self.app.pump();
        }

        fn little_is_open(&self) -> bool {
            self.app
                .store()
                .snapshot()
                .window(self.little.as_str())
                .is_some()
        }

        fn popover(&self) -> Option<Popover> {
            self.app
                .store()
                .snapshot()
                .window(self.main.as_str())
                .and_then(|window| window.chrome.popover.clone())
        }
    }

    #[test]
    fn little_ardia_stays_until_the_person_said_where_to_save() {
        let _scope = crate::control_scope::ControlScope::isolated();
        for (path, state) in [
            ("/tmp/file.pdf", "downloading"),
            ("", "cancelled"),
            ("", "failed"),
        ] {
            let s = scene();
            s.became_download();
            assert!(s.little_is_open(), "the question may not have been asked");
            s.download("d1", "", "downloading", now_ms());
            assert!(s.little_is_open(), "its page must be there to ask");
            assert_eq!(s.popover(), None, "nothing covers the question");
            s.app.settle_little_download(s.page, true);
            assert!(s.little_is_open(), "a question has no time limit");
            s.download("d1", path, state, now_ms());
            assert!(!s.little_is_open(), "{state} with path {path:?}");
        }
    }

    #[test]
    fn little_ardia_closes_at_once_when_nothing_is_asked() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let s = scene();
        s.download("d1", "/tmp/file.pdf", "downloading", now_ms());
        s.became_download();
        assert!(!s.little_is_open());
        assert_eq!(s.popover(), Some(Popover::Downloads));
    }

    #[test]
    fn an_older_download_of_the_same_link_answers_nothing() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let s = scene();
        s.download("old", "/tmp/file.pdf", "finished", now_ms() - 60_000.0);
        s.became_download();
        assert!(s.little_is_open());
        s.download("d1", "", "downloading", now_ms());
        assert!(s.little_is_open());
        s.download("d1", "/tmp/file (1).pdf", "downloading", now_ms());
        assert!(!s.little_is_open());
    }

    #[test]
    fn little_ardia_closes_after_a_while_when_no_download_is_listed() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let s = scene();
        s.became_download();
        assert!(s.little_is_open());
        s.app.settle_little_download(s.page, true);
        assert!(!s.little_is_open());
        assert!(s.app.bridge.lock().little_downloads.is_empty());
    }
}
