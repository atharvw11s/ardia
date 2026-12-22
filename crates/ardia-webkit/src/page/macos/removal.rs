use std::collections::HashSet;

use ardia_state::ProfileId;
use objc2::rc::autoreleasepool;
use objc2_foundation::NSArray;

use super::*;

thread_local! {
    static REMOVED: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

pub(super) fn was_removed(profile: &str) -> bool {
    REMOVED.with(|removed| removed.borrow().contains(profile))
}

fn let_go(profile: &str) {
    REMOVED.with(|removed| removed.borrow_mut().insert(profile.to_owned()));
    crate::site_data::native::close(profile);
    crate::site_sync::native::unwatch(profile);
    crate::downloads::release_hosts(profile);
    if let Some(store) = STORES.with(|stores| stores.borrow_mut().remove(profile)) {
        crate::notification_workers::detach_workers(&store);
    }
}

fn start_webkit(identifier: &NSUUID, mtm: MainThreadMarker) {
    drop(unsafe { WKWebsiteDataStore::dataStoreForIdentifier(identifier, mtm) });
}

pub fn remove_store(profile: &str, done: Box<dyn FnOnce(bool) + Send>) {
    let (Some(mtm), Some(identifier), false) = (
        MainThreadMarker::new(),
        store_uuid(profile),
        profile.is_empty() || ProfileId::new(profile).is_incognito(),
    ) else {
        return done(false);
    };
    autoreleasepool(|_| {
        let_go(profile);
        start_webkit(&identifier, mtm);
    });
    #[cfg(any(test, feature = "test-hooks"))]
    if std::env::var_os("ARDIA_TEST_DIE_REMOVING").is_some() {
        std::process::abort();
    }
    let join = join_clears(done);
    clear_history(profile, None, clear_part(&join));
    crate::certs::forget_transport(profile, None, clear_part(&join));
    let (removing, store) = (identifier.clone(), Cell::new(Some(clear_part(&join))));
    settle_clear_part(&join, true);
    let carried = crate::counted::carried();
    let answered = RcBlock::new(move |problem: *mut NSError| {
        let _counting = carried.enter();
        if let Some(problem) = unsafe { problem.as_ref() } {
            let why = problem.localizedDescription();
            log::info!("WebKit didn't remove a deleted profile's data: {why}");
        }
        let (removing, store) = (removing.clone(), Cell::new(store.take()));
        let listed = RcBlock::new(move |stores: NonNull<NSArray<NSUUID>>| {
            let left = unsafe { stores.as_ref() }.iter().any(|id| *id == *removing);
            if let Some(store) = store.take() {
                store(!left);
            }
        });
        unsafe { WKWebsiteDataStore::fetchAllDataStoreIdentifiers(&listed, mtm) };
    });
    unsafe {
        WKWebsiteDataStore::removeDataStoreForIdentifier_completionHandler(
            &identifier,
            &answered,
            mtm,
        );
    }
}
