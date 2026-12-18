//! What a command does.
//!
//! The room's own memory is the wire's to write: a teammate and a setting are
//! events on the room stream, and this is the only thing that appends them.
//! Everything else — a session, a secret, the models a key can reach — is
//! asked of the [`RoomHandle`], because a running agent and a vault are not
//! things to reimplement behind a door.

mod inbound;
pub(super) mod models;
pub(crate) mod persona;
mod settings;

use super::{Parts, RoomHandle, threads};
use crate::contract::{Command, ThreadAnswer, ThreadId};
use crate::log::{Log, StreamId};
use crate::store::{chapters, search};
use crate::{paths, room};
use models::{remember_model, set_backend, set_config, set_model, welcome};
use persona::{
    MobileDraft, apply_persona_update, arrange_personas, create_persona, delete_persona,
    kept_teammate, lead_persona, living, mobile_persona_access, mobile_persona_computer,
    mobile_persona_create, mobile_persona_patch, pin_persona, set_mode,
};
use serde_json::{Map, Value, json};
use settings::{update_settings, web_search_status};
use std::sync::Arc;

pub(crate) use hotline_voice::call_room::VOICE_COMMAND;
// Set by the door a message came in at, never by the message: whether this
// socket declared `threads2`, for the commands whose answer carries lines a
// thread's link is one of.
tokio::task_local! { pub(crate) static THREADS2: bool; }

pub(crate) fn threads2() -> bool {
    THREADS2.try_with(|declared| *declared).unwrap_or(false)
}

// Set by the door a message came in at, never by the message: which of the
// person's apps wrote it.
pub(crate) use hotline_voice::call_room::{PROMPT_CLIENT, PromptClient, prompt_client};

pub(crate) fn from_voice() -> bool {
    VOICE_COMMAND.try_with(|()| ()).is_ok()
}

/// Runs work that reads or writes files or a database on the blocking pool,
/// so a search over a large index or a whole tape does not stop the other
/// sockets' frames from being read.
async fn off_the_reactor<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| format!("The work did not finish: {error}"))?
}

