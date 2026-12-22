use std::collections::{BTreeSet, VecDeque};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ardia_state::{BrowserState, ProfileId};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{DiskOp, EventJournal, Inner, JournalEvent, prepare_rewrite_journal};
use crate::plugins::v3::grants::GRANTS_FOLDER;

const NAVIGATION: &str = "navigation";
const PREFIX: &str = "journal-purge-";
const MAX_BYTES: u64 = 1024 * 1024;
const LANDING_WAIT: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Purges {
    pub profiles: BTreeSet<String>,
    pub engine_profiles: BTreeSet<String>,
    pub deleted_profiles: BTreeSet<String>,
}

impl Purges {
    pub fn note(
        &mut self,
        previous: &BrowserState,
        state: &BrowserState,
        history_deleted: &[ProfileId],
    ) -> bool {
        let before = self.clone();
        for profile in history_deleted.iter().filter(|id| !id.is_incognito()) {
            self.profiles.insert(profile.to_string());
            self.engine_profiles.insert(state.engine_profile(profile));
        }
        for (engine, history) in previous.history.iter() {
            if ProfileId::new(engine.as_str()).is_incognito() {
                continue;
            }
            let left = state.history.get(engine).map_or(0, |history| history.len());
            if left < history.len() {
                self.engine_profiles.insert(engine.clone());
            }
        }
        let gone = previous
            .profiles
            .keys()
            .filter(|id| !id.is_incognito() && !state.profiles.contains_key(*id));
        for profile in gone {
            self.profiles.insert(profile.to_string());
            self.deleted_profiles.insert(profile.to_string());
            let engine = previous.engine_profile(profile);
            let still_used = state
                .profiles
                .keys()
                .any(|id| !id.is_incognito() && state.engine_profile(id) == engine);
            if !still_used {
                self.engine_profiles.insert(engine);
            }
        }
        *self != before
    }

    pub fn save_later(&self, file: &Path) {
        match serde_json::to_vec(self) {
            Ok(bytes) => ardia_fs::durable::save_later(
                file.to_path_buf(),
                bytes,
                ardia_fs::durable::Options::PLAIN.private(),
            ),
            Err(problem) => {
                log::warn!(target: "ardia_app::plugins::v3", "a journal purge wasn't saved: {problem}");
            }
        }
    }
}

pub fn new_file(data_dir: &Path) -> PathBuf {
    data_dir
        .join(GRANTS_FOLDER)
        .join(format!("{PREFIX}{}.json", uuid::Uuid::new_v4().simple()))
}

pub fn on_disk_within(file: &Path, wait: Duration) -> bool {
    ardia_fs::durable::flush_path(file, wait)
}

pub(super) fn forget(files: &[PathBuf]) {
    for file in files {
        let gone = on_disk_within(file, LANDING_WAIT)
            && std::fs::remove_file(file)
                .map_or_else(|problem| problem.kind() == ErrorKind::NotFound, |()| true);
        if !gone {
            Purges::default().save_later(file);
        }
    }
}

fn drop_every_address(events: &mut VecDeque<JournalEvent>) -> bool {
    let before = events.len();
    events.retain(|event| event.kind != NAVIGATION);
    events.len() != before
}

fn is_purge(path: &Path) -> bool {
    path.extension().is_some_and(|ending| ending == "json")
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with(PREFIX))
}

#[derive(Default)]
pub(super) struct OwedPurges {
    files: Vec<(PathBuf, Purges)>,
    rewrite: bool,
}

