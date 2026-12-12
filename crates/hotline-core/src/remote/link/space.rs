//! A sealed prelude on *every* link, not an optional roster feature. There
//! is no federation seat yet. In particular a legacy roster cannot be read
//! as an offer to join an ungrouped desk.
use super::*;
use crate::remote::channel::Channel;
use crate::spaces::{self, Space};
use tokio::io::{AsyncRead, AsyncWrite};

const INVALID: &str = "That desk didn’t confirm its Space. Update it and link again.";
const CLOSED: &str = "The desk disconnected.";

/// A private desk explicitly confirmed as such cannot join a Space that
/// appeared while the question (or the owner connection) was open.
pub(super) fn check_owner(log: &crate::log::Log, expected: &LinkSpaces) -> Result<(), String> {
    if spaces::stored(log)?.map(|space| space.id) != expected.local {
        return Err("A desk’s Space changed. Check the Spaces and link again.".into());
    }
    if let (Some(here), Some(there)) = (&expected.local, &expected.peer)
        && here != there
    {
        return Err(linked::DIFFERENT_SPACES.into());
    }
    Ok(())
}

async fn read<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
) -> Result<Value, String> {
    match channel.next().await {
        Some(Ok(Message::Text(text))) if text.len() <= 4096 => {
            serde_json::from_str(&text).map_err(|_| INVALID.into())
        }
        _ => Err(CLOSED.into()),
    }
}

async fn send<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
    value: Value,
) -> Result<(), String> {
    channel
        .send(Message::text(value.to_string()))
        .await
        .map_err(|_| CLOSED.into())
}

/// The dialler speaks first. A discovery probe before Done sends nothing;
/// a last dial to unlink discloses no Space and never creates one.
pub(super) async fn agree<S: AsyncRead + AsyncWrite + Unpin>(
    remote: &Remote,
    channel: &mut Channel<S>,
    desk_id: &str,
    key: &str,
    ended: &CancellationToken,
    dialled: bool,
) -> Result<(), String> {
    let Agents { log, room, .. } = remote.agents()?;
    let first = if dialled {
        None
    } else {
        Some(read(channel).await?)
    };
    let record = linked::record(log, desk_id).ok_or(linked::RELINK)?;
    if ended.is_cancelled()
        || record.key.as_deref() != Some(key)
        || record.found
        || (record.unconfirmed.is_some() && !record.dials)
    {
        return Err(linked::RELINK.into());
    }
    // A paused link may still be ended by its own key, even when its
    // Space can't be agreed. No other command can run here.
    if let Some(goodbye) = &first
        && goodbye["cmd"] == "federation.unlink"
        && goodbye["id"].is_i64()
    {
        room.unlinked(desk_id).await?;
        send(
            channel,
            json!({"id":goodbye["id"], "ok":true, "result":null}),
        )
        .await?;
        return Err(CLOSED.into());
    }
    let here = spaces::stored(log)?;
    if let Some(error) = record.space_error(here.as_ref()) {
        return Err(error.into());
    }
    let offer = || json!({"space": here});
    let frame = if let Some(frame) = first {
        frame
    } else {
        send(channel, offer()).await?;
        read(channel).await?
    };
    let there: Option<Space> =
        serde_json::from_value(frame.get("space").ok_or(INVALID)?.clone()).map_err(|_| INVALID)?;
    if !dialled {
        send(channel, offer()).await?;
    }
    // Simultaneous dials elect the same creator on both channels. Neither
    // side mints an id while the other already has one. A renamed label
    // never competes with a local one, and a different id always fails.
    let create = here.is_none() && there.is_none();
    let creator = create && remote.status_desktop_id().as_str() < desk_id;
    let created = if create && !creator {
        let space: Space =
            serde_json::from_value(read(channel).await?["created"].clone()).map_err(|_| INVALID)?;
        if space.name != "Personal" {
            return Err(INVALID.into());
        }
        Some(space)
    } else {
        None
    };
    let space = linked::choose_space(log, desk_id, key, there.as_ref(), created.as_ref(), ended)?;
    if creator {
        send(channel, json!({"created": space})).await?;
    }
    send(channel, json!({"joined": space.id})).await?;
    if read(channel).await?["joined"] != space.id {
        return Err(INVALID.into());
    }
    room.bind_link(desk_id, key, &space, ended).await
}
