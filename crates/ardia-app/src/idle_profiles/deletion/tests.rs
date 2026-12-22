use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use ardia_engine::mock::MockCall;
use ardia_engine::{BrowserEngine as _, EngineError, MockBrowserEngine};
use ardia_state::actions::Action;
use ardia_state::persistence::DataDir;
use ardia_state::persistence::session::{LoadOptions, SESSION};
use ardia_state::profiles::{Profile, WebkitData};
use ardia_state::{BrowserState, BrowserStore, ContainerId, ProfileId};
use ardia_theme::ProfileColor;
use ardia_ui::popovers::tab_menu_extras::TAB_CONTAINERS;
use ardia_ui::settings::DeletedData;
use serde_json::json;

use super::DELETE_PROFILE_DATA;
use crate::control_scope::ControlScope;
use crate::coordinator::{AppCoordinator, CoordinatorConfig};

const WAIT: Duration = Duration::from_secs(20);
const FOREVER: usize = usize::MAX;

#[derive(Clone)]
struct Life(Arc<AtomicUsize>);

impl Life {
    fn of(steps: usize) -> Self {
        Self(Arc::new(AtomicUsize::new(steps)))
    }

    fn step(&self) -> bool {
        let next = |left: usize| left.checked_sub(1);
        self.0
            .try_update(Ordering::AcqRel, Ordering::Acquire, next)
            .is_ok()
    }

    fn over(&self) -> bool {
        self.0.load(Ordering::Acquire) == 0
    }
}

struct Computer {
    disk: tempfile::TempDir,
    shared: bool,
    containers: Vec<ContainerId>,
}

fn shared_or_not() -> impl Iterator<Item = bool> {
    [false, true]
        .into_iter()
        .filter(|shared| TAB_CONTAINERS || !shared)
}

fn side() -> ProfileId {
    ProfileId::new("side")
}

impl Computer {
    fn new(shared: bool) -> Self {
        let disk = tempfile::tempdir().unwrap();
        let mut computer = Self {
            disk,
            shared,
            containers: Vec::new(),
        };
        std::fs::create_dir_all(computer.path("Ardia")).unwrap();
        let store = computer.open();
        for id in ["work", "side"] {
            store
                .dispatch(Action::CreateProfileAs {
                    id: ProfileId::new(id),
                    name: id.into(),
                    color: None,
                    icon: None,
                })
                .unwrap();
        }
        let ready_made = store.snapshot().profiles[&side()].containers.clone();
        for (at, container) in ready_made.into_iter().enumerate() {
            if at < 2 {
                computer.containers.push(container.id);
                continue;
            }
            store
                .dispatch(Action::DeleteContainer {
                    profile: side(),
                    container: container.id,
                })
                .unwrap();
        }
        assert_eq!(computer.containers.len(), 2);
        if shared {
            store
                .dispatch(Action::ShareProfileData {
                    profile: side(),
                    with: ProfileId::new("work"),
                })
                .unwrap();
        }
        assert!(store.flush(WAIT));
        for folder in ["Default", "Profile work"] {
            std::fs::create_dir_all(computer.path("Chromium").join(folder)).unwrap();
        }
        for container in &computer.containers {
            std::fs::create_dir_all(computer.container(container.as_str())).unwrap();
        }
        computer
    }

    fn path(&self, name: impl AsRef<Path>) -> PathBuf {
        self.disk.path().join(name)
    }

