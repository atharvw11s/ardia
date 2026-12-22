use super::*;
use crate::profiles::{ProfileDataToDelete, WebkitData};
use crate::store::BrowserStore;

impl BrowserState {
    pub fn data_to_delete_with(&self, id: &ProfileId) -> Option<ProfileDataToDelete> {
        let profile = self.profiles.get(id)?;
        let data = self.engine_profile(id);
        let mut others = self.profiles.keys().filter(|other| *other != id);
        let whole_folder = !others.any(|other| self.engine_profile(other) == data);
        Some(ProfileDataToDelete {
            profile: id.clone(),
            name: profile.name.clone(),
            containers: profile.containers.iter().map(|c| c.id.clone()).collect(),
            whole_folder,
            webkit: (whole_folder && self.removes_webkit_data && !data.is_empty())
                .then_some(WebkitData::Waiting),
            data,
            chromium_done: false,
            extra: Default::default(),
        })
    }
}

impl Tx<'_> {
    pub(super) fn note_data_to_delete(&mut self, id: &ProfileId) {
        let Some(mut new) = self.s.data_to_delete_with(id) else {
            return;
        };
        let notes = &mut Arc::make_mut(&mut self.s.persisted).data_to_delete;
        if let Some(at) = notes.iter().position(|old| old.is_same_deletion(&new)) {
            let mut old = notes.remove(at);
            old.containers.retain(|id| !new.containers.contains(id));
            new.containers.append(&mut old.containers);
            new.extra = old.extra;
            if new.whole_folder {
                new.webkit = old.webkit.or(new.webkit);
            }
        }
        if new.whole_folder || !new.containers.is_empty() || !new.extra.is_empty() {
            notes.push(new);
        }
    }

    fn data_deleted(&mut self, finished: &ProfileDataToDelete) {
        let mut notes = self.s.persisted.data_to_delete.iter();
        if notes.any(|left| left.is_same_deletion(finished)) {
            let persisted = Arc::make_mut(&mut self.s.persisted);
            persisted.data_to_delete.retain_mut(|left| {
                if !left.is_same_deletion(finished) {
                    return true;
                }
                left.containers
                    .retain(|id| !finished.containers.contains(id));
                left.chromium_done = left.containers.is_empty();
                !left.is_done()
            });
            self.out.changes.note(Topics::PROFILES, false);
        }
    }

    fn webkit_data(
        &mut self,
        of: &ProfileDataToDelete,
        now: Option<WebkitData>,
    ) -> Result<(), ActionError> {
        let notes = &mut Arc::make_mut(&mut self.s.persisted).data_to_delete;
        let may_note = |left: &ProfileDataToDelete| left.whole_folder || now.is_none();
        let note = notes
            .iter_mut()
            .find(|left| left.is_same_deletion(of) && may_note(left));
        note.ok_or_else(|| ActionError::NoProfile(of.profile.to_string()))?
            .webkit = now;
        notes.retain(|left| !left.is_same_deletion(of) || !left.is_done());
        self.out.changes.note(Topics::PROFILES, false);
        Ok(())
    }
}

impl BrowserStore {
    pub fn profile_data_deleted(&self, finished: &ProfileDataToDelete) -> Result<(), ActionError> {
        self.dispatch_batch_with(|tx| {
            tx.data_deleted(finished);
            Ok(())
        })
        .map(drop)
    }

    pub fn note_webkit_data(
        &self,
        of: &ProfileDataToDelete,
        now: Option<WebkitData>,
    ) -> Result<(), ActionError> {
        self.dispatch_batch_with(|tx| tx.webkit_data(of, now))
            .map(drop)
    }

