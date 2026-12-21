//! The room's settings, as events on the room stream.

use super::{append, now};
use crate::contract::{SpaceSetting, WebSearchProvider};
use crate::log::Log;
use crate::room;
use crate::wire::RoomHandle;
use serde_json::{Map, Value, json};
use std::sync::Arc;

/// Turns one web search provider on or off at the desk, under the policy gate.
pub(super) async fn set_web_search_enabled(
    log: &Log,
    room: &Arc<dyn RoomHandle>,
    provider: WebSearchProvider,
    enabled: bool,
) -> Result<Value, String> {
    let gate = room.policy_update_lock();
    let _held = gate.lock().await;
    let mut switches = crate::websearch::Switches::read(&room::try_settings(log)?);
    switches.set_enabled(provider, enabled)?;
    write_web_search(log, &switches)?;
    web_search_status(log, room)
}

/// Sets or clears the instance URL of a provider the person runs themselves
/// (SearXNG), under the policy gate. Clearing it switches the provider off.
pub(super) async fn set_web_search_url(
    log: &Log,
    room: &Arc<dyn RoomHandle>,
    provider: WebSearchProvider,
    url: Option<&str>,
) -> Result<Value, String> {
    let gate = room.policy_update_lock();
    let _held = gate.lock().await;
    let mut switches = crate::websearch::Switches::read(&room::try_settings(log)?);
    switches.set_url(provider, url)?;
    write_web_search(log, &switches)?;
    web_search_status(log, room)
}

fn write_web_search(log: &Log, switches: &crate::websearch::Switches) -> Result<(), String> {
    let mut patch = Map::new();
    patch.insert("webSearch".into(), switches.to_setting());
    update_settings(log, patch).map(drop)
}

/// `settings.update`: each value normalised, tool sources sealed before they
/// are written, and every session restarted when the tool sources change.
/// A setting the Space keeps, on a desk in a Space, is changed for the
/// whole Space ([`crate::remote::Remote::set_space_settings`]), which
/// writes this desk's room copy; every other key, and every key on a desk
/// in no Space, is this room's alone.
pub(super) async fn apply_update(
    log: &Log,
    room: &Arc<dyn RoomHandle>,
    remote: Option<Arc<crate::remote::Remote>>,
    mut patch: Map<String, Value>,
) -> Result<Value, String> {
    // The lead has rules a setting cannot check: it names a teammate on the
    // team, and a desk of one has that one.
    if patch.contains_key(room::TEAM_LEAD) {
        return Err("The lead is set with persona.lead.".to_string());
    }
    for (key, value) in &mut patch {
        if !value.is_null() {
            *value = room::normalize_setting(key, value)?;
        }
    }
    let held = room.policy_update_lock().lock_owned().await;
    let for_the_space: Vec<(SpaceSetting, Option<Value>)> = patch
        .iter()
        .filter_map(|(key, value)| {
            // The Space's name is a Space's, never a room setting: it is
            // changed with spaces.rename.
            let setting = SpaceSetting::named(key).filter(|s| *s != SpaceSetting::Name)?;
            Some((setting, (!value.is_null()).then(|| value.clone())))
        })
        .collect();
    if !for_the_space.is_empty()
        && let Some(remote) = remote
        && remote.set_space_settings(&for_the_space)?
    {
        patch.retain(|key, _| {
            SpaceSetting::named(key).is_none_or(|setting| setting == SpaceSetting::Name)
        });
    }
    if let Some(value) = patch.get_mut("mcpServers")
        && !value.is_null()
    {
        *value = room.protect_mcp_settings(value)?;
    }
    let servers = patch.contains_key("mcpServers");
    let models_dev = patch.contains_key(room::MODELS_DEV);
    if servers {
        room.invalidate_all()?;
    }
    let updated = update_settings(log, patch)?;
    // The live catalogue's switch is in force at once, not at the next start:
    // off puts the build's snapshot back and stops a fetch under way from
    // landing; on reads what was kept again.
    if models_dev {
        if room::models_dev(log) {
            crate::models::live::resume(log.root());
        } else {
            crate::models::live::forget();
        }
    }
    if servers {
        forget_removed_servers(log)?;
        // Replacing or deleting legacy sources also removes their
        // superseded plaintext values from the room's history.
        log.migrate_mcp_settings(|value| {
            room.protect_mcp_settings(value)
                .map_err(std::io::Error::other)
        })
        .map_err(|error| error.to_string())?;
    }
    // The invalidate and every durable append are done; let go of the policy
    // lock before the reattach, which takes each teammate's start gate. The
    // one order is `start_gate -> policy_update_lock`, so a message closing a
    // chapter under the start gate cannot deadlock against this.
    drop(held);
    if servers {
        room.reattach_all().await?;
    }
    Ok(updated)
}

