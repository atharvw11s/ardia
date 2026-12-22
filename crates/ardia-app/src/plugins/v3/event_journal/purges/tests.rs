use std::sync::Arc;

use ardia_state::windows::WindowKind;
use ardia_state::{Action, BrowserStore};
use serde_json::json;

use super::*;
use crate::plugins::v3::host::storage::STORAGE_FOLDER;
use crate::plugins::v3::launch_gap::LaunchGap;
use crate::plugins::v3::test_support::{open_tab, open_window, profile_store};

type Change = fn(&Browser);

struct Browser {
    data: tempfile::TempDir,
    store: BrowserStore,
}

const OWN: &str = "p1";
const OTHER: &str = "p2";

impl Browser {
    fn new(launch: &str) -> Browser {
        let store = profile_store(launch, &ProfileId::new(OWN));
        store
            .dispatch(Action::CreateProfileAs {
                id: ProfileId::new(OTHER),
                name: "Other".into(),
                color: None,
                icon: None,
            })
            .expect("a second profile");
        let browser = Browser {
            data: tempfile::tempdir().expect("data"),
            store,
        };
        let journal = browser.journal();
        journal.prime(&browser.store.snapshot());
        for profile in [OWN, OTHER] {
            let window = open_window(
                &browser.store,
                WindowKind::Main,
                Some(ProfileId::new(profile)),
            );
            open_tab(&browser.store, window, &address(profile));
            journal.observe(&browser.store.snapshot());
        }
        journal.flush();
        browser
    }

    fn journal(&self) -> EventJournal {
        let journal = EventJournal::open(self.data.path(), true);
        journal.rewrite_without_purged(None);
        journal.flush();
        journal
    }

    fn clear(&self, profile: &str) {
        self.store
            .dispatch(Action::ClearHistory {
                profile: ProfileId::new(profile),
                since: None,
                until: i64::MAX,
            })
            .expect("history clears");
    }

    fn delete(&self, profile: &str) {
        self.store
            .dispatch(Action::DeleteProfile {
                profile: ProfileId::new(profile),
            })
            .expect("the profile goes");
    }

    fn quit_before_the_plugins_arrive(&self, change: impl FnOnce(&Browser)) {
        let gap = LaunchGap::open(&self.store, self.data.path());
        change(self);
        assert!(on_disk_within(gap.purge_path(), Duration::from_secs(20)));
    }

    fn purge_paths(&self) -> Vec<PathBuf> {
        std::fs::read_dir(self.data.path().join(GRANTS_FOLDER))
            .expect("folder")
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| is_purge(path))
            .collect()
    }

    fn purge_files(&self) -> usize {
        self.purge_paths().len()
    }

    fn journal_file(&self) -> PathBuf {
        self.data
            .path()
            .join(GRANTS_FOLDER)
            .join(super::super::JOURNAL_FILE)
    }

    fn date_events_in_the_future(&self) {
        let dated: String = std::fs::read_to_string(self.journal_file())
            .expect("a journal")
            .lines()
            .map(|line| {
                let mut event: JournalEvent = serde_json::from_str(line).expect("an event");
                event.at_ms = u64::MAX;
                serde_json::to_string(&event).expect("a line") + "\n"
            })
            .collect();
        std::fs::write(self.journal_file(), dated).expect("a journal");
    }

    fn on_disk(&self, profile: &str) -> bool {
        std::fs::read_to_string(self.journal_file())
            .unwrap_or_default()
            .contains(&address(profile))
    }

    fn settle(&self, journal: &EventJournal) {
        journal.settle_purges(self.data.path(), &self.store.snapshot(), None);
        journal.flush();
    }
}

fn address(profile: &str) -> String {
    format!("https://{profile}.example")
}

fn shows(journal: &EventJournal, profile: &str) -> bool {
    journal
        .since(0, 200, None)
        .to_string()
        .contains(&address(profile))
}

#[test]
fn history_cleared_before_the_plugins_arrive_stays_cleared_after_a_quit() {
    let browser = Browser::new("purge-clear");
    assert!(browser.on_disk(OWN) && browser.on_disk(OTHER));
    browser.quit_before_the_plugins_arrive(|browser| browser.clear(OWN));
    let next = browser.journal();
    assert!(!shows(&next, OWN), "plugins never see it again");
    assert!(shows(&next, OTHER), "the other profile's events stay");
    browser.settle(&next);
    assert!(!browser.on_disk(OWN) && browser.on_disk(OTHER));
    assert_eq!(browser.purge_files(), 0);
}