    pub fn set_removes_webkit_data(&self, removes: bool) {
        if self.read(|state| state.removes_webkit_data != removes) {
            let _ = self.dispatch_batch_with(|tx| {
                tx.s.removes_webkit_data = removes;
                tx.out.changes.note(Topics::LIVE, true);
                Ok(())
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::ids::IdGen;
    use crate::persistence::session::{LoadOptions, session_from_doc};
    use crate::profiles::WebkitData;
    use crate::{BrowserState, BrowserStore, ContainerId, ProfileId, actions::Action};
    use serde_json::{Value, json};
    use std::sync::Arc;

    fn reloaded(store: &BrowserStore) -> BrowserState {
        let state = store.snapshot();
        let saved: Value = serde_json::from_str(&state.session_json()).unwrap();
        assert_eq!(saved, state.to_session_value());
        let Value::Object(saved) = saved else {
            panic!("a session is an object");
        };
        let (data, dropped) = session_from_doc(saved, LoadOptions::default());
        assert_eq!(dropped, 0);
        BrowserState::from_session(data, 0)
    }

    #[test]
    fn a_deleted_profile_is_noted_with_its_containers_until_its_data_is_gone() {
        let store = BrowserStore::in_memory(BrowserState::default(), IdGen::new(1));
        let [work, side, bank] = ["work", "side", "bank"].map(ProfileId::new);
        for id in [&ProfileId::default_profile(), &work, &side, &bank] {
            let _ = store.dispatch(Action::CreateProfileAs {
                id: id.clone(),
                name: id.to_string(),
                color: None,
                icon: None,
            });
        }
        let share = |profile: &ProfileId| {
            store
                .dispatch(Action::ShareProfileData {
                    profile: profile.clone(),
                    with: work.clone(),
                })
                .unwrap();
        };
        let delete = |profile: &ProfileId| {
            store
                .dispatch(Action::DeleteProfile {
                    profile: profile.clone(),
                })
                .unwrap();
        };
        let containers = |profile: &ProfileId| -> Vec<ContainerId> {
            let state = store.snapshot();
            let own = state.profiles[profile].containers.iter();
            own.map(|container| container.id.clone()).collect()
        };
        for container in containers(&side) {
            store
                .dispatch(Action::DeleteContainer {
                    profile: side.clone(),
                    container,
                })
                .unwrap();
        }
        share(&side);
        delete(&side);
        assert!(reloaded(&store).persisted.data_to_delete.is_empty());

        let (of_bank, of_work) = (containers(&bank), containers(&work));
        assert!(!of_bank.is_empty() && !of_work.is_empty());
        share(&bank);
        delete(&bank);
        delete(&work);
        let notes = reloaded(&store).persisted.data_to_delete.clone();
        assert_eq!(notes, store.snapshot().persisted.data_to_delete);
        let noted: Vec<_> = notes
            .iter()
            .map(|left| (&left.profile, left.data.as_str(), left.containers.clone()))
            .collect();
        assert_eq!(noted, [(&bank, "work", of_bank), (&work, "work", of_work)]);

        store.profile_data_deleted(&notes[0]).unwrap();
        store.profile_data_deleted(&notes[0]).unwrap();
        assert_eq!(reloaded(&store).persisted.data_to_delete, notes[1..]);
    }

    #[test]
    fn webkit_data_is_noted_with_the_deletion_and_the_note_outlives_either_part() {
        let ids = ["work", "side", "alias"].map(ProfileId::new);
        for (removes, chromium_first) in [(false, true), (true, true), (true, false)] {
            let store = BrowserStore::in_memory(BrowserState::default(), IdGen::new(1));
            store.set_removes_webkit_data(removes);
            assert_eq!(store.snapshot().removes_webkit_data, removes);
            for id in ids.iter().chain([&ProfileId::default_profile()]) {
                let _ = store.dispatch(Action::CreateProfileAs {
                    id: id.clone(),
                    name: id.to_string(),
                    color: None,
                    icon: None,
                });
            }
            let [work, side, alias] = &ids;
            store
                .dispatch(Action::ShareProfileData {
                    profile: alias.clone(),
                    with: side.clone(),
                })
                .unwrap();
            for profile in [work, alias, &ProfileId::default_profile()] {
                let profile = profile.clone();
                store.dispatch(Action::DeleteProfile { profile }).unwrap();
            }
            let note_of = |id: &ProfileId| {
                let state = reloaded(&store);
                let mut notes = state.persisted.data_to_delete.iter();
                notes.find(|left| left.profile == *id).cloned()
            };
            let webkit = |id: &ProfileId| note_of(id)?.webkit;
            assert_eq!(webkit(work), removes.then_some(WebkitData::Waiting));
            assert_eq!(webkit(alias), None);
            assert_eq!(webkit(&ProfileId::default_profile()), None);
            if !removes {
                continue;
            }
            let note = note_of(work).unwrap();
            let trying = WebkitData::Trying("1.0 on 26.7".into());
            store.note_webkit_data(&note, Some(trying.clone())).unwrap();
            assert_eq!(webkit(work), Some(trying));
            for chromium in [chromium_first, !chromium_first] {
                assert!(note_of(work).is_some());
                if chromium {
                    store.profile_data_deleted(&note).unwrap();
                } else {
                    store.note_webkit_data(&note, None).unwrap();
                }
            }
            assert!(note_of(work).is_none());
            assert!(store.note_webkit_data(&note, None).is_err());
        }
    }

    #[test]
    fn deleting_a_profile_again_keeps_the_webkit_part_its_first_note_still_owes() {
        let trying = WebkitData::Trying("1.0 on 26.7".into());
        let owed = [WebkitData::Waiting, trying, WebkitData::Newer(json!(3))];
        for (owed, removes) in owed.iter().flat_map(|owed| [(owed, false), (owed, true)]) {
            for data in ["work", "other"] {
                let store = BrowserStore::in_memory(BrowserState::default(), IdGen::new(1));
                store.set_removes_webkit_data(true);
                let work = ProfileId::new("work");
                for id in [&ProfileId::default_profile(), &work] {
                    let _ = store.dispatch(Action::CreateProfileAs {
                        id: id.clone(),
                        name: id.to_string(),
                        color: None,
                        icon: None,
                    });
                }
                let mut again = (*store.snapshot().profiles[&work]).clone();
                let delete = || {
                    let profile = work.clone();
                    store.dispatch(Action::DeleteProfile { profile }).unwrap();
                };
                delete();
                let first = store.snapshot().persisted.data_to_delete[0].clone();
                store.profile_data_deleted(&first).unwrap();
                store.note_webkit_data(&first, Some(owed.clone())).unwrap();

                again.data_id = (data != "work").then(|| data.to_owned());
                let mut state = reloaded(&store);
                state.removes_webkit_data = removes;
                Arc::make_mut(&mut state.profiles).insert(work.clone(), Arc::new(again));
                Arc::make_mut(&mut state.profile_order).push(work.clone());
                store.replace(state);
                delete();
                let state = reloaded(&store);
                let notes = state.persisted.data_to_delete.iter();
                let mut left: Vec<_> = notes
                    .map(|left| (left.data.as_str(), left.webkit.clone()))
                    .collect();
                left.sort_by_key(|(data, _)| *data != "work");
                let mut expected = vec![("work", Some(owed.clone()))];
                if data == "other" {
                    expected.push(("other", removes.then_some(WebkitData::Waiting)));
                }
                assert_eq!(left, expected);
                for note in &state.persisted.data_to_delete {
                    store.note_webkit_data(note, None).unwrap();
                    store.profile_data_deleted(note).unwrap();
                }
                assert!(reloaded(&store).persisted.data_to_delete.is_empty());
            }
        }
    }

    #[test]
    fn a_part_only_a_newer_build_knows_stays_in_the_note_when_this_builds_part_is_done() {
        let store = BrowserStore::in_memory(BrowserState::default(), IdGen::new(1));
        let state = store.snapshot();
        let mut saved = state.to_session_value();
        saved["profileDataToDelete"] = json!([
            { "profile": "known", "data": "known", "name": "Known", "containers": ["known-work"] },
            {
                "profile": "newer", "data": "newer", "name": "Newer", "containers": ["newer-work"],
                "webkit": { "queued": 3 }, "later": true
            }
        ]);
        let Value::Object(doc) = saved.clone() else {
            panic!("a session is an object");
        };
        let (data, dropped) = session_from_doc(doc, LoadOptions::default());
        assert_eq!(dropped, 0);
        let store = BrowserStore::in_memory(BrowserState::from_session(data, 0), IdGen::new(1));
        let notes = || reloaded(&store).to_session_value()["profileDataToDelete"].clone();
        assert_eq!(notes(), saved["profileDataToDelete"]);

        for note in &store.snapshot().persisted.data_to_delete {
            store.profile_data_deleted(note).unwrap();
        }
        let mut left = saved["profileDataToDelete"][1].clone();
        left["containers"] = json!([]);
        left["chromiumDone"] = json!(true);
        assert_eq!(notes(), json!([left]));
    }

    fn with_notes(notes: Value) -> BrowserStore {
        let mut saved = BrowserState::default().to_session_value();
        saved["profileDataToDelete"] = notes;
        let Value::Object(saved) = saved else {
            panic!("a session is an object");
        };
        let (data, _) = session_from_doc(saved, LoadOptions::default());
        let store = BrowserStore::in_memory(BrowserState::from_session(data, 0), IdGen::new(1));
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
        store
    }

    fn noted(store: &BrowserStore) -> Value {
        let saved = reloaded(store).to_session_value();
        saved
            .get("profileDataToDelete")
            .cloned()
            .unwrap_or_default()
    }

    #[test]
    fn deleting_a_profile_again_keeps_what_an_earlier_note_still_has_to_do() {
        let own = [
            "side-personal",
            "side-work",
            "side-banking",
            "side-shopping",
        ];
        for shared in [false, true] {
            for with_containers in [false, true] {
                let data = if shared { "work" } else { "side" };
                let old = |data: &str| {
                    json!({
                        "profile": "side", "data": data, "name": "Old",
                        "containers": ["old-one", "side-work"], "webkit": "waiting", "later": 1
                    })
                };
                for (earlier, same_folder) in [(data, true), ("elsewhere", false)] {
                    let case = format!("{shared} {with_containers} {earlier}");
                    let store = with_notes(json!([old(earlier)]));
                    let side = ProfileId::new("side");
                    if shared {
                        store
                            .dispatch(Action::ShareProfileData {
                                profile: side.clone(),
                                with: ProfileId::new("work"),
                            })
                            .unwrap();
                    }
                    for container in own.iter().filter(|_| !with_containers) {
                        store
                            .dispatch(Action::DeleteContainer {
                                profile: side.clone(),
                                container: ContainerId::new(container),
                            })
                            .unwrap();
                    }
                    store
                        .dispatch(Action::DeleteProfile { profile: side })
                        .unwrap();

                    let containers = if with_containers { &own[..] } else { &[] };
                    let mut new = json!({
                        "profile": "side", "data": data, "name": "side", "containers": containers
                    });
                    if !shared {
                        new["wholeFolder"] = json!(true);
                    }
                    let needed = !shared || with_containers;
                    let expected = if same_folder {
                        let left = new["containers"].as_array_mut().unwrap();
                        left.push(json!("old-one"));
                        if !with_containers {
                            left.push(json!("side-work"));
                        }
                        new["later"] = json!(1);
                        if !shared {
                            new["webkit"] = json!("waiting");
                        }
                        json!([new])
                    } else if !needed {
                        json!([old(earlier)])
                    } else {
                        json!([old(earlier), new])
                    };
                    assert_eq!(noted(&store), expected, "{case}");
                }
            }
        }
    }

    #[test]
    fn a_later_deletion_that_keeps_the_data_takes_back_an_earlier_whole_deletion() {
        let old = |containers: Value, webkit: &Value| {
            json!({
                "profile": "side", "data": "work", "name": "Old",
                "containers": containers, "wholeFolder": true, "webkit": webkit
            })
        };
        let webkit = [
            json!("waiting"),
            json!({ "trying": "1.0" }),
            json!({ "told": "1.0" }),
        ];
        let cases = [
            (
                json!(["old"]),
                json!([{ "profile": "side", "data": "work", "name": "side", "containers": ["old"] }]),
            ),
            (json!([]), Value::Null),
        ];
        for ((left, expected), webkit) in cases
            .iter()
            .flat_map(|case| webkit.iter().map(move |webkit| (case, webkit)))
        {
            let store = with_notes(json!([old(left.clone(), webkit)]));
            store.set_removes_webkit_data(true);
            let first = store.snapshot().persisted.data_to_delete[0].clone();
            let side = ProfileId::new("side");
            for container in store.snapshot().profiles[&side].containers.clone() {
                store
                    .dispatch(Action::DeleteContainer {
                        profile: side.clone(),
                        container: container.id,
                    })
                    .unwrap();
            }
            store
                .dispatch(Action::ShareProfileData {
                    profile: side.clone(),
                    with: ProfileId::new("work"),
                })
                .unwrap();
            store
                .dispatch(Action::DeleteProfile { profile: side })
                .unwrap();
            assert_eq!(noted(&store), *expected);
            let late = store.note_webkit_data(&first, Some(WebkitData::Trying("1.0".into())));
            assert!(
                late.is_err(),
                "a removal under way can't bring its part back"
            );
            assert_eq!(noted(&store), *expected);
        }
    }

    #[test]
    fn a_saved_webkit_store_stays_noted_when_its_key_only_looks_private() {
        let note = |data: &str| json!({ "profile": "mail", "data": data, "name": "Mail", "containers": [], "webkit": "waiting" });
        let kept = note("mail@home");
        let store = with_notes(json!([kept, note("incognito:w-1@work")]));
        assert_eq!(noted(&store), json!([kept]));
    }

    #[test]
    fn a_finished_deletion_leaves_other_folders_and_containers_noted() {
        let note = |data: &str, containers: Value| json!({ "profile": "gone", "data": data, "name": "Gone", "containers": containers });
        let store = with_notes(json!([
            note("one", json!(["a", "b"])),
            note("two", json!(["a"]))
        ]));
        let mut finished = store.snapshot().persisted.data_to_delete[0].clone();
        finished.containers.pop();
        store.profile_data_deleted(&finished).unwrap();
        assert_eq!(
            noted(&store),
            json!([note("one", json!(["b"])), note("two", json!(["a"]))])
        );
    }

    #[test]
    fn a_note_is_loaded_for_every_profile_that_can_be_saved_and_for_no_private_one() {
        let note = |profile: &str, data: &str| json!({ "profile": profile, "data": data, "name": "", "containers": ["bank"] });
        let store = with_notes(json!([
            note("work@example", ""),
            note("mail@home", "mail@home"),
            note("incognito:w-1@work", "work"),
            note("private", "incognito:w-1@work"),
            note("constructor", "work"),
        ]));
        let kept = json!([note("work@example", ""), note("mail@home", "mail@home")]);
        assert_eq!(noted(&store), kept);

        let store = with_notes(json!([]));
        let id = ProfileId::new("work@example");
        store
            .dispatch(Action::CreateProfileAs {
                id: id.clone(),
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .unwrap();
        store
            .dispatch(Action::ShareProfileData {
                profile: id.clone(),
                with: ProfileId::new("work"),
            })
            .unwrap();
        assert!(reloaded(&store).profiles.contains_key(&id));
        store
            .dispatch(Action::DeleteProfile {
                profile: id.clone(),
            })
            .unwrap();
        let notes = reloaded(&store).persisted.data_to_delete.clone();
        assert_eq!((notes.len(), &notes[0].profile), (1, &id));
        assert!(!notes[0].containers.is_empty());
    }
}
