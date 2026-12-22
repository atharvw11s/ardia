use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::coordinator::tests::unstarted_app_with;
use crate::coordinator::{AppCoordinator, CoordinatorConfig};
use crate::plugins::v3::safe_mode::SafeModeReason;
use crate::plugins::v3::{Launch, Manager, crash_guard};
use futures::executor::block_on;

const WAIT: Duration = Duration::from_secs(20);

struct HeldLoader {
    release: mpsc::Sender<()>,
    released_in_time: Arc<AtomicBool>,
    loaded: Arc<parking_lot::Mutex<Option<Weak<Manager>>>>,
}

impl HeldLoader {
    fn manager_is_gone(&self) -> bool {
        self.loaded
            .lock()
            .as_ref()
            .is_some_and(|manager| manager.strong_count() == 0)
    }
}

fn app(data: &Path) -> Arc<AppCoordinator> {
    let (app, _) = unstarted_app_with(
        "plugin-launch",
        CoordinatorConfig {
            data_dir: Some(data.to_path_buf()),
            scratch: true,
            background: true,
            ..CoordinatorConfig::default()
        },
    );
    app
}

fn held_loader(app: &Arc<AppCoordinator>, data: &Path) -> (JoinHandle<Launch>, HeldLoader) {
    let load = Launch::loader(app, data, true);
    let (release, held) = mpsc::channel();
    let released_in_time = Arc::new(AtomicBool::new(false));
    let released = Arc::clone(&released_in_time);
    let loaded = Arc::new(parking_lot::Mutex::new(None));
    let seen = Arc::clone(&loaded);
    let loading = std::thread::spawn(move || {
        released.store(held.recv_timeout(WAIT).is_ok(), Ordering::Release);
        let launch = load();
        *seen.lock() = Some(Arc::downgrade(&launch.manager));
        launch
    });
    (
        loading,
        HeldLoader {
            release,
            released_in_time,
            loaded,
        },
    )
}

fn pump_until(app: &AppCoordinator, what: &str, ready: impl Fn() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !ready() {
        assert!(Instant::now() < deadline, "never happened: {what}");
        app.pump();
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn launch_goes_on_while_the_plugin_folder_does_not_answer() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let data = tempfile::tempdir().expect("data");
    let app = app(data.path());
    let (loading, held) = held_loader(&app, data.path());
    app.start_plugins(data.path(), true, Some(loading));
    app.pump();
    assert!(app.plugins_v3().is_none());
    held.release.send(()).expect("the loader still waits");
    pump_until(&app, "the plugins arrive", || app.plugins_v3().is_some());
    assert!(
        held.released_in_time.load(Ordering::Acquire),
        "launch waited for the loader"
    );
    app.retire_plugins_v3();
}

#[test]
fn two_crashes_still_turn_safe_mode_on() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let data = tempfile::tempdir().expect("data");
    let marker = crash_guard::path(data.path());
    let now = ardia_shell::diagnostics::now_ms();
    crash_guard::note_launch(&marker, now - 4_000, true);
    crash_guard::note_launch(&marker, now - 2_000, true);
    let app = app(data.path());
    app.start_plugins(data.path(), true, None);
    pump_until(&app, "Safe Mode turns on", || {
        app.plugins_v3()
            .is_some_and(|manager| manager.safe_mode() == Some(SafeModeReason::CrashGuard))
    });
    app.retire_plugins_v3();
}

#[gpui::test]
fn safe_mode_asked_for_before_the_plugins_arrive_still_holds(cx: &mut gpui::TestAppContext) {
    let _scope = crate::control_scope::ControlScope::isolated();
    let data = tempfile::tempdir().expect("data");
    let app = app(data.path());
    let (loading, held) = held_loader(&app, data.path());
    app.start_plugins(data.path(), true, Some(loading));
    assert!(cx.update(ardia_ui::chrome_slots::enter_safe_mode));
    held.release.send(()).expect("the loader still waits");
    pump_until(&app, "Safe Mode turns on", || {
        app.plugins_v3()
            .is_some_and(|manager| manager.safe_mode() == Some(SafeModeReason::Chord))
    });
    app.retire_plugins_v3();
}

