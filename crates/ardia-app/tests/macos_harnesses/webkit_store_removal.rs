pub(crate) fn run() {
    std::process::exit(macos::run());
}

mod macos {
    use std::path::{Path, PathBuf};
    use std::ptr::NonNull;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use ardia_app::webkit::{certs, page, site_data};
    use ardia_app::{AppCoordinator, CoordinatorConfig};
    use ardia_engine::{BrowserEngine, EngineBackend, MockBrowserEngine};
    use ardia_state::actions::{Action, NewTab};
    use ardia_state::model::PageEngine;
    use ardia_state::persistence::session::LoadOptions;
    use ardia_state::profiles::{Profile, WebkitData};
    use ardia_state::windows::WindowKind;
    use ardia_state::{BrowserStore, DataDir, ProfileId, TabId};
    use ardia_theme::ProfileColor;
    use ardia_ui::UiHost;
    use ardia_ui::settings::delete_profile_question;
    use block2::RcBlock;
    use futures::FutureExt as _;
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::AnyObject;
    use objc2::{AllocAnyThread, MainThreadMarker};
    use objc2::{class, msg_send};
    use objc2_foundation::{NSArray, NSDictionary, NSError, NSHTTPCookie, NSString, NSURL, NSUUID};
    use objc2_web_kit::WKWebsiteDataStore;

    use crate::common::native::{Run, pump, pump_until};

    const SITE: &str = "http://127.0.0.1:9/";
    const LONG: u64 = 60;
    const PART: &str = "ARDIA_TEST_STORE_REMOVAL_PART";
    const VERSION: &str = "ARDIA_TEST_STORE_REMOVAL_VERSION";
    const LAUNCHES: &str = "launches";
    const DIES: (&str, &str) = ("ARDIA_TEST_DIE_REMOVING", "1");

