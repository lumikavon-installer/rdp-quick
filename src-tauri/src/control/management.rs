use super::{on_window, request_embedded};
use crate::{
    AppState, Config, CredentialChange, CredentialKind, Group, check_credential_changes,
    commit_config, sync,
};
use rdp_quick_cli::{ConnectionClient, CredentialEdit, Management, ProfilePatch};
use rdp_quick_core::{Advanced, Engine, Profile};
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager, State};
use uuid::Uuid;

const SETTINGS_UNAVAILABLE: &str = "Connection settings are unavailable.";

#[derive(Debug, PartialEq, Eq)]
pub(super) enum LookupError {
    Missing,
    Ambiguous,
}

fn lookup<'a>(
    records: impl Iterator<Item = (&'a str, &'a str)> + Clone,
    selector: &str,
) -> Result<usize, LookupError> {
    let selector = selector.trim();
    if let Some(index) = records.clone().position(|(id, _)| id == selector) {
        return Ok(index);
    }
    let selector = selector.to_lowercase();
    let mut matches = records
        .enumerate()
        .filter(|(_, (_, name))| name.to_lowercase() == selector);
    let (index, _) = matches.next().ok_or(LookupError::Missing)?;
    if matches.next().is_some() {
        return Err(LookupError::Ambiguous);
    }
    Ok(index)
}

fn connection_lookup_message(error: LookupError) -> &'static str {
    match error {
        LookupError::Missing => "Connection not found.",
        LookupError::Ambiguous => "Multiple connections have that name. Use a connection ID.",
    }
}

fn profile_index(config: &Config, selector: &str) -> Result<usize, LookupError> {
    lookup(
        config
            .profiles
            .iter()
            .map(|profile| (profile.id.as_str(), profile.name.as_str())),
        selector,
    )
}

pub(super) fn select_profile<'a>(
    config: &'a Config,
    selector: Option<&str>,
) -> Result<&'a Profile, LookupError> {
    if let Some(selector) = selector {
        return profile_index(config, selector).map(|index| &config.profiles[index]);
    }
    config
        .default_id
        .as_ref()
        .and_then(|id| config.profiles.iter().find(|profile| profile.id == *id))
        .ok_or(LookupError::Missing)
}

fn group_index(config: &Config, selector: &str) -> Result<usize, &'static str> {
    lookup(
        config
            .groups
            .iter()
            .map(|group| (group.id.as_str(), group.name.as_str())),
        selector,
    )
    .map_err(|error| match error {
        LookupError::Missing => "Group not found.",
        LookupError::Ambiguous => "Multiple groups have that name. Use a group ID.",
    })
}

fn group_assignment(config: &Config, selector: &str) -> Result<Option<String>, &'static str> {
    let selector = selector.trim();
    if selector.is_empty() {
        return Ok(None);
    }
    if selector.eq_ignore_ascii_case("ungrouped") {
        return Ok(config
            .groups
            .iter()
            .find(|group| group.id == selector)
            .map(|group| group.id.clone()));
    }
    group_index(config, selector).map(|index| Some(config.groups[index].id.clone()))
}

fn profile_group<'a>(config: &'a Config, profile: &Profile) -> Option<&'a Group> {
    let id = profile.group_id.as_deref()?;
    config.groups.iter().find(|group| group.id == id)
}

fn groups(config: &Config) -> Value {
    let mut groups: Vec<_> = config.groups.iter().collect();
    groups.sort_by_cached_key(|&group| (group.name.to_lowercase(), group.id.as_str()));
    let groups: Vec<_> = groups
        .into_iter()
        .map(|group| {
            let count = config
                .profiles
                .iter()
                .filter(|profile| profile.group_id.as_ref() == Some(&group.id))
                .count();
            json!({"id": group.id, "name": group.name, "connection_count": count})
        })
        .collect();
    let ungrouped_count = config
        .profiles
        .iter()
        .filter(|profile| profile.group_id.is_none())
        .count();
    json!({"groups": groups, "ungrouped_count": ungrouped_count})
}

