use std::path::{Path, PathBuf};
use std::sync::Arc;

use ardia_state::{BrowserState, BrowserStore, Interest, Subscription};
use parking_lot::Mutex;

use super::env::{Guard, StateUpdate, watched_topics};
use super::event_journal::purges::{self, Purges};

pub type Observe = Arc<dyn Fn(StateUpdate) + Send + Sync>;

const MOST_KEPT: usize = 1_000;

struct Kept {
    updates: Vec<StateUpdate>,
    last: Arc<BrowserState>,
    purges: Purges,
    purge_file: PathBuf,
    purge_saved: bool,
}

enum Stage {
    Keeping(Kept),
    Live(Observe),
}

pub struct LaunchGap {
    opened_at: Arc<BrowserState>,
    stage: Arc<Mutex<Stage>>,
    watch: Subscription,
    purge_path: PathBuf,
}

fn keep(kept: &mut Kept, update: StateUpdate) {
    let last = std::mem::replace(&mut kept.last, Arc::clone(&update.state));
    if kept
        .purges
        .note(&last, &update.state, &update.history_deleted_profiles)
    {
        kept.purges.save_later(&kept.purge_file);
        kept.purge_saved = true;
    }
    let replaces_last = kept
        .updates
        .last()
        .is_some_and(|last| can_replace(last, &update) && !leaves_an_address(last, &update));
    if replaces_last {
        kept.updates.pop();
    } else if kept.updates.len() >= MOST_KEPT
        && let Some(oldest) = kept
            .updates
            .windows(2)
            .position(|pair| can_replace(&pair[0], &pair[1]))
    {
        kept.updates.remove(oldest);
    }
    kept.updates.push(update);
}

fn can_replace(earlier: &StateUpdate, later: &StateUpdate) -> bool {
    earlier.history_deleted_profiles.is_empty() && later.history_deleted_profiles.is_empty()
}

fn leaves_an_address(earlier: &StateUpdate, later: &StateUpdate) -> bool {
    !Arc::ptr_eq(&earlier.state.tabs, &later.state.tabs)
        && earlier.state.tabs.iter().any(|(id, tab)| {
            !tab.url.is_empty()
                && later
                    .state
                    .tabs
                    .get(id)
                    .is_none_or(|now| !Arc::ptr_eq(now, tab) && now.url != tab.url)
        })
}

fn deliver(stage: &Mutex<Stage>, update: StateUpdate) {
    let observe = match &mut *stage.lock() {
        Stage::Keeping(kept) => return keep(kept, update),
        Stage::Live(observe) => Arc::clone(observe),
    };
    observe(update);
}

impl LaunchGap {
    pub fn open(store: &BrowserStore, data_dir: &Path) -> LaunchGap {
        let purge_path = purges::new_file(data_dir);
        let stage = Arc::new(Mutex::new(Stage::Keeping(Kept {
            updates: Vec::new(),
            last: store.snapshot(),
            purges: Purges::default(),
            purge_file: purge_path.clone(),
            purge_saved: false,
        })));
        let kept = Arc::clone(&stage);
        let watch = store.subscribe(Interest::Topics(watched_topics()), move |update| {
            deliver(
                &kept,
                StateUpdate {
                    state: Arc::clone(&update.state),
                    history_deleted_profiles: update.changes.history_deleted_profiles.clone(),
                },
            );
        });
        LaunchGap {
            opened_at: store.snapshot(),
            stage,
            watch,
            purge_path,
        }
    }

    pub fn purge_path(&self) -> &Path {
        &self.purge_path
    }

    pub fn opened_at(&self) -> &Arc<BrowserState> {
        &self.opened_at
    }

    pub fn hand_over(self, observe: &Observe) -> (Guard, Option<PathBuf>) {
        let saved = loop {
            let kept = match &mut *self.stage.lock() {
                Stage::Keeping(kept) if !kept.updates.is_empty() => {
                    std::mem::take(&mut kept.updates)
                }
                stage => {
                    let saved = match stage {
                        Stage::Keeping(kept) if kept.purge_saved => Some(self.purge_path.clone()),
                        _ => None,
                    };
                    *stage = Stage::Live(Arc::clone(observe));
                    break saved;
                }
            };
            for update in kept {
                observe(update);
            }
        };
        (Box::new(self.watch), saved)
    }
}