    fn folder(&self) -> &'static str {
        if self.shared {
            "Profile work"
        } else {
            "Profile side"
        }
    }

    fn container(&self, id: &str) -> PathBuf {
        self.path("Chromium").join(self.folder()).join(id)
    }

    fn containers_left(&self) -> usize {
        let ids = self.containers.iter();
        ids.filter(|id| self.container(id.as_str()).exists())
            .count()
    }

    fn is_whole(&self) -> bool {
        self.containers_left() == self.containers.len()
    }

    fn is_gone(&self) -> bool {
        let folder = self.path("Chromium").join(self.folder());
        self.containers_left() == 0 && (self.shared || !folder.exists())
    }

    fn open(&self) -> Arc<BrowserStore> {
        let dir = DataDir::new(self.path("Ardia"));
        Arc::new(BrowserStore::open(dir, LoadOptions::default()).unwrap().0)
    }

    fn saved(&self) -> Arc<BrowserState> {
        self.open().snapshot()
    }

    fn edit(&self, change: impl FnOnce(&mut BrowserState)) {
        let store = self.open();
        let mut state = (*store.snapshot()).clone();
        change(&mut state);
        store.replace(state);
        assert!(store.flush(WAIT));
    }

    fn launch(&self, life: &Life) -> Run {
        let listed = self.path("listed");
        if let Ok(folder) = std::fs::read_to_string(&listed)
            && life.step()
        {
            let _ = std::fs::remove_dir_all(self.path("Chromium").join(folder));
            std::fs::remove_file(&listed).unwrap();
        }
        let engine = Arc::new(MockBrowserEngine::started());
        engine.set_profile_root(self.path("Chromium").to_str().unwrap());
        let (chromium, alive, expected) = (self.path("Chromium"), life.clone(), self.folder());
        let shared = self.shared;
        engine.set_service_handler(DELETE_PROFILE_DATA, move |_, args| {
            let folder = args["folder"].as_str().unwrap();
            assert!(!shared && folder == expected, "asked to delete {folder}");
            let steps: [&dyn Fn(); 3] = [
                &|| std::fs::write(&listed, folder).unwrap(),
                &|| {
                    let _ = std::fs::remove_dir_all(chromium.join(folder));
                },
                &|| {},
            ];
            for step in steps {
                if !alive.step() {
                    return Err(EngineError::Cancelled);
                }
                step();
            }
            Ok(json!({ "deleted": true }))
        });
        let store = self.open();
        store.hold_saves();
        let app = AppCoordinator::new(store, engine.clone(), CoordinatorConfig::default());
        app.start();
        Run { app, engine }
    }
}

struct Run {
    app: Arc<AppCoordinator>,
    engine: Arc<MockBrowserEngine>,
}

impl Run {
    fn pump(&self) {
        for _ in 0..12 {
            self.app.poll_parked();
            if self.app.pump().rounds == 0 && self.app.poll_parked() == 0 {
                break;
            }
        }
    }

    fn delete(&self) {
        self.app
            .dispatch_action(Action::DeleteProfile { profile: side() })
            .unwrap();
    }

    fn live(&self, computer: &Computer, life: &Life) {
        let store = self.app.store();
        loop {
            self.pump();
            for call in self.engine.take_calls() {
                if let MockCall::ContainerDelete(_, id) = call
                    && life.step()
                {
                    let _ = std::fs::remove_dir_all(computer.container(&id));
                }
            }
            if !store.has_unsaved_changes() || !life.step() {
                break;
            }
            store.release_saves();
            let (tell, told) = std::sync::mpsc::channel();
            store.when_session_saved(move |saved| {
                let _ = tell.send(saved);
            });
            assert_eq!(told.recv_timeout(WAIT), Ok(true));
            let deadline = Instant::now() + WAIT;
            while store.has_unsaved_changes() {
                assert!(Instant::now() < deadline, "the session never settled");
                store.flush_soon();
                std::thread::sleep(Duration::from_millis(1));
            }
            store.hold_saves();
        }
    }