fn connections(config: &Config, selector: Option<&str>) -> Result<Value, String> {
    let group_filter = selector
        .map(|selector| group_assignment(config, selector))
        .transpose()?;
    let mut profiles: Vec<_> = config
        .profiles
        .iter()
        .filter(|profile| {
            group_filter
                .as_ref()
                .is_none_or(|group| profile.group_id == *group)
        })
        .collect();
    profiles.sort_by_cached_key(|&profile| (profile.name.to_lowercase(), profile.id.as_str()));
    let connections: Vec<_> = profiles
        .into_iter()
        .map(|profile| {
            json!({
                "id": profile.id, "name": profile.name, "host": profile.host, "port": profile.port,
                "group_id": profile.group_id,
                "group_name": profile_group(config, profile).map(|group| &group.name),
                "is_default": config.default_id.as_ref() == Some(&profile.id),
            })
        })
        .collect();
    Ok(json!({"connections": connections, "default_id": config.default_id}))
}

fn connection(config: &Config, profile: &Profile) -> Value {
    json!({
        "connection": profile,
        "group": profile_group(config, profile),
        "is_default": config.default_id.as_ref() == Some(&profile.id),
        "ssh": config.ssh_settings(&profile.id),
    })
}

enum MutationResult {
    Group(usize),
    GroupDeleted { group: Group, moved: usize },
    Connection(usize),
    ConnectionDeleted(String),
    Default,
}

impl MutationResult {
    fn response(self, config: &Config) -> Value {
        match self {
            Self::Group(index) => json!({"group": config.groups[index]}),
            Self::GroupDeleted { group, moved } => {
                json!({"group": group, "moved_to_ungrouped": moved})
            }
            Self::Connection(index) => connection(config, &config.profiles[index]),
            Self::ConnectionDeleted(id) => json!({"deleted": id, "default_id": config.default_id}),
            Self::Default => json!({"default_id": config.default_id}),
        }
    }
}

fn patch_profile(config: &mut Config, index: usize, patch: ProfilePatch) -> Result<(), String> {
    let group = patch
        .group
        .as_deref()
        .map(|group| group_assignment(config, group))
        .transpose()?;
    let profile = &mut config.profiles[index];
    match (patch.inherit_resolution, patch.width, patch.height) {
        (false, None, None) => {}
        (false, Some(width), Some(height)) => {
            profile.width = Some(width);
            profile.height = Some(height);
        }
        (true, None, None) => {
            profile.width = None;
            profile.height = None;
        }
        (true, _, _) => return Err("Inherited resolution cannot include a width or height.".into()),
        _ => return Err("Specify both width and height.".into()),
    }
    if let Some(group) = group {
        profile.group_id = group;
    }
    if let Some(name) = patch.name {
        profile.name = name;
    }
    if let Some(host) = patch.host {
        profile.host = host;
    }
    if let Some(user) = patch.user {
        profile.user = user;
    }
    if let Some(domain) = patch.domain {
        profile.domain = domain;
    }
    profile.port = patch.port.unwrap_or(profile.port);
    let advanced = &mut profile.advanced;
    advanced.color_depth = patch.color_depth.unwrap_or(advanced.color_depth);
    advanced.scale_percent = patch.scale_percent.unwrap_or(advanced.scale_percent);
    advanced.redirect_clipboard = patch.clipboard.unwrap_or(advanced.redirect_clipboard);
    advanced.redirect_drives = patch.drives.unwrap_or(advanced.redirect_drives);
    advanced.redirect_printers = patch.printers.unwrap_or(advanced.redirect_printers);
    advanced.redirect_smart_cards = patch.smart_cards.unwrap_or(advanced.redirect_smart_cards);

    if patch.ssh_port.is_some()
        || patch.ssh_user.is_some()
        || patch.ssh_key.is_some()
        || patch.ssh_certificate.is_some()
    {
        let ssh = config.ssh_profiles.entry(profile.id.clone()).or_default();
        ssh.port = patch.ssh_port.unwrap_or(ssh.port);
        if let Some(user) = patch.ssh_user {
            ssh.username = user;
        }
        if let Some(key) = patch.ssh_key {
            ssh.identity_file = key;
        }
        if let Some(certificate) = patch.ssh_certificate {
            ssh.certificate_file = certificate;
        }
    }
    Ok(())
}

fn credential_changes(
    id: &str,
    rdp: Option<CredentialEdit>,
    ssh: Option<CredentialEdit>,
) -> Vec<CredentialChange> {
    [(CredentialKind::Rdp, rdp), (CredentialKind::Ssh, ssh)]
        .into_iter()
        .filter_map(|(kind, edit)| {
            let edit = edit?;
            let id = id.to_owned();
            Some(match edit {
                CredentialEdit::Set { secret } => CredentialChange::Set {
                    id,
                    kind,
                    password: secret.into_zeroizing(),
                },
                CredentialEdit::Clear => CredentialChange::Remove { id, kind },
            })
        })
        .collect()
}