pub(crate) async fn run(
    command: Command,
    log: &Log,
    room: &Arc<dyn RoomHandle>,
    parts: &Parts,
) -> Result<Value, String> {
    match command {
        Command::ImagesStatus {} => Ok(json!(room.images_status())),
        Command::WebsearchStatus {} => web_search_status(log, room),
        Command::WebsearchSetEnabled { provider, enabled } => {
            settings::set_web_search_enabled(log, room, provider, enabled).await
        }
        Command::WebsearchSetUrl { provider, url } => {
            settings::set_web_search_url(log, room, provider, url.as_deref()).await
        }
        Command::WebsearchSetKey { provider, key } => {
            room.websearch_set_key(provider, key.as_deref())?;
            web_search_status(log, room)
        }
        Command::Ping {} => Ok(Value::Null),
        Command::LinkPreview { url } => Ok(json!(crate::link_preview::preview(log, &url).await)),
        Command::LinkIcon { site } => Ok(json!(crate::link_preview::icon(log, &site).await)),
        Command::CapabilitiesOptions {} => room
            .capability_options()
            .await
            .map(|options| json!(options)),
        Command::VoiceStatus { input_mode } => Ok(json!(
            voice(parts)?.status_for(input_mode.unwrap_or_default())
        )),
        Command::VoiceCallStart {
            call_id,
            thread,
            persona_id,
            stream_audio,
            input_mode,
            mode,
            input_rate,
            endpoint,
            locale,
        } => {
            let request = crate::voice::CallRequest {
                target: persona_id,
                thread,
                stream_audio: stream_audio.unwrap_or_default(),
                input_mode: input_mode.unwrap_or_default(),
                mode: mode.unwrap_or_default(),
                mic_rate: input_rate,
                endpoint: endpoint.unwrap_or_default(),
                locale,
            };
            Ok(json!(voice(parts)?.start_call(
                &call_id,
                request,
                room.clone()
            )?))
        }
        Command::VoiceListen {
            call_id,
            index,
            data,
        } => {
            voice(parts)?.listen(&call_id, index, &data)?;
            Ok(Value::Null)
        }
        Command::VoicePartial {
            call_id,
            seq,
            text,
            speaking,
            at,
            voice_at,
            locale,
        } => {
            voice(parts)?.partial(
                &call_id,
                seq,
                &text,
                crate::voice::ClientMeter {
                    speaking,
                    at,
                    voice_at,
                },
                locale.as_deref(),
            )?;
            Ok(Value::Null)
        }
        Command::VoiceFrontAudio { call_id, seq, data } => {
            voice(parts)?.front_audio(&call_id, seq, &data)?;
            Ok(Value::Null)
        }
        Command::VoiceFrontBarge { call_id, played_ms } => {
            voice(parts)?.front_barge(&call_id, played_ms).await?;
            Ok(Value::Null)
        }
        Command::VoiceText {
            call_id,
            seq,
            text,
            silence_ms,
        } => {
            voice(parts)?.text(&call_id, seq, &text, silence_ms)?;
            Ok(Value::Null)
        }
        Command::VoiceAudio {
            call_id,
            seq,
            index,
            data,
            r#final,
            silence_ms,
        } => {
            voice(parts)?.audio(&call_id, seq, index, &data, r#final, silence_ms)?;
            Ok(Value::Null)
        }
        Command::VoiceUtterance {
            call_id,
            seq,
            mime_type,
            data,
            duration_ms,
            silence_ms,
        } => {
            voice(parts)?.utterance(&call_id, seq, &mime_type, &data, duration_ms, silence_ms)?;
            Ok(Value::Null)
        }
        Command::VoiceInputState { call_id, speaking } => {
            voice(parts)?.input_state(&call_id, speaking)?;
            Ok(Value::Null)
        }
        Command::VoiceInterrupt { call_id, played } => {
            voice(parts)?.interrupt(&call_id, played)?;
            Ok(Value::Null)
        }
        Command::VoiceHold {
            call_id,
            hold,
            played,
        } => {
            voice(parts)?.hold(&call_id, hold, played)?;
            Ok(Value::Null)
        }
        Command::VoiceCallEnd { call_id, played } => {
            voice(parts)?.hang_up(&call_id, played)?;
            Ok(Value::Null)
        }
        Command::VoiceModels {} => Ok(json!(voice(parts)?.speech_models())),
        Command::VoiceModelInstall { model_id } => {
            Ok(json!(voice(parts)?.install_speech_model(&model_id)?))
        }
        Command::VoiceModelCancel { model_id } => {
            Ok(json!(voice(parts)?.cancel_speech_model(&model_id)))
        }
        Command::VoiceModelRemove { model_id } => {
            Ok(json!(voice(parts)?.remove_speech_model(&model_id)?))
        }
        Command::VoiceTranscribe { mime_type, data } => {
            Ok(json!(crate::contract::VoiceTranscript {
                text: voice(parts)?.transcribe(&mime_type, &data).await?,
            }))
        }
        Command::FilesBrowse { path } => {
            tokio::task::spawn_blocking(move || super::files::browse(&path))
                .await
                .map_err(|_| "The file browser stopped.".to_string())?
        }
        Command::FilesMkdir { path } => {
            tokio::task::spawn_blocking(move || super::files::mkdir(&path))
                .await
                .map_err(|_| "The file browser stopped.".to_string())?
        }
        Command::FilesDownload { path, offset } => {
            tokio::task::spawn_blocking(move || super::files::download(&path, offset))
                .await
                .map_err(|_| "The download stopped.".to_string())?
        }
        Command::FilesUploadStart(_)
        | Command::FilesUploadChunk { .. }
        | Command::FilesUploadFinish { .. }
        | Command::FilesUploadCancel { .. } => Err("Uploads need a live desk connection.".into()),
        Command::RemoteStatus {} => Ok(json!(remote(parts)?.status())),
        Command::RemoteConfigure { enabled, host } => {
            Ok(json!(remote(parts)?.configure(enabled, &host).await?))
        }
        Command::RemoteDevices {} => Ok(json!(remote(parts)?.devices())),
        Command::RemoteRevoke { device_id } => Ok(json!(remote(parts)?.revoke(&device_id)?)),
        Command::RemoteRelay {
            desk_id,
            links_relay_only,
        } => Ok(json!(
            remote(parts)?.route_links(desk_id, links_relay_only)?
        )),
        Command::RemoteRelays {} => Ok(json!(remote(parts)?.relay_servers())),
        Command::RemotePublicUrl { url } => {
            Ok(json!(remote(parts)?.set_public_url(url.as_deref())?))
        }
        Command::RemotePairing {
            role,
            kind,
            id,
            cancel,
        } => remote(parts)?.pairing(role, kind, id, cancel),
        Command::RemoteConfirm { id, yes, code } => {
            remote(parts)?.confirm(&id, yes, code.as_deref())?;
            Ok(Value::Null)
        }
        // A look ends with the socket that started it, so only a live desk
        // connection starts one (`wire/socket.rs`).
        Command::DesksDiscover { .. } => Err("Looking needs a live desk connection.".into()),
        Command::DesksLinkFound { desk } => Ok(json!(remote(parts)?.link_found(desk).await?)),
        Command::DesksLinkSettle {
            desk_id,
            key,
            claim_id,
            yes,
        } => {
            remote(parts)?
                .link_settle(&desk_id, &key, &claim_id, yes)
                .await
        }
        Command::DesksLinkWith { link } => Ok(json!(remote(parts)?.link_with(&link).await?)),
        Command::SpacesPairPhone {
            id,
            desk_id,
            members,
        } => Ok(json!(remote(parts)?.space_phone(id, &desk_id, members)?)),
        Command::SpacesSyncPhone {} | Command::SpacesAdmitPhone { .. } => {
            Err("This command requires a paired device.".into())
        }
        Command::SpacesSetup { name, ack } => {
            crate::spaces::setup(log, name.as_deref(), ack.as_deref())
        }
        Command::SpacesReleaseStarter { .. } => Err("Use a paired desktop on a new server.".into()),
        Command::SpacesMove { action } => remote(parts)?.move_teammates(action, None).await,
        Command::SpacesStatus {} => Ok(json!(crate::spaces::stored(log)?)),
        Command::SpacesRename { name } => Ok(json!(crate::spaces::rename(log, &name)?)),
        Command::SpacesLeave { id } => {
            match parts.remote.upgrade() {
                Some(remote) => remote.space_leave(&id).await?,
                None => crate::spaces::leave(log, &id)?,
            }
            Ok(Value::Null)
        }
        Command::SpacesMembers {} => Ok(json!(
            parts
                .remote
                .upgrade()
                .and_then(|remote| remote.space_members_served())
        )),
        Command::SpacesRemove {
            id,
            key,
            compromised,
            dry_run,
        } => remote(parts)?.space_remove(&id, key.as_deref(), compromised, dry_run),
        Command::SpacesSetComms { on } => {
            remote(parts)?.space_set_comms(on)?;
            Ok(Value::Null)
        }
        Command::SpacesConvert { dry_run, expected } => {
            remote(parts)?
                .space_convert(dry_run, expected.as_deref())
                .await
        }
        // Each speaks for the pairing it came in on (`wire/socket.rs`).
        Command::SpacesConvertProof { .. } | Command::SpacesTie { .. } => {
            Err("This command requires a paired desktop.".into())
        }
        Command::SpacesChatMove { persona_id } => {
            Ok(json!(remote(parts)?.chat_move(&persona_id).await))
        }
        Command::SpacesHome {} => Ok(json!(remote(parts)?.home_status()?)),
        Command::SpacesPreviewHome { target } => {
            Ok(json!(remote(parts)?.preview_home(target).await?))
        }
        Command::SpacesPrepareHome { plan, permit } => {
            if plan.selection.is_some() {
                return Err("Review this teammate move again.".into());
            }
            Ok(json!(remote(parts)?.prepare_home(*plan, permit).await?))
        }
        Command::SpacesFinishHome {
            transfer,
            resume_background,
        } => Ok(json!(
            remote(parts)?
                .finish_home(&transfer, resume_background)
                .await?
        )),
        Command::SpacesCancelHome { transfer } => {
            Ok(json!(remote(parts)?.cancel_home(&transfer).await?))
        }
        Command::SpacesAllowHome { .. } => Err("Approve this move from a paired desktop.".into()),
        Command::SpacesComputers {} => Ok(json!(remote(parts)?.space_computers().await?)),
        Command::SpacesOffer { root, enabled } => {
            remote(parts)?.offer_space(&root, enabled).await?;
            Ok(Value::Null)
        }
        Command::SpacesStopHosted { workload } => {
            remote(parts)?.pause_hosted(&workload).await?;
            Ok(Value::Null)
        }
        Command::SpacesResumeHosted { workload } => {
            remote(parts)?.resume_hosted(&workload).await?;
            Ok(Value::Null)
        }
        Command::SpacesPlacement { persona_id } => {
            Ok(json!(remote(parts)?.computer_place(&persona_id).await?))
        }
        Command::SpacesPlace {
            root,
            persona_id,
            workload,
            pin,
            here,
            enabled,
        } => {
            let wanted = match pin {
                Some(desk) => crate::remote::Wanted::Desk(desk),
                None if here => crate::remote::Wanted::Here,
                None => crate::remote::Wanted::Automatic,
            };
            let held = room.policy_update_lock().lock_owned().await;
            let current = persona::living(log, &persona_id)?;
            let remote = remote(parts)?;
            let placed = remote
                .plan_computer(&root, &current, workload.as_deref(), wanted, enabled)
                .await?;
            let saved = persona::apply_persona_update_locked(
                log,
                room,
                &persona_id,
                &json!({"computer":placed.computer}),
                held,
            )
            .await;
            // The book follows the teammate's record, never ahead of it.
            if saved.is_err()
                && crate::room::roster(log)
                    .iter()
                    .find(|p| p.id == persona_id)
                    .is_some_and(|p| p.computer == current.computer)
            {
                remote.unplace(placed.before)?;
            }
            saved
        }
        Command::SpacesTools {} => Ok(json!(remote(parts)?.space_tools().await?)),
        Command::SpacesShareTool { server, shared } => {
            remote(parts)?.share_tool(&server, shared)?;
            Ok(Value::Null)
        }
        Command::SpacesGrantTool { tool, teammate } => {
            Ok(json!(remote(parts)?.grant_tool(&tool, &teammate)?))
        }
        Command::SpacesRevokeTool { grant } => {
            remote(parts)?.revoke_tool(&grant)?;
            Ok(Value::Null)
        }
        Command::DesksArchive { .. } => {
            Err("Open the archive from a current owner connection.".into())
        }
        Command::DesksTags { change } => {
            Ok(json!(remote(parts)?.desk_tags(change.as_ref(), None)?))
        }
        Command::DesksAccess {} => Ok(json!(remote(parts)?.desk_access()?)),
        // Here only from this desk's own seat: an owner's seat comes with
        // its device, which says who chose (`wire/socket.rs`).
        Command::DesksWork { mode } => {
            let target = remote(parts)?;
            Ok(json!(target.desk_work(mode, &target.local_work_setter())?))
        }
        Command::DesksAnswer { ask, answer } => {
            let target = remote(parts)?;
            target.answer_work(&ask, answer, &target.local_work_setter())?;
            Ok(Value::Null)
        }
        Command::DesksActivity { before } => Ok(json!(remote(parts)?.desk_activity(before)?)),
        Command::DesksStop { operation } => {
            remote(parts)?.stop_project(&operation)?;
            Ok(Value::Null)
        }
        Command::DesksLinks {} => Ok(json!(remote(parts)?.desk_links()?)),
        Command::DesksLink {
            key,
            desk_id,
            expected,
        } => Ok(json!(
            remote(parts)?
                .link_confirmed(&desk_id, &key, expected)
                .await?
        )),
        Command::DesksLinkAccept {
            desk_id,
            name,
            key,
            generation,
            expected,
        } => {
            remote(parts)?
                .accept_link(&desk_id, &name, &key, generation, expected)
                .await
        }
        Command::DesksUnlink { key, desk_id } => {
            remote(parts)?.unlink_confirmed(&desk_id, &key).await?;
            Ok(Value::Null)
        }
        Command::DesksTakeMessages {
            key,
            desk_id,
            on,
            quiet,
        } => {
            remote(parts)?
                .take_messages(&desk_id, &key, on, quiet)
                .await?;
            Ok(Value::Null)
        }
        Command::DesksAnswerComms {
            key,
            desk_id,
            allow,
        } => {
            remote(parts)?.answer_comms(&desk_id, &key, allow).await?;
            Ok(Value::Null)
        }
        Command::DesksRename { key, desk_id, name } => {
            Ok(json!(remote(parts)?.rename_link(&desk_id, &key, &name)?))
        }
        Command::FederationRoster { .. }
        | Command::FederationDeliver { .. }
        | Command::FederationUnlink {}
        | Command::FederationAskComms {}
        | Command::FederationMcp { .. }
        | Command::FederationMembers { .. } => Err("Only a linked desk sends that.".into()),
        // All authentication traffic needs socket ownership checked by the wire.
        Command::AgentAuthStart { .. }
        | Command::AgentAuthPoll { .. }
        | Command::AgentAuthInput { .. }
        | Command::AgentAuthCancel { .. }
        | Command::BackendAuthStart { .. }
        | Command::BackendAuthPoll { .. }
        | Command::BackendAuthInput { .. }
        | Command::BackendAuthCancel { .. } => {
            Err("Sign-in requires its owning desktop connection.".into())
        }
        Command::MobilePrompt { .. }
        | Command::MobileAttachment { .. }
        | Command::MobilePushRegister { .. } => Err("This command requires a paired phone.".into()),
        Command::RemoteBecomeRelay {} => {
            Err("Only a paired device changes its own pairing.".into())
        }
        Command::MobilePersonaCreate {
            request_id,
            name,
            goal,
            backend_id,
            model_id,
            effort_id,
        } => {
            let asked = MobileDraft {
                name,
                goal,
                backend_id,
                model_id,
                effort_id,
            };
            mobile_persona_create(log, room, &request_id, asked).await
        }
        Command::MobilePersonaUpdate { id, name, goal } => {
            let patch = mobile_persona_patch(name, goal)?;
            apply_persona_update(log, room, &id, &patch).await
        }
        Command::MobilePersonaAccess {
            id,
            reach,
            mode_id,
            background_work,
        } => mobile_persona_access(log, room, &id, reach, mode_id, background_work).await,
        Command::MobilePersonaComputer {
            id,
            enabled,
            memory,
            cpus,
        } => mobile_persona_computer(log, room, &id, enabled, memory, cpus).await,
        Command::PersonaCreate { draft } => create_persona(log, draft),
        Command::PersonaUpdate { id, patch } => apply_persona_update(log, room, &id, &patch).await,
        Command::PersonaDelete { id } => {
            let had_computer = {
                let gate = room.policy_update_lock();
                let _held = gate.lock().await;
                delete_persona(log, room, &id)?
            };
            // Gone, the teammate's container goes too, before the answer and
            // with the policy lock let go, as a change's stop does
            // (`apply_persona_update_locked`).
            if had_computer {
                room.computer_taken_away(&id, true).await?;
            }
            Ok(Value::Null)
        }
        Command::PersonaArchive { id } => room.archive(&id).await.map(|()| Value::Null),
        Command::PersonaRestore { id } => room.restore(&id).await.map(|()| Value::Null),
        Command::CollaborationRevoke { from, to } => {
            // Work the Always already let in stops with it: the receiver's
            // authority is revoked before the record is, and started again
            // after, as any change to what may reach it is. A direction with
            // no live Always has nothing to take away, and its receiver's
            // work is left alone.
            let held = room.policy_update_lock().lock_owned().await;
            if !crate::session::consent::standing(&log.load(&StreamId::Room), &from, &to) {
                return Ok(Value::Null);
            }
            let receiver = room::roster(log)
                .into_iter()
                .any(|persona| persona.id == to);
            if receiver {
                room.invalidate(&to)?;
            }
            let revoked = crate::session::consent::revoke(log, &from, &to);
            drop(held);
            // The Revoke is written by now: a restart that cannot be placed
            // is the receiver's to say on its session, not this answer's.
            if receiver && let Err(error) = room.reattach_soon(&to).await {
                eprintln!("{to} was not started again after a Revoke: {error}");
            }
            revoked.map(|_| Value::Null)
        }
        Command::PersonaPin { id, slot } => {
            let gate = room.policy_update_lock();
            let _held = gate.lock().await;
            pin_persona(log, &id, slot)
        }
        Command::PersonaArrange { ids } => {
            let gate = room.policy_update_lock();
            let _held = gate.lock().await;
            arrange_personas(log, &ids)
        }
        Command::PersonaLead { id } => {
            let gate = room.policy_update_lock();
            let _held = gate.lock().await;
            lead_persona(log, id.as_deref())
        }
        Command::SettingsUpdate { patch } => settings::apply_update(log, room, patch).await,

        Command::CredentialCreate {
            provider_id,
            label,
            secret,
        } => room
            .credential_create(&provider_id, &label, &secret)
            .await
            .map(|credential| json!(credential)),
        Command::CredentialRevoke { id } => room.credential_revoke(&id).map(|()| Value::Null),
        Command::CredentialRename { id, label } => room
            .credential_rename(&id, &label)
            .map(|credential| json!(credential)),
        Command::CredentialDelete { id } => room.credential_delete(&id).await.map(|()| Value::Null),
        Command::CredentialLogin { provider_id } => room
            .credential_login(&provider_id)
            .await
            .map(|prompt| json!(prompt)),
        Command::CredentialLoginCancel { login_id } => room
            .credential_login_cancel(&login_id)
            .map(|()| Value::Null),
        Command::CredentialConnectLocal { base_url } => room
            .credential_connect_local(&base_url)
            .await
            .map(|credential| json!(credential)),
        Command::CredentialCustomSave { id, draft } => room
            .credential_custom_save(id.as_deref(), draft)
            .map(|credential| json!(credential)),
        Command::CredentialCustomModels {
            id,
            base_url,
            secret,
        } => room
            .credential_custom_models(id.as_deref(), &base_url, secret.as_deref())
            .await
            .map(|models| json!(models)),
        Command::CredentialLoginStatus { login_id } => {
            room.login_status(&login_id).map(|status| json!(status))
        }
        Command::CredentialRefreshModels { provider_id } => room
            .credential_refresh_models(&provider_id)
            .await
            .map(|models| json!(models)),
        Command::CredentialList {} => Ok(json!(room.credentials())),
        Command::McpAuthStart { server_id } | Command::McpAuthReconnect { server_id } => {
            room.mcp_auth_start(&server_id).await
        }
        Command::McpAuthCallback {
            login_id,
            callback_url,
        } => room.mcp_auth_callback(&login_id, &callback_url).await,
        Command::McpAuthStatus { server_id } => room.mcp_auth_status(&server_id).await,
        Command::McpAuthSignOut { server_id } => {
            let held = room.policy_update_lock().lock_owned().await;
            room.invalidate_all()?;
            // Failed credential deletion must leave the old capabilities
            // revoked; reattaching would restore access the operator removed.
            room.mcp_auth_sign_out(&server_id).await?;
            // The invalidate and the sign-out are done; let go of the policy
            // lock before the reattach, which takes each teammate's start
            // gate. The one order is `start_gate -> policy_update_lock`, so a
            // chapter close cannot deadlock against this.
            drop(held);
            room.reattach_all().await?;
            Ok(Value::Null)
        }
        Command::McpSecretSet {
            server_id,
            url,
            secret,
        } => room
            .mcp_secret_set(&server_id, &url, &secret)
            .map(|()| Value::Null),
        Command::BackendsList {} => Ok(json!(room.backends().await)),
        Command::HarnessUpdates {} => Ok(json!(room.harness_updates())),
        Command::HarnessUpdatesCheck {} => Ok(json!(room.harness_updates_check().await)),
        Command::HarnessUpdate { backend_id } => room
            .harness_update(&backend_id)
            .await
            .map(|update| json!(update)),
        Command::SkillsList { persona_id } => room
            .skills(persona_id.as_deref())
            .map(|skills| json!(skills)),
        // The gateway is a folder in the data directory, which the log owns;
        // no session is touched, so the room is not asked.
        Command::SkillsAdd { path } => {
            let gateway = paths::skills_path(log.root());
            std::fs::create_dir_all(&gateway)
                .map_err(|error| format!("{} could not be made: {error}", gateway.display()))?;
            crate::skills::add_to_gateway(&gateway, std::path::Path::new(&path))
                .map(|entry| json!(entry))
        }
        Command::SkillsRemove { name } => {
            crate::skills::remove_from_gateway(&paths::skills_path(log.root()), &name)
                .map(|()| Value::Null)
        }
        // The switch is a room setting naming what is offered; the person's
        // folder itself is never written.
        Command::SkillsOffer { name, offered } => {
            let offering = crate::skills::Offering::from_settings(log.root(), &room::settings(log));
            let entry = offering.home_entry(&name)?;
            let mut patch = Map::new();
            patch.insert(
                crate::skills::OFFERED_SETTING.to_owned(),
                json!(offering.switched(&name, offered)),
            );
            update_settings(log, patch)?;
            Ok(json!(crate::contract::SkillEntry {
                offered: Some(offered),
                ..entry
            }))
        }
        Command::ProvidersList {} => Ok(json!(crate::models::providers())),
        Command::ModelsList {} => Ok(json!(room.models())),
        Command::ModelsCatalog { provider_id } => room
            .models_catalog(&provider_id)
            .map(|models| json!(models)),
        Command::ModelsManualSet {
            provider_id,
            model_ids,
        } => room
            .models_manual_set(&provider_id, &model_ids)
            .map(|models| json!(models)),
        Command::ModelsEfforts { model_id } => Ok(json!(room.models_efforts(&model_id))),

        Command::SessionStart { persona_id } => {
            let info = room.start(&persona_id).await?;
            if let Ok(persona) = living(log, &persona_id) {
                remember_model(log, room, &persona).await?;
            }
            Ok(json!(info))
        }
        Command::SessionStop { persona_id } => room.stop(&persona_id).map(|()| Value::Null),
        Command::SessionRetry { persona_id } => room.retry(&persona_id).await.map(|()| Value::Null),
        Command::SessionPrompt {
            persona_id,
            text,
            reply_to,
            attachments,
            about_item,
        } => {
            threads::prompt(
                log,
                room,
                &ThreadId::dm(persona_id),
                &text,
                reply_to,
                about_item,
                attachments,
            )
            .await
        }
        Command::SessionCancel {
            persona_id,
            interrupt,
        } => threads::cancel(room, &ThreadId::dm(persona_id), interrupt),
        Command::ProcessStop { persona_id, id } => {
            room.process_stop(&persona_id, &id).map(|()| Value::Null)
        }
        Command::ProcessOutput { persona_id, id } => room
            .process_output(&persona_id, &id)
            .map(|output| json!(output)),
        Command::SessionSetModel {
            persona_id,
            model_id,
        } => set_model(log, room, &persona_id, &model_id)
            .await
            .map(|info| json!(info)),
        Command::SessionSetBackend {
            persona_id,
            backend_id,
            model_id,
        } => set_backend(
            log,
            room,
            &persona_id,
            crate::driver::acp::registry::canonical(&backend_id),
            model_id.as_deref(),
        )
        .await
        .map(|info| json!(info)),

        Command::SessionSetMode {
            persona_id,
            mode_id,
        } => set_mode(log, room, &persona_id, &mode_id)
            .await
            .map(|info| json!(info)),
        Command::SessionSetConfig {
            persona_id,
            config_id,
            value,
        } => set_config(log, room, &persona_id, &config_id, &value)
            .await
            .map(|info| json!(info)),
        Command::PlanRefresh { persona_id } => room.plan_refresh(&persona_id).map(|()| Value::Null),
        Command::SessionAnswerPermission {
            persona_id,
            request_id,
            option_id,
        } => {
            threads::answer(
                log,
                room,
                &ThreadId::dm(persona_id),
                ThreadAnswer::Permission {
                    request_id,
                    option_id,
                },
            )
            .await
        }
        Command::TeammatesExchangeStop { a, b } => room.stop_exchange(&a, &b).map(|()| Value::Null),
        Command::TeammatesExchangeResume { a, b } => {
            room.resume_exchange(&a, &b).map(|()| Value::Null)
        }
        Command::TeammateQuietResume { persona_id } => room
            .answer_quiet_pause(&persona_id, true)
            .map(|()| Value::Null),
        Command::TeammateQuietStop { persona_id } => room
            .answer_quiet_pause(&persona_id, false)
            .map(|()| Value::Null),
        Command::HumanAnswer {
            persona_id,
            action_id,
            status,
            note,
        } => {
            threads::answer(
                log,
                room,
                &ThreadId::dm(persona_id),
                ThreadAnswer::Human {
                    action_id,
                    status,
                    note,
                },
            )
            .await
        }

        Command::SearchThread {
            persona_id,
            query,
            limit,
        } => {
            // The index keeps a deleted teammate's lines, as its tape stays
            // on disk; it is searched while the room keeps the teammate.
            kept_teammate(log, &persona_id)?;
            let root = log.root().to_path_buf();
            off_the_reactor(move || search::search(&root, &persona_id, &query, limit)).await
        }
        Command::SearchAll { query, limit } => {
            let root = log.root().to_path_buf();
            let mut found =
                off_the_reactor(move || search::search_all(&root, &query, limit)).await?;
            // And across everyone, a hit of a teammate the room no longer
            // keeps is left out.
            let kept: std::collections::HashSet<String> = crate::room::roster(log)
                .into_iter()
                .chain(crate::room::archived(log))
                .map(|persona| persona.id)
                .collect();
            if let Some(hits) = found.get_mut("hits").and_then(Value::as_array_mut) {
                hits.retain(|hit| {
                    hit.get("personaId")
                        .and_then(Value::as_str)
                        .is_some_and(|id| kept.contains(id))
                });
            }
            Ok(found)
        }
        Command::TapePage {
            persona_id,
            before,
            limit,
            through,
        } => threads::page(
            log,
            &ThreadId::dm(persona_id),
            &before,
            limit,
            through.as_deref(),
        ),
        Command::FileRead {
            persona_id,
            event_id,
            index,
            offset,
            size,
        } => {
            // A file in an archived teammate's conversation is still read.
            kept_teammate(log, &persona_id)?;
            if let Some(edge) = size {
                crate::sent::read_message_thumb(
                    log,
                    &persona_id,
                    &event_id,
                    index.unwrap_or(0),
                    offset,
                    edge,
                )
                .await
                .map(|chunk| json!(chunk))
            } else {
                let log = log.clone();
                off_the_reactor(move || {
                    crate::sent::read_message(
                        &log,
                        &persona_id,
                        &event_id,
                        index.unwrap_or(0),
                        offset,
                    )
                    .map(|chunk| json!(chunk))
                })
                .await
            }
        }
        Command::AvatarRead {
            persona_id,
            hash,
            offset,
            size,
        } => {
            // An archived teammate's face is still drawn, in the Archived list.
            kept_teammate(log, &persona_id)?;
            match size {
                Some(edge) => {
                    crate::session::avatar::read_thumb(log.root(), &persona_id, &hash, offset, edge)
                        .await
                        .map(|chunk| json!(chunk))
                }
                None => crate::session::avatar::read(log.root(), &persona_id, &hash, offset)
                    .map(|chunk| json!(chunk)),
            }
        }
        Command::AvatarGenerate { persona_id } => {
            living(log, &persona_id)?;
            room.generate_avatar(&persona_id)
                .await
                .map(|()| Value::Null)
        }
        // Drawn off the reactor: a seed is at most 64 plain characters and
        // one style's SVG, so its cost is bounded, and nothing is written.
        Command::AvatarPreview { seed } => {
            off_the_reactor(move || {
                crate::session::avatar::face::preview(&seed)
                    .map(|svg| json!(crate::contract::AvatarPreview { svg }))
            })
            .await
        }
        Command::ChapterList { persona_id } => {
            // A chapter's title and note say what was said in it.
            kept_teammate(log, &persona_id)?;
            let log = log.clone();
            off_the_reactor(move || Ok(json!(chapters::list(&log, &persona_id)))).await
        }
        // The desk's own seat alone (`Seat::permits`): each names a path on
        // the desk's disk.
        Command::BackupCreate { path } => {
            let log = log.clone();
            off_the_reactor(move || {
                crate::backup::create(&log, std::path::Path::new(&path)).map(|made| json!(made))
            })
            .await
        }
        Command::BackupInspect { path } => {
            let root = log.root().to_path_buf();
            off_the_reactor(move || {
                crate::backup::inspect(&root, std::path::Path::new(&path))
                    .map(|summary| json!(summary))
            })
            .await
        }
        Command::BackupStatus {} => Ok(json!(crate::backup::status(log.root()))),
        Command::BackupRelease {} => room
            .let_them_work()
            .await
            .map(|()| json!(crate::backup::status(log.root()))),
        Command::ChapterStartFresh { persona_id } => room
            .start_fresh_chapter(&persona_id)
            .await
            .map(|chapter| json!(chapter)),
        Command::ChapterResume { persona_id } => room
            .resume_chapter(&persona_id)
            .await
            .map(|chapter| json!(chapter)),
        Command::TeammateTools { persona_id } => Ok(json!(room.teammate_tools(&persona_id))),

        Command::ScheduleCreate {
            persona_id,
            kind,
            when,
            every,
            at,
            days,
            prompt,
            quiet,
            reminder,
        } => room
            .schedule_create(
                &persona_id,
                kind,
                when,
                every,
                at.as_deref(),
                days.as_deref(),
                &prompt,
                quiet.unwrap_or(false),
                reminder.unwrap_or(false),
            )
            .map(|job| json!(job)),
        Command::ScheduleList {} => Ok(json!(room.schedule_list())),
        Command::ScheduleCancel { id } => room.schedule_cancel(&id).map(|()| Value::Null),
        Command::ScheduleSetQuiet { id, quiet } => {
            room.schedule_set_quiet(&id, quiet).map(|()| Value::Null)
        }

        Command::SideStart { persona_id, text } => room
            .side_start(&persona_id, &text)
            .await
            .map(|summary| json!(summary)),
        Command::SidePrompt {
            side_id,
            text,
            attachments,
        } => {
            threads::prompt(
                log,
                room,
                &ThreadId::side(side_id),
                &text,
                None,
                None,
                attachments,
            )
            .await
        }
        Command::SideCancel { side_id } => threads::cancel(room, &ThreadId::side(side_id), false),
        Command::SideArchive { side_id } => threads::close(room, &ThreadId::side(side_id)),
        Command::SideContinue { side_id } => room
            .side_continue(&side_id)
            .await
            .map(|summary| json!(summary)),
        // A side thread's summary carries its title and last words.
        Command::SideList { persona_id } => {
            kept_teammate(log, &persona_id)?;
            Ok(json!(room.side_list(&persona_id)))
        }
        Command::SideAnswerPermission {
            side_id,
            request_id,
            option_id,
        } => {
            threads::answer(
                log,
                room,
                &ThreadId::side(side_id),
                ThreadAnswer::Permission {
                    request_id,
                    option_id,
                },
            )
            .await
        }

        Command::PeersList { persona_id } => Ok(json!(room.peer_threads(&persona_id))),
        Command::PeersMarkRead { key, event_ids } => {
            Ok(json!(room.mark_peer_read(&key, &event_ids)))
        }

        Command::ClientHello { .. } => {
            Err("A hello is read at the door, on the socket it names.".into())
        }
        Command::ThreadList { persona_id } => {
            threads::list(log, room, persona_id.as_deref(), false)
        }
        Command::ThreadOpen { persona_id, text } => {
            threads::open(log, room, &persona_id, &text).await
        }
        Command::ThreadPrompt {
            thread,
            text,
            reply_to,
            attachments,
        } => threads::prompt(log, room, &thread, &text, reply_to, None, attachments).await,
        Command::ThreadCancel { thread, interrupt } => threads::cancel(room, &thread, interrupt),
        Command::ThreadPark { thread } => threads::park(room, &thread),
        Command::ThreadClose { thread } => threads::close(room, &thread),
        Command::ThreadContinue { thread } => threads::resume(log, room, &thread).await,
        Command::ThreadAnswer { thread, answer } => {
            threads::answer(log, room, &thread, answer).await
        }
        Command::ThreadPage {
            thread,
            before,
            limit,
            through,
        } => threads::page(log, &thread, &before, limit, through.as_deref()),
        Command::AsideList { persona_id } => {
            // What its threads told it, in their words.
            kept_teammate(log, &persona_id)?;
            let mut asides = crate::store::asides::of(log, &persona_id);
            asides.reverse();
            Ok(json!(asides))
        }
        Command::AsideSeen { persona_id } => {
            room.asides_seen(&persona_id)?;
            Ok(Value::Null)
        }
        Command::InboxList { persona_id } => {
            super::inbox::read(log, &persona_id).map(|view| json!(view))
        }
        Command::LoopsList { persona_id } => super::loops::read(log, &persona_id)
            .map(|loops| json!(loops))
            .map_err(|unreadable| match unreadable {
                super::loops::Unreadable::NoTeammate(error)
                | super::loops::Unreadable::Failed(error) => error,
            }),
        Command::LoopsDismiss { persona_id, id } => {
            room.loops_dismiss(&persona_id, &id).map(|item| json!(item))
        }
        Command::InboxItem { id } => super::inbox::item(log, &id).map(|item| json!(item)),
        Command::ThreadLoopIn { thread, persona_id } => {
            threads::loop_in(room, &thread, &persona_id).await
        }
        Command::InboundList {} => Ok(inbound::list(log)),
        Command::InboundAdd { draft } => inbound::add(log, room, draft).await,
        Command::InboundUpdate {
            id,
            muted,
            teammates,
            max_level,
            files_allowed,
            rate,
        } => {
            let patch = inbound::Patch {
                muted,
                teammates,
                max_level,
                files_allowed,
                rate,
            };
            inbound::update(log, room, &id, patch).await
        }
        Command::InboundRemove { id } => inbound::remove(log, room, &id).await,

        Command::ComputerCapacity {} => Ok(json!(room.computer_capacity().await)),
        Command::ComputerRuntimes {} => Ok(json!(room.computer_runtimes().await)),
        Command::ComputerReleases {} => {
            Ok(serde_json::to_value(room.computer_releases()).unwrap_or(Value::Null))
        }
        Command::ComputerReleasesCheck {} => {
            Ok(serde_json::to_value(room.computer_releases_check().await).unwrap_or(Value::Null))
        }
        Command::Welcome {} => {
            let events = log.load(&StreamId::Room);
            let welcome = welcome(
                &room::settings_from_events(&events),
                room::personas(&events).len(),
                room::has_had_a_teammate(&events),
                &room.credentials(),
                room.backends().await,
            );
            Ok(serde_json::to_value(welcome).unwrap_or(Value::Null))
        }
        Command::DeskLooking { looking } => {
            room.desk_looking(looking);
            Ok(Value::Null)
        }
        Command::BrowserSnapshot { persona_id, fresh } => {
            living(log, &persona_id)?;
            let snapshot = if fresh == Some(true) {
                room.browser_snapshot_fresh(&persona_id).await
            } else {
                room.browser_snapshot(&persona_id)
            };
            snapshot
                .map(|snapshot| json!(snapshot))
                .ok_or_else(|| "That teammate's browser has no picture yet.".to_string())
        }
        Command::BrowserTakeOver { persona_id } => {
            living(log, &persona_id)?;
            room.browser_take(&persona_id, true)
                .await
                .map(|view| json!(view))
        }
        Command::BrowserHandBack { persona_id } => {
            living(log, &persona_id)?;
            room.browser_take(&persona_id, false)
                .await
                .map(|view| json!(view))
        }
        Command::BrowserInput { persona_id, input } => {
            living(log, &persona_id)?;
            room.browser_input(&persona_id, &input)
                .await
                .map(|snapshot| json!(snapshot))
        }
        Command::BrowserStep { persona_id, step } => {
            living(log, &persona_id)?;
            room.browser_step(&persona_id, step)
                .await
                .map(|snapshot| json!(snapshot))
        }
        Command::BrowserGo { persona_id, url } => {
            living(log, &persona_id)?;
            room.browser_go(&persona_id, &url)
                .await
                .map(|snapshot| json!(snapshot))
        }
        Command::BrowserVisitAnyway { persona_id } => {
            living(log, &persona_id)?;
            room.browser_visit_anyway(&persona_id)
                .await
                .map(|snapshot| json!(snapshot))
        }
        Command::ComputerStatus { persona_id } => {
            living(log, &persona_id)?;
            room.computer_status(&persona_id)
                .await
                .map(|status| json!(status))
        }
        Command::ComputerStart { persona_id } => {
            living(log, &persona_id)?;
            room.computer_start(&persona_id).await.map(|()| Value::Null)
        }
        Command::ComputerStop { persona_id } => {
            living(log, &persona_id)?;
            room.computer_stop(&persona_id).await.map(|()| Value::Null)
        }
        Command::ComputerRemove { persona_id } => {
            living(log, &persona_id)?;
            room.computer_remove(&persona_id)
                .await
                .map(|()| Value::Null)
        }
        Command::ComputerUpdate { persona_id } => {
            living(log, &persona_id)?;
            room.computer_update(&persona_id)
                .await
                .map(|()| Value::Null)
        }
        Command::ComputerMigrationAnswer {
            persona_id,
            snapshots,
        } => {
            living(log, &persona_id)?;
            room.computer_migration_answer(&persona_id, snapshots)
                .await
                .map(|()| Value::Null)
        }
        Command::ComputerRestart { persona_id } => {
            living(log, &persona_id)?;
            room.computer_restart(&persona_id)
                .await
                .map(|()| Value::Null)
        }
        Command::ComputerCookieLends { persona_id } => {
            living(log, &persona_id)?;
            room.cookie_lends(&persona_id)
                .await
                .map(|lends| json!(lends))
        }
        Command::ComputerCookieLendable {} => {
            room.cookie_lendable().await.map(|sites| json!(sites))
        }
        Command::ComputerCookieLend { persona_id, site } => {
            living(log, &persona_id)?;
            room.cookie_lend(&persona_id, &site)
                .await
                .map(|lend| json!(lend))
        }
        Command::ComputerCookieLendSet {
            persona_id,
            id,
            keep_fresh,
            ends,
        } => {
            living(log, &persona_id)?;
            room.cookie_lend_set(&persona_id, &id, keep_fresh, ends)
                .await
                .map(|lend| json!(lend))
        }
        Command::ComputerCookieSources {} => {
            room.cookie_sources().await.map(|sources| json!(sources))
        }
        Command::ComputerCookieSourceSet {
            browser_id,
            profile_id,
            on,
        } => room
            .cookie_source_set(&browser_id, &profile_id, on)
            .await
            .map(|sources| json!(sources)),
        Command::BrowserLocalList { persona_id } => room
            .browser_local_list(&persona_id)
            .await
            .map(|origins| json!(origins)),
        Command::BrowserLocalRemove { persona_id, origin } => {
            room.browser_local_remove(&persona_id, &origin).await?;
            room.browser_local_list(&persona_id)
                .await
                .map(|origins| json!(origins))
        }
        Command::ComputerCookieHolders {} => {
            room.cookie_holders().await.map(|holders| json!(holders))
        }
        Command::ComputerCookiesPush {
            persona_id,
            transfer,
        } => room
            .computer_cookies_push(&persona_id, transfer)
            .await
            .map(|sites| json!(sites)),
        Command::SecretsCaptureAnswer(answer) => room
            .secrets_capture_answer(answer)
            .await
            .map(|()| Value::Null),
        Command::SecretsUseSet { name, r#use } => room
            .secrets_use_set(&name, r#use)
            .await
            .map(|secret| json!(secret)),
        Command::ComputerCookieOffers { persona_id } => {
            living(log, &persona_id)?;
            Ok(json!(room.computer_cookie_offers(&persona_id).await))
        }
        Command::ComputerCookieSites {} => {
            room.computer_cookie_sites().await.map(|sites| json!(sites))
        }
        Command::ComputerCookieAnswer {
            persona_id,
            id,
            answer,
            source,
        } => room
            .computer_cookie_answer(&persona_id, &id, answer, source)
            .await
            .map(|()| Value::Null),
        Command::ComputerCookieRemove { persona_id, id } => room
            .computer_cookie_remove(&persona_id, &id)
            .await
            .map(|()| Value::Null),
        Command::SecretsUseAnswer {
            persona_id,
            use_id,
            answer,
        } => room
            .secrets_use_answer(&persona_id, &use_id, answer)
            .await
            .map(|()| Value::Null),
        Command::SecretsList {} => room.secrets_list().map(|secrets| json!(secrets)),
        Command::SecretsSet {
            name,
            value,
            used_with,
        } => room
            .secrets_set(&name, &value, used_with.as_ref())
            .await
            .map(|secret| json!(secret)),
        Command::SecretsUsedWithSet { name, used_with } => room
            .secrets_used_with_set(&name, used_with.as_ref())
            .await
            .map(|secret| json!(secret)),
        Command::SecretsServices {} => Ok(json!(crate::vault::services())),
        Command::SecretsDelete { name } => room.secrets_delete(&name).await.map(|()| Value::Null),
        Command::SecretsLoginSet {
            r#use,
            name,
            sites,
            username,
            password,
            totp,
        } => room
            .secrets_login_set(&name, &sites, &username, &password, totp.as_deref(), r#use)
            .await
            .map(|secret| json!(secret)),
        Command::SecretsPasskeyRegister {
            name,
            persona_id,
            rp_id,
        } => {
            living(log, &persona_id)?;
            room.secrets_passkey_register(&name, &persona_id, &rp_id)
                .await
                .map(|registration| json!(registration))
        }
        Command::SecretsPasskeyRegistration { persona_id } => room
            .secrets_passkey_registration(&persona_id)
            .await
            .map(|registration| json!(registration)),
        Command::SecretsPasskeyAnswer {
            persona_id,
            ask_id,
            approved,
        } => room
            .secrets_passkey_answer(&persona_id, &ask_id, approved)
            .await
            .map(|registration| json!(registration)),
        Command::SecretsPasskeyCancel { persona_id } => room
            .secrets_passkey_cancel(&persona_id)
            .await
            .map(|()| Value::Null),
    }
}

fn voice(parts: &Parts) -> Result<&Arc<crate::voice::Calls>, String> {
    parts
        .voice
        .as_ref()
        .ok_or_else(|| "Voice is not available on this desk.".into())
}

fn remote(parts: &Parts) -> Result<Arc<crate::remote::Remote>, String> {
    parts
        .remote
        .upgrade()
        .ok_or_else(|| "Remote access is not available in this room.".into())
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn append(log: &Log, event: &Value) -> Result<(), String> {
    log.append(&StreamId::Room, event)
        .map(|_| ())
        .map_err(|error| format!("The room's stream could not be written: {error}."))
}