#[test]
fn a_profile_deleted_before_the_plugins_arrive_loses_its_plugin_storage_too() {
    let browser = Browser::new("purge-delete");
    let stored = |profile: &str| {
        browser
            .data
            .path()
            .join(STORAGE_FOLDER)
            .join("plugin/profiles")
            .join(profile)
    };
    for profile in [OWN, OTHER] {
        std::fs::create_dir_all(stored(profile)).expect("storage");
    }
    browser.quit_before_the_plugins_arrive(|browser| browser.delete(OTHER));
    let next = browser.journal();
    assert!(shows(&next, OWN) && !shows(&next, OTHER));
    browser.settle(&next);
    assert!(stored(OWN).exists() && !stored(OTHER).exists());
    assert_eq!(browser.purge_files(), 0);
}

#[test]
fn visits_after_a_purge_stay_whatever_the_clock_says() {
    let browser = Browser::new("purge-clock");
    browser.date_events_in_the_future();
    browser.quit_before_the_plugins_arrive(|browser| {
        browser.clear(OWN);
        browser.delete(OTHER);
    });
    let next = browser.journal();
    assert!(!shows(&next, OWN) && !shows(&next, OTHER));
    assert!(!browser.on_disk(OWN) && !browser.on_disk(OTHER));
    next.record(
        "navigation",
        json!({"url": address(OWN), "profileId": OWN, "engineProfile": OWN}),
    );
    next.flush();
    drop(next);
    assert!(shows(&browser.journal(), OWN));
}

#[test]
fn a_purge_still_being_written_is_left_to_the_gap_that_writes_it() {
    let browser = Browser::new("purge-live");
    let gap = LaunchGap::open(&browser.store, browser.data.path());
    browser.clear(OWN);
    assert!(on_disk_within(gap.purge_path(), Duration::from_secs(20)));
    let journal = EventJournal::open(browser.data.path(), true);
    journal.rewrite_without_purged(Some(gap.purge_path()));
    journal.flush();
    drop(journal);
    assert_eq!(browser.purge_files(), 1);
    browser.clear(OTHER);
    assert!(on_disk_within(gap.purge_path(), Duration::from_secs(20)));
    drop(gap);
    let next = browser.journal();
    assert!(!shows(&next, OWN) && !shows(&next, OTHER));
}

#[test]
fn a_purge_names_profiles_only_and_only_its_owner_reads_it() {
    let browser = Browser::new("purge-content");
    browser.quit_before_the_plugins_arrive(|browser| {
        browser.clear(OWN);
        browser.delete(OTHER);
    });
    let file = browser.purge_paths().remove(0);
    let text = std::fs::read_to_string(&file).expect("a purge");
    let content: Value = serde_json::from_str(&text).expect("json");
    assert_eq!(
        content,
        json!({
            "profiles": [OWN, OTHER],
            "engineProfiles": [OWN, OTHER],
            "deletedProfiles": [OTHER],
        })
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&file).expect("a file").permissions();
        assert_eq!(mode.mode() & 0o777, 0o600);
    }
}

#[test]
fn private_windows_leave_no_purge() {
    let browser = Browser::new("purge-private");
    browser.quit_before_the_plugins_arrive(|browser| {
        let window = open_window(
            &browser.store,
            WindowKind::Incognito,
            Some(ProfileId::new(OWN)),
        );
        open_tab(&browser.store, window.clone(), "https://private.example");
        let private = ProfileId::incognito(&window, &ProfileId::new(OWN));
        let _ = browser.store.dispatch(Action::ClearHistory {
            profile: private,
            since: None,
            until: i64::MAX,
        });
        browser
            .store
            .dispatch(Action::CloseWindow { window })
            .expect("the window closes");
    });
    assert_eq!(browser.purge_files(), 0);
}

#[test]
fn a_purge_that_cannot_be_read_takes_every_address() {
    let browser = Browser::new("purge-broken");
    let file = new_file(browser.data.path());
    std::fs::write(&file, "{").expect("a broken purge");
    let next = browser.journal();
    assert!(!shows(&next, OWN) && !shows(&next, OTHER));
    assert!(!browser.on_disk(OWN) && !browser.on_disk(OTHER));
    assert_eq!(browser.purge_files(), 0);
}