fn mutate(
    config: &mut Config,
    operation: Management,
) -> Result<(MutationResult, Vec<CredentialChange>), String> {
    let result = match operation {
        Management::GroupAdd { name } => {
            config.groups.push(Group {
                id: Uuid::new_v4().to_string(),
                name,
            });
            MutationResult::Group(config.groups.len() - 1)
        }
        Management::GroupRename { group, name } => {
            let index = group_index(config, &group)?;
            config.groups[index].name = name;
            MutationResult::Group(index)
        }
        Management::GroupDelete { group } => {
            let index = group_index(config, &group)?;
            let group = config.groups.remove(index);
            let mut moved = 0;
            for profile in &mut config.profiles {
                if profile.group_id.as_ref() == Some(&group.id) {
                    profile.group_id = None;
                    moved += 1;
                }
            }
            MutationResult::GroupDeleted { group, moved }
        }
        Management::ConnectionAdd {
            settings,
            rdp_credential,
            ssh_credential,
        } => {
            let index = config.profiles.len();
            let id = Uuid::new_v4().to_string();
            config.profiles.push(Profile {
                id: id.clone(),
                group_id: None,
                name: String::new(),
                host: String::new(),
                port: 3389,
                user: String::new(),
                domain: String::new(),
                width: None,
                height: None,
                fullscreen: false,
                multimon: false,
                engine: Engine::Activex,
                advanced: Advanced {
                    color_depth: 16,
                    ..Advanced::default()
                },
            });
            patch_profile(config, index, settings)?;
            let credentials = credential_changes(&id, rdp_credential, ssh_credential);
            config.default_id.get_or_insert(id);
            return Ok((MutationResult::Connection(index), credentials));
        }
        Management::ConnectionEdit {
            selector,
            settings,
            rdp_credential,
            ssh_credential,
        } => {
            let index = profile_index(config, &selector).map_err(connection_lookup_message)?;
            patch_profile(config, index, settings)?;
            let credentials =
                credential_changes(&config.profiles[index].id, rdp_credential, ssh_credential);
            return Ok((MutationResult::Connection(index), credentials));
        }
        Management::ConnectionDelete { selector } => {
            let index = profile_index(config, &selector).map_err(connection_lookup_message)?;
            let profile = config.profiles.remove(index);
            config.ssh_profiles.remove(&profile.id);
            if config.default_id.as_ref() == Some(&profile.id) {
                config.default_id = config.profiles.first().map(|profile| profile.id.clone());
            }
            MutationResult::ConnectionDeleted(profile.id)
        }
        Management::ConnectionMove { selector, group } => {
            let index = profile_index(config, &selector).map_err(connection_lookup_message)?;
            config.profiles[index].group_id =
                group_assignment(config, group.as_deref().unwrap_or_default())?;
            MutationResult::Connection(index)
        }
        Management::SetDefault { selector } => {
            config.default_id = selector
                .as_deref()
                .map(|selector| {
                    select_profile(config, Some(selector)).map(|profile| profile.id.clone())
                })
                .transpose()
                .map_err(connection_lookup_message)?;
            MutationResult::Default
        }
        _ => return Err("Invalid settings operation.".into()),
    };
    Ok((result, Vec::new()))
}

fn open(
    app: &AppHandle,
    state: State<'_, AppState>,
    selector: Option<&str>,
    via: ConnectionClient,
) -> Result<Value, String> {
    let profile = {
        let config = state.config.lock().map_err(|_| SETTINGS_UNAVAILABLE)?;
        select_profile(&config, selector)
            .map_err(connection_lookup_message)?
            .clone()
    };
    let id = profile.id.clone();
    match via {
        ConnectionClient::Rdp => {
            return on_window(app, move |app| {
                request_embedded(app, &id)?;
                Ok(json!({"requested": id, "via": via}))
            });
        }
        ConnectionClient::Mstsc => crate::open_mstsc(app.clone(), profile, state)?,
        ConnectionClient::Ssh => {
            tauri::async_runtime::block_on(crate::open_ssh(profile.id, state))?;
        }
    }
    Ok(json!({"requested": id, "via": via}))
}