    fn wait_for(&self, what: &str, done: impl Fn() -> bool) {
        let deadline = Instant::now() + WAIT;
        while !done() {
            assert!(Instant::now() < deadline, "{what} never happened");
            self.pump();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn toasts(&self) -> Vec<String> {
        let state = self.app.store().snapshot();
        let windows = state.windows.values();
        let toasts = windows.flat_map(|window| window.chrome.toasts.iter());
        toasts.map(|toast| toast.message.clone()).collect()
    }

    fn die(self) {
        self.app.store().abandon_unsaved(WAIT);
    }
}

fn check_after_a_kill(computer: &Computer, case: &str) -> bool {
    let named = computer.saved().profiles.contains_key(&side());
    assert!(!named || computer.is_whole(), "{case}: data went first");
    assert!(computer.path("Chromium/Profile work").exists(), "{case}");
    named
}

#[test]
fn a_kill_at_any_step_keeps_a_deleted_profile_whole_or_leaves_nothing_of_it() {
    let _scope = ControlScope::isolated();
    for shared in shared_or_not() {
        let (mut kept, mut gone, mut cases) = (0, 0, 0);
        for first in 0.. {
            let mut first_ended = false;
            for second in 0.. {
                let case = format!("shared {shared}, killed after {first} and {second} steps");
                cases += 1;
                let computer = Computer::new(shared);

                let life = Life::of(first);
                let run = computer.launch(&life);
                run.delete();
                run.live(&computer, &life);
                run.die();
                first_ended = !life.over();
                let named = check_after_a_kill(&computer, &case);

                let life = Life::of(second);
                let run = computer.launch(&life);
                run.live(&computer, &life);
                run.die();
                assert_eq!(check_after_a_kill(&computer, &case), named, "{case}");

                let run = computer.launch(&Life::of(FOREVER));
                run.live(&computer, &Life::of(FOREVER));
                assert_eq!(run.toasts(), Vec::<String>::new(), "{case}");
                run.die();
                let saved = computer.saved();
                assert_eq!(check_after_a_kill(&computer, &case), named, "{case}");
                assert_eq!(computer.is_whole(), named, "{case}");
                assert_eq!(computer.is_gone(), !named, "{case}");
                assert!(saved.persisted.data_to_delete.is_empty(), "{case}");
                if named {
                    kept += 1;
                } else {
                    gone += 1;
                }
                if !life.over() {
                    break;
                }
            }
            if first_ended {
                break;
            }
        }
        assert!(kept > 0 && gone > 0 && cases >= 12, "{kept} {gone} {cases}");
    }
}

#[test]
fn a_profile_that_came_back_keeps_its_data() {
    let _scope = ControlScope::isolated();
    for shared in shared_or_not() {
        let computer = Computer::new(shared);
        let life = Life::of(FOREVER);
        let run = computer.launch(&life);
        let before = run.app.store().snapshot();
        run.delete();
        let left = run.app.store().snapshot().persisted.data_to_delete.clone();
        assert_eq!(left.len(), 1);
        let mut back = (*before).clone();
        Arc::make_mut(&mut back.persisted).data_to_delete = left;
        run.app.store().replace(back);
        run.live(&computer, &life);
        assert!(computer.is_whole());
        run.die();
        let saved = computer.saved();
        assert!(saved.profiles.contains_key(&side()));
        assert!(saved.persisted.data_to_delete.is_empty());
    }
}

#[test]
fn a_new_profile_with_a_noted_folder_keeps_its_data_and_containers_at_the_next_launch() {
    let _scope = ControlScope::isolated();
    for id in [side(), ProfileId::new("fresh")] {
        let computer = Computer::new(false);
        let life = Life::of(1);
        let run = computer.launch(&life);
        run.delete();
        run.live(&computer, &life);
        run.die();
        let saved = computer.saved();
        assert!(!saved.profiles.contains_key(&side()) && computer.is_whole());
        assert_eq!(saved.persisted.data_to_delete.len(), 1);

        let mut new = Profile::new(id.clone(), "New", ProfileColor::Blue, 0);
        new.data_id = Some(side().as_str().to_owned());
        let own: Vec<_> = new.containers.iter().map(|own| own.id.clone()).collect();
        for container in &own {
            std::fs::create_dir_all(computer.container(container.as_str())).unwrap();
        }
        computer.edit(|state| {
            Arc::make_mut(&mut state.profiles).insert(id.clone(), Arc::new(new));
            Arc::make_mut(&mut state.profile_order).push(id.clone());
        });

        let life = Life::of(FOREVER);
        let run = computer.launch(&life);
        run.live(&computer, &life);
        run.die();
        let exists = |container: &ContainerId| computer.container(container.as_str()).exists();
        assert!(own.iter().all(exists), "{id}");
        assert_eq!(computer.is_whole(), id == side() || !TAB_CONTAINERS, "{id}");
        let saved = computer.saved();
        assert!(saved.profiles.contains_key(&id));
        assert!(saved.persisted.data_to_delete.is_empty(), "{id}");
    }
}

#[test]
fn shared_data_we_said_stays_is_kept_after_its_last_user_moves_away() {
    let _scope = ControlScope::isolated();
    let move_work_away = || Action::ShareProfileData {
        profile: ProfileId::new("work"),
        with: ProfileId::default_profile(),
    };
    for before_the_next_launch in [false, true] {
        let computer = Computer::new(true);
        if before_the_next_launch {
            let store = computer.open();
            for action in [Action::DeleteProfile { profile: side() }, move_work_away()] {
                store.dispatch(action).unwrap();
            }
            assert!(store.flush(WAIT));
        }
        let life = Life::of(FOREVER);
        let run = computer.launch(&life);
        if !before_the_next_launch {
            run.delete();
            run.app.dispatch_action(move_work_away()).unwrap();
        }
        run.live(&computer, &life);
        assert!(!run.toasts().iter().any(|told| told.contains("“side”")));
        run.die();
        assert!(computer.path("Chromium/Profile work").exists());
        assert_eq!(computer.containers_left() == 0, TAB_CONTAINERS);
        let saved = computer.saved();
        assert_eq!(saved.engine_profile(&ProfileId::new("work")), "");
        assert!(saved.persisted.data_to_delete.is_empty());
    }
}

#[test]
fn a_noted_folder_with_an_at_sign_is_asked_for_by_its_whole_name() {
    let _scope = ControlScope::isolated();
    let (mail, home) = (ProfileId::new("mail@home"), ProfileId::new("home"));
    for with_home in [false, true] {
        let computer = Computer::new(false);
        let store = computer.open();
        for id in [&mail, &home].into_iter().take(1 + usize::from(with_home)) {
            store
                .dispatch(Action::CreateProfileAs {
                    id: id.clone(),
                    name: id.to_string(),
                    color: None,
                    icon: None,
                })
                .unwrap();
        }
        store
            .dispatch(Action::DeleteProfile {
                profile: mail.clone(),
            })
            .unwrap();
        assert!(store.flush(WAIT));
        drop(store);

        let engine = Arc::new(MockBrowserEngine::started());
        let asked = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let seen = asked.clone();
        engine.set_service_handler(DELETE_PROFILE_DATA, move |_, args| {
            seen.lock().push(args.clone());
            Ok(json!({ "deleted": true }))
        });
        let store = computer.open();
        assert_eq!(store.snapshot().persisted.data_to_delete.len(), 1);
        store.hold_saves();
        let app = AppCoordinator::new(store, engine.clone(), CoordinatorConfig::default());
        app.start();
        let run = Run { app, engine };
        run.pump();
        assert_eq!(*asked.lock(), [json!({ "folder": "Profile mail@home" })]);
        assert_eq!(run.toasts(), Vec::<String>::new());
        let state = run.app.store().snapshot();
        assert_eq!(state.profiles.contains_key(&home), with_home);
        assert!(state.persisted.data_to_delete.is_empty());
        run.die();
    }
}

#[test]
fn a_note_kept_for_a_newer_builds_part_asks_nothing_and_says_nothing_at_the_next_launch() {
    let _scope = ControlScope::isolated();
    let computer = Computer::new(false);
    let store = computer.open();
    store
        .dispatch(Action::DeleteProfile { profile: side() })
        .unwrap();
    assert!(store.flush(WAIT));
    drop(store);
    computer.edit(|state| {
        let note = &mut Arc::make_mut(&mut state.persisted).data_to_delete[0];
        note.extra.insert("webkit".into(), json!("waiting"));
    });
    let store = computer.open();
    let note = store.snapshot().persisted.data_to_delete[0].clone();
    store.profile_data_deleted(&note).unwrap();
    assert!(store.flush(WAIT));
    drop(store);
    let kept = computer.saved().persisted.data_to_delete.clone();
    assert!(kept.len() == 1 && kept[0].chromium_done);

    let fresh = ProfileId::new("fresh");
    for reused in [false, true] {
        if reused {
            let mut new = Profile::new(fresh.clone(), "New", ProfileColor::Blue, 0);
            new.data_id = Some(side().as_str().to_owned());
            computer.edit(|state| {
                Arc::make_mut(&mut state.profiles).insert(fresh.clone(), Arc::new(new));
                Arc::make_mut(&mut state.profile_order).push(fresh.clone());
            });
        }
        let run = computer.launch(&Life::of(FOREVER));
        run.pump();
        if reused {
            let loaded = run.app.resolve_profile(&fresh).unwrap();
            let path = run.engine.profile_info(loaded).unwrap().path;
            assert!(path.ends_with("Profile side"), "{path}");
            run.pump();
        }
        assert!(!run.engine.take_calls().iter().any(|call| matches!(
            call,
            MockCall::ContainerDelete(..)
        ) || matches!(
            call,
            MockCall::Service { name, .. } if name == DELETE_PROFILE_DATA
        )));
        assert_eq!(run.toasts(), Vec::<String>::new());
        run.live(&computer, &Life::of(FOREVER));
        run.die();
        let saved = computer.saved();
        assert_eq!(saved.persisted.data_to_delete, kept);
        assert_eq!(saved.profiles.contains_key(&fresh), reused);
        assert!(computer.is_whole());
    }
}

#[test]
fn a_failed_save_deletes_nothing_says_so_once_and_tries_again() {
    let _scope = ControlScope::isolated();
    let told = "Ardia couldn't save that “side” was deleted. It keeps trying, and “side” comes back if you quit before that works";
    for shared in shared_or_not() {
        for works_later in [false, true] {
            let computer = Computer::new(shared);
            let life = Life::of(FOREVER);
            let run = computer.launch(&life);
            run.live(&computer, &life);
            let loaded = run.app.resolve_profile(&side()).unwrap();
            run.live(&computer, &life);
            let session = computer.path("Ardia").join(SESSION);
            let before = std::fs::read(&session).unwrap();
            std::fs::remove_file(&session).unwrap();
            std::fs::create_dir_all(session.join("in the way")).unwrap();
            run.app.store().release_saves();
            run.delete();
            run.wait_for("the message", || !run.toasts().is_empty());
            run.app.store().flush_soon();
            run.pump();
            assert_eq!(run.toasts(), [told]);
            assert!(computer.is_whole());
            assert!(!run.engine.take_calls().iter().any(|call| matches!(
                call,
                MockCall::ContainerDelete(..)
            ) || matches!(
                call,
                MockCall::Service { name, .. } if name == DELETE_PROFILE_DATA
            )));

            std::fs::remove_dir_all(&session).unwrap();
            if works_later {
                run.engine.release_profile(loaded).unwrap();
                run.app.store().flush_soon();
                run.wait_for("the deletion", || {
                    run.live(&computer, &life);
                    computer.is_gone()
                });
                run.die();
                assert!(!computer.saved().profiles.contains_key(&side()));
            } else {
                run.die();
                std::fs::write(&session, before).unwrap();
                assert!(check_after_a_kill(&computer, "the save never worked"));
            }
        }
    }
}

#[test]
fn a_launched_app_notes_webkit_data_only_when_the_stores_are_its_own() {
    let _scope = ControlScope::isolated();
    let _offering = crate::race_lab::offer_webkit();
    for (own_stores, deletes, webkit) in [
        (true, DeletedData::Everything, Some(WebkitData::Waiting)),
        (false, DeletedData::AllButWebkit, None),
    ] {
        let computer = Computer::new(false);
        let run = launch_with_webkit(&computer, own_stores, true);
        let asked = run.app.data_deleted_with(&side());
        assert_eq!(futures::executor::block_on(asked), Ok(deletes));
        run.delete();
        let state = run.app.store().snapshot();
        let notes = state.persisted.data_to_delete.iter();
        let parts: Vec<_> = notes.map(|note| note.webkit.clone()).collect();
        assert_eq!(parts, [webkit]);
        run.die();
    }
}

fn launch_with_webkit(computer: &Computer, own_stores: bool, chromium_works: bool) -> Run {
    let engine = Arc::new(MockBrowserEngine::started());
    engine.set_service_handler(DELETE_PROFILE_DATA, move |_, _| {
        if chromium_works {
            Ok(json!({ "deleted": true }))
        } else {
            Err(EngineError::bad_argument("refused"))
        }
    });
    let config = CoordinatorConfig {
        data_dir: Some(computer.path("Ardia")),
        scratch: true,
        data_dir_from_env: own_stores,
        app_version: Some("1.0".into()),
        ..CoordinatorConfig::default()
    };
    let store = computer.open();
    store.hold_saves();
    let app = AppCoordinator::new(store, engine.clone(), config);
    app.start();
    Run { app, engine }
}

#[test]
fn webkit_data_the_question_said_stays_is_no_error_but_a_failed_folder_is() {
    let _scope = ControlScope::isolated();
    let _offering = crate::race_lab::offer_webkit();
    let refused = "Ardia couldn't delete the data of “side”. It's still on this computer";
    for (chromium_works, told) in [(true, None), (false, Some(refused))] {
        let computer = Computer::new(false);
        let run = launch_with_webkit(&computer, false, chromium_works);
        run.delete();
        run.live(&computer, &Life::of(FOREVER));
        assert_eq!(run.toasts(), Vec::from_iter(told));
        let state = run.app.store().snapshot();
        assert!(state.persisted.data_to_delete.is_empty());
        run.die();
    }
}

fn leave_webkit_part(computer: &Computer, part: WebkitData, chromium_done: bool) {
    let store = computer.open();
    store.set_removes_webkit_data(true);
    store
        .dispatch(Action::DeleteProfile { profile: side() })
        .unwrap();
    let note = store.snapshot().persisted.data_to_delete[0].clone();
    store.note_webkit_data(&note, Some(part)).unwrap();
    if chromium_done {
        store.profile_data_deleted(&note).unwrap();
    }
    assert!(store.flush(WAIT));
}

#[test]
fn a_launch_asks_webkit_nothing_until_its_attempt_is_saved() {
    let _scope = ControlScope::isolated();
    let _offering = crate::race_lab::offer_webkit();
    for chromium_done in [false, true] {
        let computer = Computer::new(false);
        leave_webkit_part(&computer, WebkitData::Waiting, chromium_done);
        let run = launch_with_webkit(&computer, true, true);
        for _ in 0..3 {
            run.pump();
            let state = run.app.store().snapshot();
            let part = state.persisted.data_to_delete[0].webkit.clone();
            assert!(
                matches!(&part, Some(WebkitData::Trying(build)) if build.starts_with("1.0 on ")),
                "{part:?}"
            );
        }
        run.die();
        let saved = computer.saved().persisted.data_to_delete.clone();
        assert_eq!(saved[0].webkit, Some(WebkitData::Waiting));
    }
}

#[test]
fn webkit_data_said_to_stay_while_the_attempt_is_being_saved_is_kept() {
    let _scope = ControlScope::isolated();
    let _offering = crate::race_lab::offer_webkit();
    let computer = Computer::new(false);
    leave_webkit_part(&computer, WebkitData::Waiting, false);
    let run = launch_with_webkit(&computer, true, true);
    run.pump();
    let store = run.app.store();
    let mut state = (*store.snapshot()).clone();
    let note = &mut Arc::make_mut(&mut state.persisted).data_to_delete[0];
    assert!(matches!(note.webkit, Some(WebkitData::Trying(_))));
    note.whole_folder = false;
    note.webkit = None;
    store.replace(state);
    run.live(&computer, &Life::of(FOREVER));
    let kept = "Ardia couldn't delete the data of “side”. It's still on this computer";
    assert_eq!(run.toasts(), [kept]);
    run.die();
}

#[test]
fn webkit_data_a_later_question_said_stays_is_kept_at_the_next_launch() {
    let _scope = ControlScope::isolated();
    let _offering = crate::race_lab::offer_webkit();
    for chromium_done in [false, true] {
        let computer = Computer::new(false);
        leave_webkit_part(&computer, WebkitData::Waiting, chromium_done);
        computer.edit(|state| {
            Arc::make_mut(&mut state.persisted).data_to_delete[0].whole_folder = false;
        });
        let run = launch_with_webkit(&computer, true, true);
        run.pump();
        let state = run.app.store().snapshot();
        let mut notes = state.persisted.data_to_delete.iter();
        assert!(notes.all(|note| note.webkit.is_none()));
        run.live(&computer, &Life::of(FOREVER));
        assert_eq!(run.toasts(), Vec::<String>::new());
        run.die();
        assert!(computer.path("Chromium").exists());
    }
}

#[test]
fn a_launch_that_died_removing_webkit_data_is_told_of_once_in_a_window_on_screen() {
    let _scope = ControlScope::isolated();
    let _offering = crate::race_lab::offer_webkit();
    let told = "Some data of “side” is still on this computer. Ardia will try to delete it again after an update";
    let system = crate::telemetry::os_version().unwrap_or_default();
    let build = format!("1.0 on {system}");
    for chromium_done in [false, true] {
        let computer = Computer::new(false);
        leave_webkit_part(&computer, WebkitData::Trying(build.clone()), chromium_done);
        for launch in 0..4 {
            let run = launch_with_webkit(&computer, true, true);
            let off_screen = launch == 0;
            if off_screen {
                let windows = run.app.store().snapshot().window_order.to_vec();
                assert!(!windows.is_empty());
                run.app.held_windows.lock().extend(windows);
            }
            run.live(&computer, &Life::of(FOREVER));
            let expected = (launch == 1).then(|| told.to_owned());
            assert_eq!(run.toasts(), Vec::from_iter(expected), "launch {launch}");
            run.die();
            let saved = computer.saved().persisted.data_to_delete.clone();
            let parts: Vec<_> = saved
                .iter()
                .map(|note| (note.chromium_done, note.webkit.clone()))
                .collect();
            let part = if off_screen {
                WebkitData::Trying(build.clone())
            } else {
                WebkitData::Told(build.clone())
            };
            assert_eq!(parts, [(true, Some(part))], "launch {launch}");
        }
    }
}