#[test]
fn a_forgotten_purge_whose_save_lands_late_takes_nothing() {
    let browser = Browser::new("purge-late");
    let gap = LaunchGap::open(&browser.store, browser.data.path());
    let file = gap.purge_path().to_path_buf();
    let refused = ardia_fs::durable::refuse_writes_to(&file);
    browser.clear(OWN);
    drop(gap);
    forget(std::slice::from_ref(&file));
    drop(refused);
    assert!(on_disk_within(&file, Duration::from_secs(20)));
    assert_eq!(browser.purge_files(), 1);
    assert!(shows(&browser.journal(), OWN));
    assert_eq!(browser.purge_files(), 0);
}

#[cfg(unix)]
fn with_folder_mode(browser: &Browser, mode: u32, run: impl FnOnce()) {
    use std::os::unix::fs::PermissionsExt as _;
    let folder = browser.data.path().join(GRANTS_FOLDER);
    let set = |mode| {
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode))
            .expect("folder permissions");
    };
    set(mode);
    run();
    set(0o700);
}

#[cfg(unix)]
#[test]
fn a_finished_purge_that_cannot_be_deleted_takes_nothing() {
    let browser = Browser::new("purge-undeletable");
    browser.quit_before_the_plugins_arrive(|browser| browser.clear(OWN));
    let file = browser.purge_paths().remove(0);
    with_folder_mode(&browser, 0o500, || forget(std::slice::from_ref(&file)));
    assert!(on_disk_within(&file, Duration::from_secs(20)));
    assert!(shows(&browser.journal(), OWN));
    assert_eq!(browser.purge_files(), 0);
}

#[cfg(unix)]
#[test]
fn a_plugin_folder_that_cannot_be_listed_takes_every_address() {
    let browser = Browser::new("purge-unlisted");
    browser.quit_before_the_plugins_arrive(|browser| browser.clear(OWN));
    with_folder_mode(&browser, 0o300, || {
        if std::fs::read_dir(browser.data.path().join(GRANTS_FOLDER)).is_ok() {
            return;
        }
        let next = browser.journal();
        assert!(!shows(&next, OWN) && !shows(&next, OTHER));
        assert!(!browser.on_disk(OWN) && !browser.on_disk(OTHER));
    });
}

#[test]
fn a_purge_stays_until_the_journal_is_rewritten() {
    let browser = Browser::new("purge-refused");
    browser.quit_before_the_plugins_arrive(|browser| browser.clear(OWN));
    let refused = ardia_fs::durable::refuse_writes_to(&browser.journal_file());
    let next = browser.journal();
    assert!(!shows(&next, OWN) && !browser.on_disk(OWN));
    browser.settle(&next);
    assert_eq!(browser.purge_files(), 1);
    drop((next, refused));
    browser.settle(&browser.journal());
    assert_eq!(browser.purge_files(), 0);
}

#[test]
fn a_saved_purge_and_a_listening_journal_drop_the_same_events() {
    let changes: [(&str, Change); 4] = [
        ("clear own", |browser| browser.clear(OWN)),
        ("clear other", |browser| browser.clear(OTHER)),
        ("delete other", |browser| browser.delete(OTHER)),
        ("both", |browser| {
            browser.clear(OWN);
            browser.delete(OTHER);
        }),
    ];
    for (name, change) in changes {
        let listening = Browser::new("purge-same-a");
        let journal = Arc::new(listening.journal());
        journal.prime(&listening.store.snapshot());
        let seen = Arc::clone(&journal);
        let _watch = listening.store.subscribe(
            ardia_state::Interest::Topics(ardia_state::Topics::ALL),
            move |update| {
                seen.observe_update(&update.state, &update.changes.history_deleted_profiles);
            },
        );
        change(&listening);
        let saved = Browser::new("purge-same-b");
        saved.quit_before_the_plugins_arrive(change);
        let next = saved.journal();
        for profile in [OWN, OTHER] {
            assert_eq!(
                shows(&journal, profile),
                shows(&next, profile),
                "{name}: {profile}"
            );
        }
    }
}