#[cfg(test)]
mod tests {
    use ardia_state::windows::WindowKind;
    use ardia_state::{Action, ProfileId};

    use super::*;
    use crate::plugins::v3::event_journal::EventJournal;
    use crate::plugins::v3::test_support::{open_tab, open_window, profile_store};

    fn clear_history(store: &BrowserStore, profile: &ProfileId) {
        store
            .dispatch(Action::ClearHistory {
                profile: profile.clone(),
                since: None,
                until: i64::MAX,
            })
            .expect("history clears");
    }

    fn into_journal(journal: &Arc<EventJournal>) -> Observe {
        let journal = Arc::clone(journal);
        Arc::new(move |update: StateUpdate| {
            journal.observe_update(&update.state, &update.history_deleted_profiles);
        })
    }

    fn logged(journal: &EventJournal, address: &str) -> bool {
        journal.since(0, 200, None).to_string().contains(address)
    }

    #[test]
    fn history_cleared_before_the_journal_listens_leaves_it_too() {
        let dir = tempfile::tempdir().expect("data");
        let profile = ProfileId::new("p1");
        let store = profile_store("gap-clear", &profile);
        let window = open_window(&store, WindowKind::Main, Some(profile.clone()));
        let journal = Arc::new(EventJournal::open(dir.path(), true));
        journal.prime(&store.snapshot());
        open_tab(&store, window.clone(), "https://earlier.example");
        journal.observe(&store.snapshot());
        assert!(logged(&journal, "https://earlier.example"));

        let gap = LaunchGap::open(&store, dir.path());
        open_tab(&store, window.clone(), "https://in-the-gap.example");
        clear_history(&store, &profile);
        open_tab(&store, window.clone(), "https://afterwards.example");
        journal.prime(gap.opened_at());
        let (_watching, _) = gap.hand_over(&into_journal(&journal));

        assert!(!logged(&journal, "https://earlier.example"));
        assert!(!logged(&journal, "https://in-the-gap.example"));
        assert!(logged(&journal, "https://afterwards.example"));
        open_tab(&store, window, "https://live.example");
        assert!(logged(&journal, "https://live.example"));
    }

    #[test]
    fn a_change_made_during_the_handover_comes_after_the_kept_ones() {
        let dir = tempfile::tempdir().expect("data");
        let profile = ProfileId::new("p1");
        let store = Arc::new(profile_store("gap-order", &profile));
        let window = open_window(&store, WindowKind::Main, Some(profile));
        let gap = LaunchGap::open(&store, dir.path());
        open_tab(&store, window.clone(), "https://one.example");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let observe: Observe = {
            let (store, seen) = (Arc::clone(&store), Arc::clone(&seen));
            Arc::new(move |update: StateUpdate| {
                let first = seen.lock().is_empty();
                seen.lock().push(update.state.tabs.len());
                if first {
                    open_tab(&store, window.clone(), "https://two.example");
                }
            })
        };
        let (_watching, _) = gap.hand_over(&observe);
        let seen = seen.lock().clone();
        assert_eq!(seen.len(), 2);
        assert!(seen[0] < seen[1]);
    }

    fn show(store: &BrowserStore, tab: &ardia_state::TabId, address: &str) {
        store
            .dispatch(Action::UpdatePage {
                tab: tab.clone(),
                update: ardia_state::actions::PageUpdate {
                    url: Some(address.into()),
                    ..Default::default()
                },
            })
            .expect("the page changes");
    }

    fn kept(gap: &LaunchGap) -> usize {
        match &*gap.stage.lock() {
            Stage::Keeping(kept) => kept.updates.len(),
            Stage::Live(_) => 0,
        }
    }