pub(super) fn execute(app: &AppHandle, operation: Management) -> Result<Value, String> {
    let state = app.state::<AppState>();
    if state.config_error.is_some() {
        return Err(SETTINGS_UNAVAILABLE.into());
    }
    if let Management::Open { selector, via } = operation {
        return open(app, state, selector.as_deref(), via);
    }

    let mut current = state.config.lock().map_err(|_| SETTINGS_UNAVAILABLE)?;
    match operation {
        Management::Groups => Ok(groups(&current)),
        Management::Connections { group } => connections(&current, group.as_deref()),
        Management::ConnectionShow { selector } => {
            let profile =
                select_profile(&current, Some(&selector)).map_err(connection_lookup_message)?;
            Ok(connection(&current, profile))
        }
        operation => {
            let mut candidate = current.clone();
            let (result, credentials) = mutate(&mut candidate, operation)?;
            let candidate = candidate.checked()?;
            check_credential_changes(&credentials, &candidate)?;
            let saved = commit_config(app, &state, &mut current, candidate, credentials)
                .map_err(|_| "Could not save connection settings or credentials.")?;
            drop(current);
            sync::local_changed(app);
            let _ = app.emit("rdp-config-updated", ());
            Ok(result.response(&saved))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(config: &mut Config, operation: Management) -> Result<Value, String> {
        let mut candidate = config.clone();
        let (result, changes) = mutate(&mut candidate, operation)?;
        assert!(changes.is_empty());
        *config = candidate.checked()?;
        Ok(result.response(config))
    }

    fn add_profile(config: &mut Config, name: &str, group: Option<&str>) -> Value {
        apply(
            config,
            Management::ConnectionAdd {
                settings: ProfilePatch {
                    name: Some(name.into()),
                    host: Some("OFFICE.example".into()),
                    group: group.map(str::to_owned),
                    ..Default::default()
                },
                rdp_credential: None,
                ssh_credential: None,
            },
        )
        .unwrap()
    }

    #[test]
    fn group_rename_preserves_membership_and_delete_ungroups() {
        let mut config = Config::default();
        for name in [" Zebra ", "alpha"] {
            apply(&mut config, Management::GroupAdd { name: name.into() }).unwrap();
        }
        let group_id = config.groups[0].id.clone();
        assert_eq!(Uuid::parse_str(&group_id).unwrap().get_version_num(), 4);
        assert_eq!(groups(&config)["groups"][0]["name"], "alpha");
        assert!(
            apply(
                &mut config,
                Management::GroupAdd {
                    name: "Alpha".into()
                }
            )
            .is_err()
        );
        let first = add_profile(&mut config, "First", Some("zebra"));
        add_profile(&mut config, "Second", None);
        assert_eq!(
            connections(&config, Some("ZEBRA")).unwrap()["connections"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(groups(&config)["groups"][1]["connection_count"], 1);
        assert_eq!(groups(&config)["ungrouped_count"], 1);

        let renamed = apply(
            &mut config,
            Management::GroupRename {
                group: group_id.clone(),
                name: "Team".into(),
            },
        )
        .unwrap();
        assert_eq!(renamed["group"]["id"], group_id);
        assert_eq!(
            connection(&config, &config.profiles[0])["group"]["name"],
            "Team"
        );
        let deleted = apply(
            &mut config,
            Management::GroupDelete {
                group: "team".into(),
            },
        )
        .unwrap();
        assert_eq!(deleted["moved_to_ungrouped"], 1);
        assert_eq!(config.profiles.len(), 2);
        assert_eq!(
            config.profiles[0].id,
            first["connection"]["id"].as_str().unwrap()
        );
        assert!(config.profiles[0].group_id.is_none());
        assert_eq!(groups(&config)["ungrouped_count"], 2);
    }

    #[test]
    fn connection_selection_prefers_ids_and_handles_ambiguity_and_defaults() {
        let mut config = Config::default();
        let first = add_profile(&mut config, "Zebra", None);
        let first_id = first["connection"]["id"].as_str().unwrap();
        let second = add_profile(&mut config, "Alpha", None);
        let second_id = second["connection"]["id"].as_str().unwrap();
        assert_eq!(Uuid::parse_str(first_id).unwrap().get_version_num(), 4);
        assert_eq!(first["connection"]["port"], 3389);
        assert_eq!(first["connection"]["host"], "office.example");
        assert_eq!(first["connection"]["engine"], "activex");
        assert_eq!(first["connection"]["advanced"]["color_depth"], 16);
        assert_eq!(first["is_default"], true);
        assert_eq!(first["ssh"]["port"], 22);
        assert_eq!(
            connections(&config, None).unwrap()["connections"][0]["id"],
            second_id
        );
        assert_eq!(
            select_profile(&config, Some("ALPHA")).unwrap().id,
            second_id
        );

        let colliding_name = first_id.to_owned();
        add_profile(&mut config, &colliding_name, None);
        add_profile(&mut config, "aLPHa", None);
        assert_eq!(
            select_profile(&config, Some(first_id)).unwrap().name,
            "Zebra"
        );
        assert_eq!(
            select_profile(&config, Some("Alpha")).unwrap_err(),
            LookupError::Ambiguous
        );

        let deleted = apply(
            &mut config,
            Management::ConnectionDelete {
                selector: first_id.into(),
            },
        )
        .unwrap();
        assert_eq!(deleted["default_id"], second_id);
        apply(&mut config, Management::SetDefault { selector: None }).unwrap();
        assert!(select_profile(&config, None).is_err());
        apply(
            &mut config,
            Management::SetDefault {
                selector: Some(second_id.into()),
            },
        )
        .unwrap();
        assert_eq!(select_profile(&config, None).unwrap().id, second_id);
    }

    #[test]
    fn patches_validate_resolution_and_keep_ssh_metadata_local() {
        let mut config = Config::default();
        apply(
            &mut config,
            Management::GroupAdd {
                name: "Work".into(),
            },
        )
        .unwrap();
        add_profile(&mut config, "Office", Some("work"));
        let edit = |settings| Management::ConnectionEdit {
            selector: "office".into(),
            settings,
            rdp_credential: None,
            ssh_credential: None,
        };
        assert!(
            apply(
                &mut config,
                edit(ProfilePatch {
                    width: Some(1600),
                    ..Default::default()
                })
            )
            .is_err()
        );
        assert!(
            apply(
                &mut config,
                edit(ProfilePatch {
                    ssh_port: Some(0),
                    ..Default::default()
                })
            )
            .is_err()
        );
        assert!(config.profiles[0].width.is_none());
        assert!(config.ssh_profiles.is_empty());

        let edited = apply(
            &mut config,
            edit(ProfilePatch {
                width: Some(1600),
                height: Some(900),
                color_depth: Some(24),
                scale_percent: Some(150),
                clipboard: Some(false),
                drives: Some(false),
                printers: Some(true),
                smart_cards: Some(true),
                ssh_port: Some(2222),
                ssh_user: Some(" admin ".into()),
                ssh_key: Some("local-key".into()),
                ssh_certificate: Some("local-certificate".into()),
                ..Default::default()
            }),
        )
        .unwrap();
        assert_eq!(edited["group"]["name"], "Work");
        assert_eq!(edited["connection"]["width"], 1600);
        assert_eq!(edited["connection"]["height"], 900);
        let advanced = &edited["connection"]["advanced"];
        assert_eq!(advanced["color_depth"], 24);
        assert_eq!(advanced["scale_percent"], 150);
        assert_eq!(advanced["redirect_clipboard"], false);
        assert_eq!(advanced["redirect_drives"], false);
        assert_eq!(advanced["redirect_printers"], true);
        assert_eq!(advanced["redirect_smart_cards"], true);
        assert_eq!(
            edited["ssh"],
            json!({
                "port": 2222, "username": "admin", "identity_file": "local-key",
                "certificate_file": "local-certificate",
            })
        );
        assert!(edited["connection"].get("ssh").is_none());

        let inherited = apply(
            &mut config,
            edit(ProfilePatch {
                inherit_resolution: true,
                group: Some("ungrouped".into()),
                ssh_key: Some(String::new()),
                ..Default::default()
            }),
        )
        .unwrap();
        assert!(inherited["connection"]["width"].is_null());
        assert!(inherited["connection"]["height"].is_null());
        assert!(inherited["group"].is_null());
        assert_eq!(inherited["ssh"]["identity_file"], "");

        let moved = apply(
            &mut config,
            Management::ConnectionMove {
                selector: "Office".into(),
                group: Some("Work".into()),
            },
        )
        .unwrap();
        assert_eq!(moved["group"]["name"], "Work");
        let ungrouped = apply(
            &mut config,
            Management::ConnectionMove {
                selector: "Office".into(),
                group: None,
            },
        )
        .unwrap();
        assert!(ungrouped["group"].is_null());
        apply(
            &mut config,
            Management::ConnectionDelete {
                selector: "Office".into(),
            },
        )
        .unwrap();
        assert!(config.ssh_profiles.is_empty());
    }
}