#[test]
fn plugins_that_arrive_after_quitting_never_start() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let data = tempfile::tempdir().expect("data");
    let app = app(data.path());
    let (loading, held) = held_loader(&app, data.path());
    app.start_plugins(data.path(), true, Some(loading));
    app.pump();
    app.retire_plugins_v3();
    app.pump();
    held.release.send(()).expect("the loader still waits");
    pump_until(&app, "the late plugins are dropped", || {
        held.manager_is_gone()
    });
    assert!(app.plugins_v3().is_none());
    assert!(!crash_guard::path(data.path()).exists());
}

#[test]
fn plugins_that_arrive_during_a_quit_that_is_then_cancelled_are_kept() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let data = tempfile::tempdir().expect("data");
    let app = app(data.path());
    let (loading, held) = held_loader(&app, data.path());
    app.start_plugins(data.path(), true, Some(loading));
    app.shutting_down.store(true, Ordering::Release);
    held.release.send(()).expect("the loader still waits");
    pump_until(&app, "the plugins arrive", || app.plugins_v3().is_some());
    app.shutting_down.store(false, Ordering::Release);
    app.retire_plugins_v3();
}

fn own_profile() -> ardia_state::ProfileId {
    ardia_state::ProfileId::new(ardia_state::ids::DEFAULT_PROFILE_ID)
}

fn kept_from_plugins(app: &AppCoordinator, wait: Duration) -> bool {
    block_on(app.cleared_history_kept_from_plugins(wait)).unwrap_or(false)
}

fn clear_history(app: &AppCoordinator) {
    app.store()
        .dispatch(ardia_state::Action::ClearHistory {
            profile: own_profile(),
            since: None,
            until: i64::MAX,
        })
        .expect("history clears");
}

#[test]
fn a_clear_that_plugins_cannot_be_told_about_is_not_called_done() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let data = tempfile::tempdir().expect("data");
    let app = app(data.path());
    let (loading, _held) = held_loader(&app, data.path());
    app.start_plugins(data.path(), true, Some(loading));
    let file = app.plugin_purge.lock().clone().expect("a purge file");
    let refused = ardia_fs::durable::refuse_writes_to(&file);
    clear_history(&app);
    assert!(!kept_from_plugins(&app, Duration::from_millis(50)));
    drop(refused);
    assert!(kept_from_plugins(&app, WAIT));
    assert!(file.exists());
    app.retire_plugins_v3();
}

#[test]
fn history_cleared_after_the_loader_crashed_still_reaches_the_next_launch() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let data = tempfile::tempdir().expect("data");
    let app = app(data.path());
    let loading = std::thread::spawn(|| -> Launch { panic!("the loader crashed") });
    app.start_plugins(data.path(), true, Some(loading));
    assert!(app.plugin_gap.lock().is_some());
    clear_history(&app);
    assert!(kept_from_plugins(&app, WAIT));
    let file = app.plugin_purge.lock().clone().expect("a purge file");
    assert!(file.exists());
    app.retire_plugins_v3();
}

#[test]
fn a_clear_during_the_handover_is_done_only_once_it_was_delivered_and_saved() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let data = tempfile::tempdir().expect("data");
    let app = app(data.path());
    let (loading, _held) = held_loader(&app, data.path());
    app.start_plugins(data.path(), true, Some(loading));
    let (entered, delivering) = mpsc::channel();
    let (release, held) = mpsc::channel::<()>();
    let held = parking_lot::Mutex::new(held);
    let _slow_listener = app.store().subscribe(
        ardia_state::Interest::Topics(ardia_state::Topics::ALL),
        move |_| {
            let _ = entered.send(());
            let _ = held.lock().recv_timeout(WAIT);
        },
    );
    let other = Arc::clone(&app);
    let delivery = std::thread::spawn(move || {
        other
            .store()
            .dispatch(ardia_state::Action::RecordVisit {
                profile: own_profile(),
                url: "https://visited.example".into(),
                title: "Visited".into(),
                favicon: None,
            })
            .map(|_| ())
    });
    delivering.recv_timeout(WAIT).expect("a delivery starts");
    let gap = app.plugin_gap.lock().take();
    clear_history(&app);
    let too_early = kept_from_plugins(&app, Duration::from_millis(50));
    drop(release);
    let kept = kept_from_plugins(&app, WAIT);
    let saved = app
        .plugin_purge
        .lock()
        .clone()
        .is_some_and(|file| file.exists());
    delivery.join().expect("no panic").expect("a visit");
    assert!(!too_early && kept && saved);
    drop(gap);
    app.retire_plugins_v3();
}