    #[test]
    fn every_address_a_tab_had_before_the_journal_listens_reaches_it() {
        let dir = tempfile::tempdir().expect("data");
        let profile = ProfileId::new("p1");
        let store = profile_store("gap-visits", &profile);
        let window = open_window(&store, WindowKind::Main, Some(profile));
        let journal = Arc::new(EventJournal::open(dir.path(), true));
        let gap = LaunchGap::open(&store, dir.path());
        let tab = open_tab(&store, window.clone(), "https://first.example");
        show(&store, &tab, "https://second.example");
        show(&store, &tab, "https://third.example");
        let closed = open_tab(&store, window, "https://closed.example");
        store
            .dispatch(Action::CloseTabs {
                tabs: vec![closed],
                last_closes_window: false,
            })
            .expect("the tab closes");
        journal.prime(gap.opened_at());
        let (_watching, _) = gap.hand_over(&into_journal(&journal));
        for name in ["first", "second", "third", "closed"] {
            assert!(
                logged(&journal, &format!("https://{name}.example")),
                "{name}"
            );
        }
    }

    #[test]
    fn a_very_long_wait_gives_up_the_oldest_visits_but_never_a_deletion() {
        let dir = tempfile::tempdir().expect("data");
        let profile = ProfileId::new("p1");
        let store = profile_store("gap-most", &profile);
        let window = open_window(&store, WindowKind::Main, Some(profile.clone()));
        let journal = Arc::new(EventJournal::open(dir.path(), true));
        let gap = LaunchGap::open(&store, dir.path());
        let tab = open_tab(&store, window, "https://start.example");
        for round in 0..3 {
            show(&store, &tab, &format!("https://before-{round}.example"));
        }
        clear_history(&store, &profile);
        for round in 0..MOST_KEPT + 20 {
            show(&store, &tab, &format!("https://after-{round}.example"));
        }
        assert_eq!(kept(&gap), MOST_KEPT);
        journal.prime(gap.opened_at());
        let (_watching, _) = gap.hand_over(&into_journal(&journal));
        let all = journal.since(0, 2_000, None).to_string();
        assert!(!all.contains("https://start.example") && !all.contains("https://before-"));
        let newest = format!("https://after-{}.example", MOST_KEPT + 19);
        assert!(!all.contains("https://after-5.example") && all.contains(&newest));
    }

    #[test]
    fn a_clear_during_the_handover_is_delivered_only_once_the_journal_has_it() {
        const GIVE_UP: std::time::Duration = std::time::Duration::from_secs(20);
        let dir = tempfile::tempdir().expect("data");
        let profile = ProfileId::new("p1");
        let store = Arc::new(profile_store("gap-steps", &profile));
        let window = open_window(&store, WindowKind::Main, Some(profile.clone()));
        let journal = Arc::new(EventJournal::open(dir.path(), true));
        let gap = LaunchGap::open(&store, dir.path());
        let tab = open_tab(&store, window, "https://earlier.example");

        let (entered, delivering) = std::sync::mpsc::channel();
        let (release, held) = std::sync::mpsc::channel::<()>();
        let held = Mutex::new(held);
        let _slow = store.subscribe(Interest::Topics(ardia_state::Topics::ALL), move |_| {
            let _ = entered.send(());
            let _ = held.lock().recv_timeout(GIVE_UP);
        });
        let other = Arc::clone(&store);
        let delivery =
            std::thread::spawn(move || show(&other, &tab, "https://still-delivering.example"));
        delivering.recv_timeout(GIVE_UP).expect("a delivery starts");
        clear_history(&store, &profile);
        journal.prime(gap.opened_at());
        let (_watching, _) = gap.hand_over(&into_journal(&journal));

        assert!(!store.delivered_within(std::time::Duration::from_millis(20)));
        assert!(logged(&journal, "https://earlier.example"));
        drop(release);
        assert!(store.delivered_within(GIVE_UP));
        assert!(!logged(&journal, "https://earlier.example"));
        assert!(!logged(&journal, "https://still-delivering.example"));
        delivery.join().expect("no panic");
    }

    #[test]
    fn a_long_wait_keeps_one_state_between_two_deletions() {
        let dir = tempfile::tempdir().expect("data");
        let profile = ProfileId::new("p1");
        let store = profile_store("gap-bound", &profile);
        let window = open_window(&store, WindowKind::Main, Some(profile.clone()));
        let gap = LaunchGap::open(&store, dir.path());
        for round in 0..50 {
            open_tab(&store, window.clone(), &format!("https://{round}.example"));
        }
        assert_eq!(kept(&gap), 1);
        clear_history(&store, &profile);
        open_tab(&store, window, "https://last.example");
        assert_eq!(kept(&gap), 3);
    }
}
