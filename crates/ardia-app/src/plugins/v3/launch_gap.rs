use std::path::{Path, PathBuf};
use std::sync::Arc;

use ardia_state::{BrowserState, BrowserStore, Interest, ProfileId, Subscription};
use parking_lot::Mutex;

use super::env::{Guard, StateUpdate, watched_topics};
use super::event_journal::purges::{self, Purges};

pub type Observe = Arc<dyn Fn(StateUpdate) + Send + Sync>;

struct Kept {
    updates: Vec<StateUpdate>,
    last: Arc<BrowserState>,
    purges: Purges,
    purge_file: PathBuf,
    purge_saved: bool,
}

impl Kept {
    fn save_purges(&mut self) {
        self.purges.save_later(&self.purge_file);
        self.purge_saved = true;
    }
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
        kept.save_purges();
    }
    match kept.updates.last_mut() {
        Some(last)
            if last.history_deleted_profiles.is_empty()
                && update.history_deleted_profiles.is_empty() =>
        {
            last.state = update.state;
        }
        _ => kept.updates.push(update),
    }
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

    pub fn keep_cleared(&self, state: &BrowserState, profile: &ProfileId) {
        if let Stage::Keeping(kept) = &mut *self.stage.lock()
            && kept.purges.note_cleared(state, profile)
        {
            kept.save_purges();
        }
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
    use ardia_state::Action;
    use ardia_state::windows::WindowKind;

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
        let kept = |gap: &LaunchGap| match &*gap.stage.lock() {
            Stage::Keeping(kept) => kept.updates.len(),
            Stage::Live(_) => 0,
        };
        assert_eq!(kept(&gap), 1);
        clear_history(&store, &profile);
        open_tab(&store, window, "https://last.example");
        assert_eq!(kept(&gap), 3);
    }
}