/// Each web search provider as the Tools pane lists it: on or off at the
/// desk, whether a key is saved, and for SearXNG its instance URL. Never a
/// key.
pub(super) fn web_search_status(log: &Log, room: &Arc<dyn RoomHandle>) -> Result<Value, String> {
    let switches = crate::websearch::Switches::read(&room::try_settings(log)?);
    let keyed = room.websearch_keyed();
    Ok(json!(crate::contract::WebSearchStatus {
        providers: crate::websearch::ORDER
            .into_iter()
            .map(|provider| crate::contract::WebSearchProviderStatus {
                provider,
                name: crate::websearch::display_name(provider).to_string(),
                enabled: switches.on(provider),
                has_key: keyed.contains(&provider),
                takes_url: crate::websearch::self_hosted(provider),
                url: switches.url(provider).map(str::to_string),
            })
            .collect(),
    }))
}

/// One event per key, and `null` clears a key rather than setting it to
/// nothing — which puts the room's default back, because a deleted setting is
/// not an override.
pub(super) fn update_settings(log: &Log, patch: Map<String, Value>) -> Result<Value, String> {
    for (key, value) in patch {
        // MCP entries are a settings boundary. Canonicalise them before the
        // room event is written so a caller cannot persist an OAuth client
        // secret alongside public server configuration.
        let value = if key == "mcpServers" && !value.is_null() {
            Value::Array(crate::mcp::normalize_servers(&value))
        } else {
            value
        };
        let event = if value.is_null() {
            json!({ "kind": "setting", "id": key, "deleted": true })
        } else {
            json!({ "kind": "setting", "id": key, "value": value })
        };
        append(log, &event)?;
    }
    let mut settings = room::settings(log);
    if let Some(servers) = settings.get_mut("mcpServers") {
        *servers = crate::mcp::public_servers(servers);
    }
    Ok(Value::Object(settings))
}

/// The ids of the room's tool sources, as settings hold them now.
fn server_ids(log: &Log) -> Vec<String> {
    room::settings(log)
        .get("mcpServers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|server| server["id"].as_str().map(String::from))
        .collect()
}

/// A tool source removed from settings leaves every teammate's grant with
/// it. Removing it was the decision; a policy still naming it would only be
/// a warning that it is gone, on every teammate that ever had it. Each save
/// of the list settles every grant against it, so one left behind by an
/// older build goes too. Canonical host+admission-bound Space-shared MCP
/// server ids are kept so saving local servers never strips a teammate's
/// Selected Space tools, while bare UUIDs and hostless `space-<uuid>` ids
/// are pruned.
fn forget_removed_servers(log: &Log) -> Result<(), String> {
    let servers = server_ids(log);
    for mut persona in room::roster(log) {
        let granted = persona.mcp_policy.server_ids.len();
        persona
            .mcp_policy
            .server_ids
            .retain(|id| servers.contains(id) || crate::remote::is_shared_server_id(id));
        if persona.mcp_policy.server_ids.len() != granted {
            persona.updated_at = now();
            room::append_persona(log, &persona)?;
        }
    }
    Ok(())
}
