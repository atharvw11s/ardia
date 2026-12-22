use ardia_state::platform::{Platform, PlatformProfile};

const DELETE_PROFILE_WARNING: &str =
    "All data associated with this Profile will be removed. This action cannot be undone.";
const DATA_STAYS_WARNING: &str = "This Profile will be removed from Ardia, but its browsing data stays on this computer. This action cannot be undone.";
const ONLY_CONTAINERS_WARNING: &str = "This Profile will be removed from Ardia, and the data of its containers will be deleted. The rest of its browsing data stays on this computer. This action cannot be undone.";
const WEBKIT_STAYS_WARNING: &str = "This Profile and its browsing data will be removed, except the data of pages opened with WebKit, which stays on this computer. This action cannot be undone.";
const DATA_WAITS_FOR_UPDATE: &str = "Some data of “{name}” is still on this computer. Ardia will try to delete it again after an update";
const DELETE_PROFILE: &str = "Delete Profile";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeletedData {
    Everything,
    AllButWebkit,
    OnlyContainers,
    Nothing,
}

pub type DeletedReply = futures::channel::oneshot::Receiver<DeletedData>;

impl DeletedData {
    pub fn decide(
        platform: Platform,
        default_folder: bool,
        shared: bool,
        has_containers: bool,
        webkit_stays: bool,
    ) -> Self {
        let capabilities = PlatformProfile::for_os(platform).capabilities;
        let has_containers = has_containers && capabilities.tab_containers();
        match (shared, has_containers) {
            (true, true) => Self::OnlyContainers,
            (true, false) => Self::Nothing,
            (false, _) if default_folder => Self::Nothing,
            (false, _) if webkit_stays => Self::AllButWebkit,
            (false, _) => Self::Everything,
        }
    }

    pub fn removes_folder(self) -> bool {
        matches!(self, Self::Everything | Self::AllButWebkit)
    }

    fn warning(self) -> &'static str {
        match self {
            Self::Everything => DELETE_PROFILE_WARNING,
            Self::AllButWebkit => WEBKIT_STAYS_WARNING,
            Self::OnlyContainers => ONLY_CONTAINERS_WARNING,
            Self::Nothing => DATA_STAYS_WARNING,
        }
    }
}

pub fn data_waits_for_update(name: &str) -> String {
    crate::i18n::tf(DATA_WAITS_FOR_UPDATE, &[("name", name)])
}

pub fn delete_profile_question(name: &str, deleted: DeletedData) -> crate::host::Confirmation {
    delete_profile_question_on(Platform::current(), name, deleted)
}

pub fn delete_profile_question_on(
    platform: Platform,
    name: &str,
    deleted: DeletedData,
) -> crate::host::Confirmation {
    crate::host::Confirmation {
        title: if PlatformProfile::for_os(platform)
            .chrome
            .inline_delete_profile_dialog
        {
            crate::i18n::tf("Delete “{name}”?", &[("name", name)])
        } else {
            format!("Delete “{name}”?")
        },
        message: deleted.warning().to_owned(),
        confirm: DELETE_PROFILE.to_owned(),
        destructive: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_profile_loses_only_containers_and_only_where_there_are_any() {
        for (platform, containers) in [
            (Platform::Mac, DeletedData::OnlyContainers),
            (Platform::Linux, DeletedData::OnlyContainers),
            (Platform::Windows, DeletedData::Nothing),
        ] {
            for default_folder in [false, true] {
                for webkit_stays in [false, true] {
                    let decide = |shared, own| {
                        DeletedData::decide(platform, default_folder, shared, own, webkit_stays)
                    };
                    assert_eq!(decide(true, true), containers);
                    assert_eq!(decide(true, false), DeletedData::Nothing);
                    let unshared = match (default_folder, webkit_stays) {
                        (true, _) => DeletedData::Nothing,
                        (false, true) => DeletedData::AllButWebkit,
                        (false, false) => DeletedData::Everything,
                    };
                    assert_eq!([decide(false, true), decide(false, false)], [unshared; 2]);
                }
            }
        }
    }
}