impl OwedPurges {
    pub(super) fn apply(data_dir: &Path, events: &mut VecDeque<JournalEvent>) -> OwedPurges {
        let mut owed = OwedPurges::default();
        let entries = match std::fs::read_dir(data_dir.join(GRANTS_FOLDER)) {
            Ok(entries) => entries,
            Err(problem) if problem.kind() == ErrorKind::NotFound => return owed,
            Err(problem) => {
                log::warn!(target: "ardia_app::plugins::v3", "the journal purges couldn't be listed, so every page address leaves the journal: {problem}");
                owed.rewrite = drop_every_address(events);
                return owed;
            }
        };
        for file in entries.flatten().map(|entry| entry.path()) {
            if !is_purge(&file) {
                continue;
            }
            let read = crate::plugins::folders::read_regular_capped(&file, MAX_BYTES)
                .ok()
                .and_then(|text| serde_json::from_str::<Purges>(&text).ok());
            let before = events.len();
            match &read {
                Some(purges) => {
                    events.retain(|event| !about(event, &purges.profiles, &purges.engine_profiles))
                }
                None => {
                    log::warn!(target: "ardia_app::plugins::v3", "a journal purge couldn't be read, so every page address leaves the journal");
                    drop_every_address(events);
                }
            }
            owed.rewrite |= events.len() != before;
            owed.files.push((file, read.unwrap_or_default()));
        }
        owed
    }
}

pub(super) fn keep_storage_wipes(files: Vec<(PathBuf, Purges)>) {
    for (file, purges) in files {
        if purges.deleted_profiles.is_empty() {
            forget(&[file]);
            continue;
        }
        let left = Purges {
            deleted_profiles: purges.deleted_profiles,
            ..Purges::default()
        };
        left.save_later(&file);
        on_disk_within(&file, LANDING_WAIT);
    }
}

impl EventJournal {
    pub fn rewrite_without_purged(&self, still_written: Option<&Path>) {
        let (files, rewrite) = {
            let mut owed = self.owed_purges.lock();
            let mut files = owed.files.clone();
            files.retain(|(file, _)| Some(file.as_path()) != still_written);
            (files, std::mem::take(&mut owed.rewrite))
        };
        let rewrite = rewrite
            .then(|| prepare_rewrite_journal(&mut self.inner.lock(), true))
            .flatten();
        if let Some(rewrite) = rewrite {
            self.send_disk(rewrite);
        }
        if !files.is_empty() {
            self.send_disk(DiskOp::KeepStorageWipes(files));
        }
    }

    pub fn settle_purges(&self, data_dir: &Path, state: &BrowserState, saved: Option<PathBuf>) {
        let owed = std::mem::take(&mut *self.owed_purges.lock());
        let mut files: Vec<PathBuf> = saved.into_iter().collect();
        for (file, purges) in owed.files {
            files.push(file);
            for profile in purges.deleted_profiles {
                if !state
                    .profiles
                    .contains_key(&ProfileId::new(profile.as_str()))
                {
                    self.send_disk(DiskOp::WipeProfile {
                        data_dir: data_dir.to_path_buf(),
                        profile,
                    });
                }
            }
        }
        if !files.is_empty() {
            self.send_disk(DiskOp::Forget(files));
        }
    }
}

fn about(
    entry: &JournalEvent,
    profile_ids: &BTreeSet<String>,
    engine_profiles: &BTreeSet<String>,
) -> bool {
    if entry.kind != NAVIGATION {
        return false;
    }
    let profile_id = entry
        .payload
        .get("profileId")
        .and_then(Value::as_str)
        .unwrap_or("");
    if profile_ids.contains(profile_id) {
        return true;
    }
    let engine_profile = entry
        .payload
        .get("engineProfile")
        .and_then(Value::as_str)
        .unwrap_or(if profile_id == ardia_state::ids::DEFAULT_PROFILE_ID {
            ""
        } else {
            profile_id
        });
    engine_profiles.contains(engine_profile)
}

pub(super) fn purge_navigations(
    inner: &mut Inner,
    profile_ids: &BTreeSet<String>,
    engine_profiles: &BTreeSet<String>,
) -> bool {
    let before = inner.events.len();
    inner
        .events
        .retain(|entry| !about(entry, profile_ids, engine_profiles));
    if inner.events.len() == before {
        return false;
    }
    inner.earliest_seq = inner.events.front().map_or(inner.next_seq, |e| e.seq);
    true
}

#[cfg(test)]
mod tests;
