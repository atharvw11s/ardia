use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use ardia_state::BrowserState;
use ardia_state::profiles::{ProfileDataToDelete, WebkitData};
use ardia_ui::settings::DeletedData;
use futures::channel::{mpsc, oneshot};
use futures::future::{LocalBoxFuture, ready};
use futures::{FutureExt as _, StreamExt as _};

use super::{page, site_data};
use crate::coordinator::AppCoordinator;

const ROUNDS: u32 = 4;
const ANSWER_WITHIN: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum DataLeft {
    Nothing,
    Known,
    UntilRestart,
    Unanswered,
    UntilUpdate,
    Refused,
}

trait StoreRemover {
    fn remove(&self, store: &str) -> LocalBoxFuture<'static, bool>;
}

struct Removal {
    running: String,
    note: Box<dyn Fn(Option<WebkitData>) -> LocalBoxFuture<'static, bool>>,
    remover: Box<dyn StoreRemover>,
    in_use: Box<dyn Fn(&str) -> bool>,
    pause: Box<dyn Fn(Duration) -> LocalBoxFuture<'static, ()>>,
}

impl Removal {
    async fn finish(&self, store: &str, noted: WebkitData) -> DataLeft {
        match noted {
            WebkitData::Trying(died) if died == self.running && !(self.in_use)(store) => {
                log::warn!("removing WebKit data didn't end last time, so it waits for an update");
                return DataLeft::UntilUpdate;
            }
            WebkitData::Told(died) if died == self.running && !(self.in_use)(store) => {
                return DataLeft::Known;
            }
            WebkitData::Newer(_) => return DataLeft::Refused,
            WebkitData::Trying(_) | WebkitData::Told(_) | WebkitData::Waiting => {}
        }
        for round in 0..ROUNDS {
            if round > 0 {
                (self.pause)(Duration::from_secs(1 << (round - 1))).await;
            }
            let trying = WebkitData::Trying(self.running.clone());
            let left = if store.is_empty() || (self.in_use)(store) {
                DataLeft::Refused
            } else if !(self.note)(Some(trying)).await {
                drop((self.note)(Some(WebkitData::Waiting)));
                return DataLeft::UntilRestart;
            } else if (self.in_use)(store) {
                DataLeft::Refused
            } else if self.remover.remove(store).await {
                DataLeft::Nothing
            } else {
                (self.note)(Some(WebkitData::Waiting)).await;
                continue;
            };
            (self.note)(None).await;
            return left;
        }
        DataLeft::UntilRestart
    }
}

struct WebKitStores {
    data_dir: PathBuf,
}

impl StoreRemover for WebKitStores {
    fn remove(&self, store: &str) -> LocalBoxFuture<'static, bool> {
        let (done, answer) = oneshot::channel();
        let (dir, key) = (self.data_dir.clone(), store.to_owned());
        let forgotten =
            crate::counted::prepare_in_background(None, "ardia-site-ledger", move || {
                site_data::forget_profile(Some(&dir), &key)
            });
        page::remove_store(store, Box::new(|gone| _ = done.send(gone)));
        let gone = async move { forgotten.await.is_ok() && answer.await == Ok(true) };
        site_data::with_deadline(gone, ANSWER_WITHIN, false).boxed_local()
    }
}

fn owns_store_scope(scratch: bool, folder_from_env: bool, env_names_folder: bool) -> bool {
    folder_from_env || (!scratch && !env_names_folder)
}

impl AppCoordinator {
    pub(crate) fn owns_webkit_stores(&self) -> bool {
        let config = self.config();
        let named = std::env::var_os(crate::cli::DATA_DIR_ENV).is_some_and(|dir| !dir.is_empty());
        self.offers_webkit()
            && config.data_dir.is_some()
            && owns_store_scope(config.scratch, config.data_dir_from_env, named)
    }

