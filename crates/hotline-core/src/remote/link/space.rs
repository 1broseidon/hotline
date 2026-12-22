//! A sealed prelude on *every* link, not an optional roster feature. There
//! is no federation seat yet. In particular a legacy roster cannot be read
//! as an offer to join an ungrouped desk.
//!
//! Once both desks have said the same Space, two that speak member lists
//! say where each stands in that Space's list, and a link the person just
//! made adds the joining desk to it (`membership.rs`), before the link is
//! bound. A desk from before member lists says no `members` in its offer,
//! and is linked with as before.
use super::*;
use crate::remote::channel::Channel;
use crate::spaces::{self, Space};
use tokio::io::{AsyncRead, AsyncWrite};

pub(super) const INVALID: &str = "That desk didn’t confirm its Space. Update it and link again.";
const CLOSED: &str = "The desk disconnected.";
/// The largest frame read while the Space is agreed, before any list.
pub(super) const PRELUDE_MAX: usize = 4096;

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

pub(super) async fn read<S: AsyncRead + AsyncWrite + Unpin>(
    channel: &mut Channel<S>,
    most: usize,
) -> Result<Value, String> {
    match channel.next().await {
        Some(Ok(Message::Text(text))) if text.len() <= most => {
            serde_json::from_str(&text).map_err(|_| INVALID.into())
        }
        _ => Err(CLOSED.into()),
    }
}

pub(super) async fn send<S: AsyncRead + AsyncWrite + Unpin>(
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
///
/// Answers the channel, and the root of the member list both desks said
/// they are in, if they are: the list crosses the channel only under it.
pub(super) async fn agree<S: AsyncRead + AsyncWrite + Unpin>(
    remote: &Arc<Remote>,
    channel: Channel<S>,
    desk_id: &str,
    key: &str,
    ended: &CancellationToken,
    dialled: bool,
) -> Result<(Channel<S>, Option<String>), String> {
    let mut sealed = channel.limited(PRELUDE_MAX);
    let channel = &mut sealed;
    let Agents { log, room, .. } = remote.agents()?;
    let first = if dialled {
        None
    } else {
        Some(read(channel, PRELUDE_MAX).await?)
    };
    let record = linked::record(log, desk_id).ok_or(linked::RELINK)?;
    // Both desktops must explicitly agree to membership. Ordinary invitations
    // and nearby confirmations from older windows stay teammate links.
    let pairing = matches!(
        record.space,
        Some(
            linked::SpaceBinding::Owner(_)
                | linked::SpaceBinding::Moving { .. }
                | linked::SpaceBinding::Invited {
                    join_space: true,
                    ..
                }
        )
    );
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
    let confirmed = record.confirmed_in(here.as_ref());
    if let Some(error) = record.space_error(here.as_ref()) {
        return Err(error.into());
    }
    // A desk on its way into the other's Space says no other: its own, where
    // it is alone, is kept until it moves, and is no answer to give.
    let moving = match &record.space {
        Some(linked::SpaceBinding::Moving { into, window, .. }) => Some((into, window.as_str())),
        _ => None,
    };
    let here = here.filter(|here| moving.is_none_or(|(into, _)| here.id == *into));
    let offer = || json!({"space": here, "members": true, "membersV2": true});
    let frame = if let Some(frame) = first {
        frame
    } else {
        send(channel, offer()).await?;
        read(channel, PRELUDE_MAX).await?
    };
    let speaks_members = frame["members"] == true;
    let speaks_members_v2 = frame["membersV2"] == true;
    let there: Option<Space> =
        serde_json::from_value(frame.get("space").ok_or(INVALID)?.clone()).map_err(|_| INVALID)?;
    if !dialled {
        send(channel, offer()).await?;
    }
    // Simultaneous dials elect the same creator on both channels. Neither
    // side mints an id while the other already has one. A renamed label
    // never competes with a local one, and a different id always fails.
    let create = here.is_none() && there.is_none() && moving.is_none();
    let creator = create && remote.status_desktop_id().as_str() < desk_id;
    let created = if create && !creator {
        let space: Space =
            serde_json::from_value(read(channel, PRELUDE_MAX).await?["created"].clone())
                .map_err(|_| INVALID)?;
        if space.name != "Personal" {
            return Err(INVALID.into());
        }
        Some(space)
    } else {
        None
    };
    let space = if let Some((_, window)) = moving {
        remote.move_over(desk_id, key, window, there.as_ref(), ended)?
    } else {
        linked::choose_space(log, desk_id, key, there.as_ref(), created.as_ref(), ended)?
    };
    if creator {
        send(channel, json!({"created": space})).await?;
    }
    send(channel, json!({"joined": space.id})).await?;
    if read(channel, PRELUDE_MAX).await?["joined"] != space.id {
        return Err(INVALID.into());
    }
    // A list is larger than anything said so far; nothing is half-read here.
    let mut channel = sealed.limited(FRAME_MAX);
    let root = if speaks_members {
        membership::settle(
            remote,
            &mut channel,
            desk_id,
            key,
            &space,
            pairing,
            confirmed,
            speaks_members_v2,
            moving.map(|(_, window)| window),
            ended,
        )
        .await?
    } else {
        None
    };
    // It came to be in the list, and is bound only once it is.
    if moving.is_some() && root.is_none() {
        return Err(INVALID.into());
    }
    room.bind_link(desk_id, key, &space, ended).await?;
    // A link the person just made was not bound when the Space's setting
    // was last applied here.
    if pairing && root.is_some() {
        remote.follow_space_comms(Some(desk_id));
    }
    Ok((channel, root))
}