    fn answer<T: Send + 'static>(ask: impl FnOnce(Box<dyn Fn(T) + Send>)) -> Option<T> {
        let slot = Arc::new(Mutex::new(None));
        let filled = slot.clone();
        autoreleasepool(|_| {
            ask(Box::new(move |value| {
                filled.lock().expect("slot").replace(value);
            }));
        });
        pump_until(LONG, || {
            autoreleasepool(|_| slot.lock().expect("slot").is_some())
        });
        slot.lock().expect("slot").take()
    }

    fn open(key: &str) -> (Retained<WKWebsiteDataStore>, Retained<NSUUID>) {
        autoreleasepool(|_| {
            let store = page::store_for(key, false).expect("a store");
            let identifier = unsafe { store.identifier() }.expect("a persistent store");
            (store, identifier)
        })
    }

    fn put_cookie(store: &WKWebsiteDataStore) -> bool {
        autoreleasepool(|_| set_cookie(store))
    }

    fn set_cookie(store: &WKWebsiteDataStore) -> bool {
        let fields = NSDictionary::from_slices(
            &[&*NSString::from_str("Set-Cookie")],
            &[&*NSString::from_str("kept=1; Max-Age=3600; Path=/")],
        );
        let url = NSURL::URLWithString(&NSString::from_str("http://store.example/")).expect("url");
        let cookies = NSHTTPCookie::cookiesWithResponseHeaderFields_forURL(&fields, &url);
        let cookie = cookies.iter().next().expect("a cookie");
        answer(|done| unsafe {
            let block = RcBlock::new(move || done(()));
            store
                .httpCookieStore()
                .setCookie_completionHandler(&cookie, Some(&block));
        })
        .is_some()
    }

    fn cookies(store: &WKWebsiteDataStore) -> Option<usize> {
        answer(|done| unsafe {
            let block =
                RcBlock::new(move |all: NonNull<NSArray<NSHTTPCookie>>| done(all.as_ref().len()));
            store.httpCookieStore().getAllCookies(&block);
        })
    }

    fn listed(wanted: &Retained<NSUUID>) -> Option<bool> {
        let mtm = MainThreadMarker::new().expect("main thread");
        let wanted = wanted.clone();
        answer(|done| unsafe {
            let block = RcBlock::new(move |all: NonNull<NSArray<NSUUID>>| {
                done(all.as_ref().iter().any(|one| *one == *wanted));
            });
            WKWebsiteDataStore::fetchAllDataStoreIdentifiers(&block, mtm);
        })
    }

    fn remove(key: &str) -> Option<bool> {
        answer(|done| page::remove_store(key, Box::new(done)))
    }

    fn refusal(identifier: &NSUUID) -> Option<String> {
        let mtm = MainThreadMarker::new().expect("main thread");
        answer(|done| unsafe {
            let block = RcBlock::new(move |problem: *mut NSError| {
                let why = problem
                    .as_ref()
                    .map(|problem| problem.localizedDescription().to_string());
                done(why.unwrap_or_default());
            });
            WKWebsiteDataStore::removeDataStoreForIdentifier_completionHandler(
                identifier, &block, mtm,
            );
        })
    }

    fn removed_in_time(key: &str) -> bool {
        pump_until(LONG, || remove(key) == Some(true))
    }

    fn one_store_goes_and_its_neighbour_keeps_its_cookie(run: &mut Run) {
        let (kept, kept_id) = open("neighbour");
        let (removed, removed_id) = open("removed");
        run.check(
            "both stores take a cookie",
            put_cookie(&kept) && put_cookie(&removed),
        );
        run.check(
            "both stores are on disk",
            listed(&kept_id) == Some(true) && listed(&removed_id) == Some(true),
        );
        run.check(
            "WebKit refuses a store something still holds",
            remove("removed") == Some(false) && listed(&removed_id) == Some(true),
        );
        drop(removed);
        let released = removed_in_time("removed");
        if !released {
            eprintln!("WebKit says {:?}", refusal(&removed_id));
        }
        run.check(
            "the released store is gone from WebKit's list",
            released && listed(&removed_id) == Some(false),
        );
        let again = autoreleasepool(|_| page::store_for("removed", false)).expect("a store");
        run.check(
            "opening the removed store again makes nothing on disk",
            !unsafe { again.isPersistent() } && listed(&removed_id) == Some(false),
        );
        run.check(
            "its neighbour keeps its cookie",
            listed(&kept_id) == Some(true) && cookies(&kept) == Some(1),
        );
        run.check(
            "a default or private store is never removed",
            remove("") == Some(false) && remove("incognito:w@neighbour") == Some(false),
        );
        let (_, odd_id) = open("mail@home");
        run.check(
            "a profile whose id only looks private loses its store too",
            removed_in_time("mail@home") && listed(&odd_id) == Some(false),
        );
        drop(kept);
        run.check("cleaned up", removed_in_time("neighbour"));
    }

    fn settle(app: &AppCoordinator) {
        autoreleasepool(|_| {
            for _ in 0..12 {
                app.poll_parked();
                if app.pump().rounds == 0 && app.poll_parked() == 0 {
                    break;
                }
            }
        });
        pump(Duration::from_millis(20));
    }

    fn session(folder: &Path) -> Arc<BrowserStore> {
        std::fs::create_dir_all(folder).expect("a data folder");
        let opened = BrowserStore::open(DataDir::new(folder), LoadOptions::default());
        Arc::new(opened.expect("a session").0)
    }

    fn start(folder: &Path) -> Arc<AppCoordinator> {
        start_as(folder, true)
    }

    fn start_as(folder: &Path, data_dir_from_env: bool) -> Arc<AppCoordinator> {
        let engine = MockBrowserEngine::started().reporting(EngineBackend::Mac);
        engine.set_service_handler("ac_profile_data_delete", |_, _| {
            Ok(serde_json::json!({ "deleted": true }))
        });
        let engine: Arc<dyn BrowserEngine> = Arc::new(engine);
        let app = AppCoordinator::new(
            session(folder),
            engine,
            CoordinatorConfig {
                scratch: true,
                data_dir_from_env,
                data_dir: Some(folder.to_path_buf()),
                app_version: std::env::var(VERSION).ok(),
                ..CoordinatorConfig::default()
            },
        );
        app.set_waker(|| {});
        app.start();
        app.set_website_engine(SITE, Some(PageEngine::Webkit));
        settle(&app);
        app
    }

    fn act(app: &AppCoordinator, action: Action) -> ardia_state::Outcome {
        let outcome = autoreleasepool(|_| app.dispatch_action(action)).expect("action");
        settle(app);
        outcome
    }

    fn profile_with_a_page(app: &AppCoordinator, name: &str) -> (ProfileId, String, TabId) {
        let profile = act(
            app,
            Action::CreateProfile {
                name: name.into(),
                color: None,
                icon: None,
            },
        )
        .profile
        .expect("profile");
        let state = app.store().snapshot();
        let window = state
            .window_order
            .iter()
            .find(|id| {
                state
                    .window(id.as_str())
                    .is_some_and(|window| window.kind == WindowKind::Main)
            })
            .cloned()
            .expect("a main window");
        act(
            app,
            Action::SwitchProfile {
                window: window.clone(),
                profile: profile.clone(),
            },
        );
        let tab = act(
            app,
            Action::NewTab {
                window,
                tab: NewTab {
                    url: Some(SITE.into()),
                    profile: Some(profile.clone()),
                    ..NewTab::default()
                },
            },
        )
        .tab
        .expect("tab");
        let key = app.store().snapshot().engine_profile(&profile);
        (profile, key, tab)
    }

    fn names(folder: &Path, wanted: &str) -> Vec<PathBuf> {
        let Ok(entries) = std::fs::read_dir(folder) else {
            return Vec::new();
        };
        entries
            .flatten()
            .flat_map(|entry| match entry.path() {
                path if path.is_dir() => names(&path, wanted),
                path if holds(&path, wanted) => vec![path],
                _ => Vec::new(),
            })
            .collect()
    }

    fn holds(path: &Path, wanted: &str) -> bool {
        std::fs::read(path).is_ok_and(|bytes| {
            bytes
                .windows(wanted.len())
                .any(|part| part == wanted.as_bytes())
        })
    }

    fn leave_records(folder: &Path, key: &str, host: &str) -> usize {
        let chromium = folder.join("Chromium");
        let transport = certs::transport_file(&chromium, key);
        let coded = transport.file_stem().expect("a coded key").to_owned();
        let history = chromium.join("WebKit Tab History").join(coded);
        std::fs::create_dir_all(transport.parent().expect("a folder")).expect("transport folder");
        std::fs::create_dir_all(&history).expect("history folder");
        std::fs::write(&transport, format!("{{\"{host}\":{{}}}}")).expect("transport file");
        std::fs::write(history.join("t-1.json"), host).expect("history file");
        site_data::with_ledger(Some(folder), |ledger| {
            let entry = ledger.entry(key.to_owned()).or_default();
            entry.sites.insert(host.to_owned(), Default::default());
        });
        site_data::save_now();
        pump_until(LONG, || holds(&folder.join(site_data::DOC), host));
        names(folder, host).len()
    }

    fn read_storage(key: &str) {
        let mut read = site_data::read_with_cookie_completion(
            key,
            &["127.0.0.1".to_owned()],
            &["http://127.0.0.1:9".to_owned()],
            || {},
            Rc::new(|| true),
            || true,
        );
        pump_until(LONG, || {
            autoreleasepool(|_| (&mut read).now_or_never().is_some())
        });
    }

    fn question(app: &AppCoordinator, profile: &ProfileId) -> String {
        let mut reply = UiHost::data_deleted_with(app, profile);
        let mut answer = None;
        pump_until(LONG, || {
            answer = reply.try_recv().ok().flatten();
            answer.is_some()
        });
        delete_profile_question("Work", answer.expect("which data goes")).message
    }

    fn toasts(app: &AppCoordinator) -> String {
        let state = app.store().snapshot();
        let windows = state.windows.values();
        let toasts = windows.flat_map(|window| window.chrome.toasts.iter());
        toasts.map(|toast| toast.message.as_str()).collect()
    }

    fn an_instance_without_its_own_stores_leaves_them_and_says_so(run: &mut Run, folder: &Path) {
        let app = start_as(&folder.join("data-dir-only"), false);
        let (work, key, tab) = profile_with_a_page(&app, "Work");
        let (store, identifier) = open(&key);
        run.check(
            "a page of an instance started with only --data-dir takes a cookie",
            page::has(&tab) && put_cookie(&store),
        );
        run.check(
            "its confirmation says the data of WebKit pages stays",
            question(&app, &work).contains("except the data of pages opened with WebKit"),
        );
        act(&app, Action::DeleteProfile { profile: work });
        let done = pump_until(LONG, || {
            settle(&app);
            let state = app.store().snapshot();
            state.persisted.data_to_delete.is_empty()
        });
        let state = app.store().snapshot();
        run.check(
            "it says nothing went wrong, because its confirmation told already",
            done && toasts(&app).is_empty(),
        );
        run.check(
            "it notes no WebKit part and never touches the store",
            state.persisted.data_to_delete.is_empty()
                && listed(&identifier) == Some(true)
                && cookies(&store) == Some(1),
        );
        drop(store);
        drop(app);
        run.check("cleaned up", removed_in_time(&key));
    }

    fn the_confirmation_is_true_for_webkit_data(run: &mut Run, folder: &Path) {
        let app = start(folder);
        let (work, work_key, work_tab) = profile_with_a_page(&app, "Work");
        let (side, side_key, side_tab) = profile_with_a_page(&app, "Side");
        let (alias, _, alias_tab) = profile_with_a_page(&app, "Alias");
        act(
            &app,
            Action::ShareProfileData {
                profile: alias.clone(),
                with: side,
            },
        );
        run.check(
            "the profiles have WebKit pages",
            page::has(&work_tab) && page::has(&side_tab),
        );
        let ids = [&work_key, &side_key].map(|key| {
            let (store, identifier) = open(key);
            run.check("the profile's store takes a cookie", put_cookie(&store));
            read_storage(key);
            identifier
        });
        run.check(
            "both profiles leave three records of the sites they opened",
            leave_records(folder, &work_key, "work.example") == 3
                && leave_records(folder, &side_key, "side.example") == 3,
        );

        run.check(
            "deleting a profile with its own data promises that all of it is removed",
            question(&app, &work).starts_with("All data associated with this Profile"),
        );
        app.dispatch_action(Action::DeleteProfile { profile: work })
            .expect("the profile goes");
        let state = app.store().snapshot();
        let mut noted = state.persisted.data_to_delete.iter();
        run.check(
            "the deletion is noted with a WebKit part",
            noted.any(|note| note.data == work_key && note.webkit.is_some()),
        );
        let gone = pump_until(LONG, || {
            settle(&app);
            listed(&ids[0]) == Some(false) && names(folder, "work.example").is_empty()
        });
        if !gone {
            let left = names(folder, "work.example");
            eprintln!("left {left:?}, WebKit says {:?}", refusal(&ids[0]));
        }
        run.check("nothing of the deleted profile is left on disk", gone);

        run.check(
            "deleting a profile that shares its data says the data stays",
            question(&app, &alias).contains("its browsing data stays on this computer"),
        );
        act(&app, Action::DeleteProfile { profile: alias });
        let done = pump_until(LONG, || {
            settle(&app);
            let state = app.store().snapshot();
            state.persisted.data_to_delete.is_empty()
        });
        let (store, _) = open(&side_key);
        run.check(
            "the data that was said to stay is all there",
            done && listed(&ids[1]) == Some(true)
                && cookies(&store) == Some(1)
                && names(folder, "side.example").len() == 3,
        );
        autoreleasepool(|_| {
            page::close(&side_tab);
            page::close(&alias_tab);
        });
        drop(store);
        drop(app);
        run.check("cleaned up the app's store", removed_in_time(&side_key));
    }

    fn in_its_own_process(part: &str) -> Option<String> {
        in_a_process_with(part, &[])
    }

    fn in_a_process_with(part: &str, set: &[(&str, &str)]) -> Option<String> {
        let made = std::process::Command::new(std::env::current_exe().ok()?)
            .arg("webkit_store_removal")
            .env(PART, part)
            .envs(set.iter().copied())
            .stderr(std::process::Stdio::piped())
            .output()
            .ok()?;
        let said = String::from_utf8_lossy(&made.stderr).into_owned();
        eprintln!("{part} ended with {}: {}", made.status, said.trim());
        made.status.success().then_some(said)
    }

    fn left_store(key: &str) -> Retained<NSUUID> {
        in_its_own_process(&format!("leave {key}"))
            .and_then(|said| {
                let id = said.lines().find_map(|line| line.strip_prefix("made "))?;
                NSUUID::initWithUUIDString(NSUUID::alloc(), &NSString::from_str(id))
            })
            .expect("an earlier launch leaves a store")
    }

    fn says(words: &str, set: &[(&str, &str)]) -> Option<bool> {
        Some(in_a_process_with("launch", set)?.contains(words))
    }

    fn leave_note(folder: &Path, key: &str, chromium_done: bool) {
        let store = session(folder);
        store.set_removes_webkit_data(true);
        let profile = ProfileId::new(key);
        store
            .dispatch(Action::CreateProfileAs {
                id: profile.clone(),
                name: key.into(),
                color: None,
                icon: None,
            })
            .expect("a profile");
        store
            .dispatch(Action::DeleteProfile {
                profile: profile.clone(),
            })
            .expect("a deleted profile");
        if chromium_done {
            let state = store.snapshot();
            let mut notes = state.persisted.data_to_delete.iter();
            let note = notes.find(|note| note.profile == profile).expect("a note");
            store.profile_data_deleted(note).expect("Chromium's part");
        }
        assert!(store.flush(Duration::from_secs(LONG)));
    }

    fn noted(folder: &Path) -> Vec<Option<WebkitData>> {
        let state = session(folder).snapshot();
        let notes = state.persisted.data_to_delete.iter();
        notes.map(|note| note.webkit.clone()).collect()
    }

    fn a_launch_finishes_a_removal_and_never_dies_of_it_twice(run: &mut Run, folder: &Path) {
        let folder = &folder.join(LAUNCHES);
        let waiting = [Some(WebkitData::Waiting)];
        let identifier = left_store("first");
        leave_note(folder, "first", false);
        run.check(
            "a launch that hasn't used WebKit yet finishes both parts of a noted deletion",
            noted(folder) == waiting
                && in_its_own_process("launch").is_some()
                && noted(folder).is_empty()
                && listed(&identifier) == Some(false),
        );
        let identifier = left_store("second");
        leave_note(folder, "second", true);
        run.check(
            "a launch dies while it removes a store",
            noted(folder) == waiting
                && in_a_process_with("launch", &[(VERSION, "1.0"), DIES]).is_none()
                && matches!(&noted(folder)[..], [Some(WebkitData::Trying(by))] if by.starts_with("1.0 on ")),
        );
        run.check(
            "the next launch leaves that store alone, starts and says that data is left",
            says("still on this computer", &[(VERSION, "1.0"), DIES]) == Some(true)
                && listed(&identifier) == Some(true),
        );
        let later = left_store("later");
        leave_note(folder, "later", true);
        run.check(
            "the launch after that leaves it alone too and says nothing, though it removes another",
            says("still on this computer", &[(VERSION, "1.0")]) == Some(false)
                && listed(&later) == Some(false)
                && listed(&identifier) == Some(true),
        );
        run.check(
            "a launch after an update removes it",
            in_a_process_with("launch", &[(VERSION, "1.1")]).is_some()
                && noted(folder).is_empty()
                && listed(&identifier) == Some(false),
        );
        let identifier = left_store("third");
        leave_note(folder, "third", true);
        let store = session(folder);
        let mut state = (*store.snapshot()).clone();
        let mut again = Profile::new(ProfileId::new("fresh"), "Fresh", ProfileColor::Blue, 0);
        again.data_id = Some("third".into());
        Arc::make_mut(&mut state.profile_order).push(again.id.clone());
        Arc::make_mut(&mut state.profiles).insert(again.id.clone(), Arc::new(again));
        store.replace(state);
        assert!(store.flush(Duration::from_secs(LONG)));
        drop(store);
        run.check(
            "a launch leaves a store alone that a new profile uses, and forgets the note",
            in_its_own_process("launch").is_some()
                && noted(folder).is_empty()
                && listed(&identifier) == Some(true),
        );
        let store = session(folder);
        store.set_removes_webkit_data(true);
        let profile = ProfileId::new("fresh");
        store
            .dispatch(Action::DeleteProfile { profile })
            .expect("the new profile goes too");
        assert!(store.flush(Duration::from_secs(LONG)));
        drop(store);
        run.check(
            "and removes it once that profile is deleted as well",
            noted(folder) == waiting
                && in_its_own_process("launch").is_some()
                && noted(folder).is_empty()
                && listed(&identifier) == Some(false),
        );
    }

    fn launch() -> bool {
        let folder = PathBuf::from(std::env::var_os("ARDIA_DATA_DIR").expect("a made-up folder"));
        let app = start(&folder.join(LAUNCHES));
        let store = app.store();
        let settled = pump_until(LONG, || {
            settle(&app);
            let state = store.snapshot();
            let mut left = state.persisted.data_to_delete.iter();
            left.all(|note| note.chromium_done && matches!(note.webkit, Some(WebkitData::Told(_))))
        });
        eprintln!("said {}", toasts(&app));
        settled && store.flush(Duration::from_secs(LONG))
    }

    fn leave_a_store(key: &str) -> bool {
        let (store, identifier) = open(key);
        eprintln!("made {}", identifier.UUIDString());
        put_cookie(&store) && listed(&identifier) == Some(true)
    }

    fn remove_before_any_page(key: &str) -> bool {
        let began = Instant::now();
        let mut held = Duration::ZERO;
        let gone = answer(|done| {
            page::remove_store(key, Box::new(done));
            held = began.elapsed();
        });
        eprintln!(
            "held the main thread {held:?}, answered after {:?}",
            began.elapsed()
        );
        gone == Some(true)
    }

    fn a_process_that_never_used_webkit_removes_a_store(run: &mut Run) {
        let identifier = left_store("earlier");
        run.check(
            "an earlier launch left a store",
            listed(&identifier) == Some(true),
        );
        run.check(
            "a launch that hasn't used WebKit yet removes it",
            in_its_own_process("remove earlier").is_some() && listed(&identifier) == Some(false),
        );
        run.check(
            "and says a store that never existed is gone",
            in_its_own_process("remove never-opened").is_some(),
        );
    }

    pub fn run() -> i32 {
        if let Ok(part) = std::env::var(PART) {
            return i32::from(!match part.split_once(' ') {
                Some(("leave", key)) => leave_a_store(key),
                Some(("remove", key)) => remove_before_any_page(key),
                _ => launch(),
            });
        }
        let folder = tempfile::tempdir().expect("a made-up data folder");
        unsafe {
            std::env::set_var("ARDIA_DATA_DIR", folder.path());
            std::env::set_var("ARDIA_BACKGROUND", "1");
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let _: bool = msg_send![app, setActivationPolicy: 2isize];
        }
        let mut run = Run {
            failures: Vec::new(),
            passed: 0,
        };
        one_store_goes_and_its_neighbour_keeps_its_cookie(&mut run);
        a_process_that_never_used_webkit_removes_a_store(&mut run);
        the_confirmation_is_true_for_webkit_data(&mut run, folder.path());
        an_instance_without_its_own_stores_leaves_them_and_says_so(&mut run, folder.path());
        a_launch_finishes_a_removal_and_never_dies_of_it_twice(&mut run, folder.path());
        eprintln!("{} passed, {} failed", run.passed, run.failures.len());
        i32::from(!run.failures.is_empty())
    }
}