    fn running_build(&self) -> String {
        let app = self.config().app_version.clone();
        let app = app.unwrap_or_else(crate::cli::current_app_version);
        let system = crate::telemetry::os_version().unwrap_or_default();
        format!("{app} on {system}")
    }

    fn webkit_removal(&self, left: ProfileDataToDelete) -> Option<Removal> {
        let config = self.config();
        let data_dir = config
            .data_dir
            .clone()
            .filter(|_| self.owns_webkit_stores())?;
        let (noting, browser, clock) = (
            Arc::clone(self.store()),
            Arc::clone(self.store()),
            self.clock(),
        );
        let asked = left.clone();
        Some(Removal {
            running: self.running_build(),
            note: Box::new(move |now| {
                let noted = noting.note_webkit_data(&left, now).is_ok();
                let (tell, mut saves) = mpsc::unbounded();
                noting.when_session_saved(move |saved| _ = tell.unbounded_send(saved));
                async move { noted && saves.next().await == Some(true) }.boxed_local()
            }),
            remover: Box::new(WebKitStores { data_dir }),
            in_use: Box::new(move |store| {
                browser.read(|state| {
                    let mut notes = state.persisted.data_to_delete.iter();
                    state.profiles.values().any(|p| p.engine_profile() == store)
                        || !notes.any(|note| note.whole_folder && note.is_same_deletion(&asked))
                })
            }),
            pause: Box::new(move |delay| {
                let slept = clock.sleep("ardia-webkit-store-removal", delay);
                slept.map(|_| ()).boxed_local()
            }),
        })
    }

    fn webkit_data_removal(
        &self,
        left: &ProfileDataToDelete,
    ) -> Option<LocalBoxFuture<'static, DataLeft>> {
        let (noted, store) = (left.webkit.clone()?, left.data.clone());
        let removal = self.webkit_removal(left.clone())?;
        let (shown, windows) = oneshot::channel();
        self.after_first_windows(|_| _ = shown.send(()));
        self.wake();
        let work = async move {
            match windows.await {
                Ok(()) => removal.finish(&store, noted).await,
                Err(_) => DataLeft::UntilRestart,
            }
        };
        Some(work.boxed_local())
    }

    pub(crate) fn remove_webkit_data(
        &self,
        state: &BrowserState,
        note: &ProfileDataToDelete,
        deletes: DeletedData,
    ) -> Option<LocalBoxFuture<'static, DataLeft>> {
        let mut notes = state.persisted.data_to_delete.iter();
        let left = notes.find(|left| left.is_same_deletion(note));
        match deletes {
            DeletedData::AllButWebkit => Some(ready(DataLeft::Known).boxed_local()),
            DeletedData::Everything => self.webkit_data_removal(left?),
            DeletedData::OnlyContainers | DeletedData::Nothing => {
                self.keep_webkit_data(left?);
                None
            }
        }
    }

    fn keep_webkit_data(&self, left: &ProfileDataToDelete) {
        if left.webkit.is_some() && self.owns_webkit_stores() {
            let _ = self.store().note_webkit_data(left, None);
        }
    }

    pub(crate) fn finish_webkit_data(&self, left: &ProfileDataToDelete) {
        if !left.whole_folder {
            return self.keep_webkit_data(left);
        }
        if let Some(removal) = self.webkit_data_removal(left) {
            let (me, note) = (self.weak(), left.clone());
            self.spawn(async move {
                if removal.await == DataLeft::UntilUpdate
                    && let Some(me) = me.upgrade()
                    && me.tell_data_left(&note, DataLeft::UntilUpdate)
                {
                    me.note_told_of_webkit_data(&note);
                }
            });
        }
    }

    pub(crate) fn note_told_of_webkit_data(&self, note: &ProfileDataToDelete) {
        let told = WebkitData::Told(self.running_build());
        let _ = self.store().note_webkit_data(note, Some(told));
    }
}

#[cfg(test)]
mod tests;
