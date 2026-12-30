use super::*;

#[derive(Clone, Debug, Default)]
pub struct ProfileEntry {
    pub id: String,
    pub name: String,
    pub avatar_url: Option<String>,
    pub locked: bool,
    pub uses_primary_addons: bool,
    pub uses_primary_plugins: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct ProfileAvatar {
    pub name: String,
    pub url: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ProfileAvatarPack {
    pub id: String,
    pub repository_url: String,
    pub title: String,
    pub manifest_url: String,
    pub avatars: Vec<ProfileAvatar>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProfilePickerSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background_url: Option<String>,
    pub avatar_packs: Vec<ProfileAvatarPack>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProfilesMode {
    #[default]
    Select,
    Form,
    Avatars,
    Settings,
}

#[derive(Clone, Debug, Default)]
pub struct ProfileDraft {
    pub editing: Option<String>,
    pub name: String,
    pub avatar_url: Option<String>,
    pub pin: String,
    pub has_pin: bool,
    pub remove_pin: bool,
    pub uses_primary_addons: bool,
    pub uses_primary_plugins: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinPurpose {
    Enter,
    Edit,
    Delete,
}

#[derive(Clone, Debug)]
pub struct PinPrompt {
    pub profile_id: String,
    pub purpose: PinPurpose,
    pub pin: String,
    pub error: Option<PinFailure>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PinFailure {
    Incorrect,
    Locked(u64),
    Unavailable,
}

#[derive(Clone, Debug, Default)]
pub struct ProfilesModel {
    pub dismissable: bool,
    pub can_sign_in: bool,
    pub profiles: Vec<ProfileEntry>,
    pub primary_id: Option<String>,
    pub mode: ProfilesMode,
    pub draft: ProfileDraft,
    pub pin_prompt: Option<PinPrompt>,
    pub confirm_delete: Option<String>,
    pub picker: ProfilePickerSettings,
    pub catalog: Vec<ProfileAvatarPack>,
    pub manage: bool,
    pub background_input: String,
    pub repository_input: String,
    pub avatar_input: String,
    pub busy: bool,
    pub notice: Option<String>,
    pub language: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ProfilesRequest {
    Select(String),
    SubmitPin,
    Save,
    Delete(String),
    AddRepository,
    RefreshRepository(String),
    RefreshAllPacks,
    RemovePack(String),
    SaveBackground,
    PickAvatarImage,
    PickBackgroundImage,
}

impl ProfilesModel {
    pub fn profile(&self, id: &str) -> Option<&ProfileEntry> {
        self.profiles.iter().find(|profile| profile.id == id)
    }

    pub fn activate(&mut self, node: u64) -> Option<ProfilesRequest> {
        if self.pin_prompt.is_some() {
            match node {
                NODE_PROFILES_PIN_CANCEL => self.pin_prompt = None,
                NODE_PROFILES_PIN_UNLOCK
                    if self
                        .pin_prompt
                        .as_ref()
                        .is_some_and(|prompt| prompt.pin.len() == 4) =>
                {
                    return Some(ProfilesRequest::SubmitPin);
                }
                _ => {}
            }
            return None;
        }
        if self.mode != ProfilesMode::Select || self.confirm_delete.is_some() {
            return None;
        }
        if node == NODE_PROFILES_GEAR {
            self.background_input = self.picker.background_url.clone().unwrap_or_default();
            self.mode = ProfilesMode::Settings;
            return None;
        }
        if node == NODE_PROFILES_MANAGE {
            self.manage = !self.manage;
            return None;
        }
        let index = node.checked_sub(NODE_PROFILES_CELL_BASE)? as usize;
        match self.profiles.get(index) {
            Some(profile) if self.manage => {
                let profile = profile.clone();
                self.begin(&profile, PinPurpose::Edit);
                None
            }
            Some(profile) => Some(ProfilesRequest::Select(profile.id.clone())),
            None if index == self.profiles.len() => {
                self.open_form(None);
                None
            }
            None => None,
        }
    }

    pub fn request_delete(&mut self, index: usize) {
        if let Some(profile) = self.profiles.get(index).cloned() {
            self.begin(&profile, PinPurpose::Delete);
        }
    }

    pub fn back(&mut self) -> bool {
        if self.pin_prompt.take().is_some() || self.confirm_delete.take().is_some() {
            return true;
        }
        match self.mode {
            ProfilesMode::Select => std::mem::take(&mut self.manage),
            ProfilesMode::Avatars => {
                self.mode = ProfilesMode::Form;
                true
            }
            _ => {
                self.mode = ProfilesMode::Select;
                true
            }
        }
    }

    pub(super) fn begin(&mut self, profile: &ProfileEntry, purpose: PinPurpose) {
        if profile.locked {
            self.pin_prompt = Some(PinPrompt {
                profile_id: profile.id.clone(),
                purpose,
                pin: String::new(),
                error: None,
            });
        } else if purpose == PinPurpose::Delete {
            self.confirm_delete = Some(profile.id.clone());
        } else {
            self.open_form(Some(profile));
        }
    }

    pub fn open_form(&mut self, profile: Option<&ProfileEntry>) {
        self.draft = match profile {
            Some(profile) => ProfileDraft {
                editing: Some(profile.id.clone()),
                name: profile.name.clone(),
                avatar_url: profile.avatar_url.clone(),
                has_pin: profile.locked,
                uses_primary_addons: profile.uses_primary_addons,
                uses_primary_plugins: profile.uses_primary_plugins,
                ..ProfileDraft::default()
            },
            None => ProfileDraft {
                avatar_url: self.default_avatar(),
                ..ProfileDraft::default()
            },
        };
        self.mode = ProfilesMode::Form;
    }

    pub(super) fn all_packs(&self) -> Vec<ProfileAvatarPack> {
        self.catalog
            .iter()
            .chain(self.picker.avatar_packs.iter())
            .cloned()
            .collect()
    }

    pub fn avatar_url_at(&self, index: usize) -> Option<String> {
        self.all_packs()
            .into_iter()
            .flat_map(|pack| pack.avatars)
            .nth(index)
            .map(|avatar| avatar.url)
    }

    pub fn fill_default_avatar(&mut self) {
        if self.mode == ProfilesMode::Form && self.draft.avatar_url.is_none() {
            self.draft.avatar_url = self.default_avatar();
        }
    }

    fn default_avatar(&self) -> Option<String> {
        let avatars: Vec<String> = self
            .all_packs()
            .into_iter()
            .flat_map(|pack| pack.avatars)
            .map(|avatar| avatar.url)
            .collect();
        let taken: Vec<&str> = self
            .profiles
            .iter()
            .filter_map(|profile| profile.avatar_url.as_deref())
            .collect();
        avatars
            .iter()
            .find(|url| !taken.contains(&url.as_str()))
            .or_else(|| avatars.get(self.profiles.len() % avatars.len().max(1)))
            .cloned()
    }

    pub(super) fn duplicate_name(&self) -> bool {
        let name = self.draft.name.trim().to_lowercase();
        !name.is_empty()
            && self.profiles.iter().any(|profile| {
                Some(&profile.id) != self.draft.editing.as_ref()
                    && profile.name.trim().to_lowercase() == name
            })
    }

    pub(super) fn draft_is_primary(&self) -> bool {
        match &self.draft.editing {
            Some(id) => self.primary_id.as_ref() == Some(id),
            None => self.profiles.is_empty(),
        }
    }

    pub fn can_save(&self) -> bool {
        !self.draft.name.trim().is_empty()
            && !self.duplicate_name()
            && !self.busy
            && (self.draft.pin.is_empty() || self.draft.pin.len() == 4)
    }
}
