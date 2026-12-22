pub(crate) fn run() {
    std::process::exit(macos::run());
}

mod macos {
    use std::ptr::NonNull;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use ardia_app::webkit::page;
    use block2::RcBlock;
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::AnyObject;
    use objc2::{AllocAnyThread, MainThreadMarker};
    use objc2::{class, msg_send};
    use objc2_foundation::{NSArray, NSDictionary, NSError, NSHTTPCookie, NSString, NSURL, NSUUID};
    use objc2_web_kit::WKWebsiteDataStore;

    use crate::common::native::{Run, pump_until};

    const LONG: u64 = 60;
    const PART: &str = "ARDIA_TEST_STORE_REMOVAL_PART";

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

    fn in_its_own_process(part: &str) -> Option<String> {
        let made = std::process::Command::new(std::env::current_exe().ok()?)
            .arg("webkit_store_removal")
            .env(PART, part)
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
                _ => false,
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
        eprintln!("{} passed, {} failed", run.passed, run.failures.len());
        i32::from(!run.failures.is_empty())
    }
}
