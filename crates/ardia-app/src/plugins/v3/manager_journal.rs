use std::sync::Arc;

use super::super::launch_gap::{LaunchGap, Observe};
use super::{Manager, PluginCtx};

impl Manager {
    fn drop_profile_stores(&self, profile: &str) {
        self.profile_gate.revoke_with(profile, || {
            let running: Vec<Arc<PluginCtx>> = self
                .plugins
                .lock()
                .values()
                .filter_map(|entry| entry.running.as_ref().map(|r| Arc::clone(&r.ctx)))
                .collect();
            for ctx in running {
                ctx.stores.invalidate_profile_locked(profile);
            }
        });
    }

    pub(crate) fn start_journal_watch(self: &Arc<Self>) {
        self.watch_journal(None);
    }

    pub(crate) fn start_journal_watch_from(self: &Arc<Self>, gap: LaunchGap) {
        self.watch_journal(Some(gap));
    }

    fn watch_journal(self: &Arc<Self>, gap: Option<LaunchGap>) {
        if self.closing() || self.journal_watch.lock().is_some() {
            return;
        }
        self.journal
            .rewrite_without_purged(gap.as_ref().map(LaunchGap::purge_path));
        match &gap {
            Some(gap) => self.journal.prime(gap.opened_at()),
            None => {
                if let Some(state) = self.env.state() {
                    self.journal.prime(&state);
                }
            }
        }
        let journal = Arc::clone(&self.journal);
        let data_dir = self.config.data_dir.clone();
        let settle = (Arc::clone(&journal), data_dir.clone());
        let weak = Arc::downgrade(self);
        let observe: Observe = Arc::new(move |update| {
            let deleted_profiles =
                journal.observe_update(&update.state, &update.history_deleted_profiles);
            for profile in deleted_profiles {
                if let Some(manager) = weak.upgrade() {
                    manager.drop_profile_stores(&profile);
                }
                journal.enqueue_wipe_profile(data_dir.clone(), profile);
            }
        });
        let (guard, saved) = match gap {
            Some(gap) => {
                let (guard, saved) = gap.hand_over(&observe);
                (Some(guard), saved)
            }
            None => (
                self.env
                    .watch_updates(Box::new(move |update| observe(update))),
                None,
            ),
        };
        if let Some(state) = self.env.state() {
            let (journal, data_dir) = settle;
            journal.settle_purges(&data_dir, &state, saved);
        }
        let mut slot = self.journal_watch.lock();
        if self.closing() || slot.is_some() {
            return;
        }
        *slot = guard;
    }
}
