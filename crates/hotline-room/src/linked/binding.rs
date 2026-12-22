//! A Space is not a bearer credential. Only a link this desk deliberately
//! made can join one, and the grant sticks to that link's Noise key.
use super::{Record, append, key_elsewhere, record, records_held};
use crate::spaces::{self, Space};
use hotline_contract::LinkSpaces;
use hotline_store::log::{Log, StreamId};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

pub const RELINK: &str = "Unlink this desk and link it again to confirm its Space.";
/// A link that never said which Space it was for. Nobody has to end it: it is
/// made again by itself once the two desks are in one.
pub const BEFORE_SPACES: &str =
    "Linked before Spaces. Works again once both desks are in the same Space.";
/// How long an ask to move is good for. The desktop that asked opens the
/// link at once, and asks again before each later try.
pub const MOVES_WITHIN_MS: i64 = 2 * 60 * 1000;
pub const DIFFERENT_SPACES: &str =
    "These desks belong to different Spaces. Spaces can’t be merged.";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SpaceBinding {
    /// A deliberate owner link pins both desks, including a private desk.
    Owner(LinkSpaces),
    /// Invitations and discovery show no preview of the remote Space. Each
    /// side pins its own membership when the claim is made.
    Invited {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        join_space: bool,
        local: Option<String>,
    },
    /// This desk goes from its own Space `from`, where it is alone, or from
    /// none, into the Space `into` of the desktop that asked it, once that desktop opens
    /// the link and says that Space ([`move_space`]). It stays so until this
    /// desk is in that Space's list, so a channel that dies on the way is
    /// picked up where it stopped.
    Moving {
        from: Option<String>,
        into: String,
        /// The owner pairing the ask came over: what may be asked is that
        /// pairing's to ask, and it must still stand when the desk moves.
        window: String,
        /// When it was asked, for [`MOVES_WITHIN_MS`].
        asked: i64,
    },
    /// This link chose the Space but still needs a matching acknowledgement.
    /// A retry may see the peer already joined, never a different Space.
    Chosen {
        id: String,
    },
    Bound {
        id: String,
        key: String,
    },
    /// A failed join stays visible and removable, even after a restart.
    Conflict,
}

impl SpaceBinding {
    pub fn invited(log: &Log) -> Result<Self, String> {
        Ok(Self::Invited {
            join_space: false,
            local: spaces::stored(log)?.map(|space| space.id),
        })
    }
}

impl Record {
    pub fn space_error(&self, current: Option<&Space>) -> Option<&'static str> {
        match &self.space {
            Some(
                SpaceBinding::Owner(LinkSpaces { local, .. }) | SpaceBinding::Invited { local, .. },
            ) if current.map(|space| &space.id) == local.as_ref() => None,
            Some(SpaceBinding::Chosen { id }) if current.is_some_and(|space| space.id == *id) => {
                None
            }
            // Either side of the move, which a crash may stop between the
            // Space and this record.
            Some(SpaceBinding::Moving {
                from, into, asked, ..
            }) if (current.map(|space| &space.id) == from.as_ref()
                || current.is_some_and(|space| space.id == *into))
                && chrono::Utc::now().timestamp_millis() - asked < MOVES_WITHIN_MS =>
            {
                None
            }
            Some(SpaceBinding::Bound { id, key })
                if !key.is_empty()
                    && self.key.as_ref() == Some(key)
                    && current.is_some_and(|space| space.id == *id) =>
            {
                None
            }
            Some(SpaceBinding::Conflict) => Some(DIFFERENT_SPACES),
            None => Some(BEFORE_SPACES),
            _ => Some(RELINK),
        }
    }

    pub fn confirmed_in(&self, current: Option<&Space>) -> bool {
        self.unconfirmed.is_none()
            && !self.found
            && matches!(self.space, Some(SpaceBinding::Bound { .. }))
            && self.space_error(current).is_none()
    }
}

/// For roster, delivery and offline lookups. A pending or legacy link has
/// no authority even when its desk knows this desk's Space id and key.
pub fn confirmed(log: &Log, desk_id: &str) -> bool {
    confirmed_record(log, desk_id).is_some()
}

/// Take identity and offline data from the same snapshot as the check.
pub fn confirmed_record(log: &Log, desk_id: &str) -> Option<Record> {
    log.read(&StreamId::Room, |events| {
        let current = spaces::read(events).ok()?;
        super::read(events)
            .into_iter()
            .find(|record| record.desk_id == desk_id && record.confirmed_in(current.as_ref()))
    })
}

/// Checked both when choosing the Space and after hearing the peer's final
/// answer, under the same lock as removal. An ended grant cannot be revived.
fn authorized(
    log: &Log,
    desk_id: &str,
    key: &str,
    ended: &CancellationToken,
) -> Result<(Record, Option<Space>), String> {
    let record = record(log, desk_id).ok_or(RELINK)?;
    let current = spaces::stored(log)?;
    if let Some(error) = record.space_error(current.as_ref()) {
        return Err(error.into());
    }
    if ended.is_cancelled()
        || key.is_empty()
        || record.key.as_deref() != Some(key)
        || record.found
        || (record.unconfirmed.is_some() && !record.dials)
        || key_elsewhere(log, desk_id, key)
    {
        return Err(RELINK.into());
    }
    Ok((record, current))
}

/// [`choose_space`] for a link this desk moves over
/// ([`SpaceBinding::Moving`]): until its peer has proved its key and said the
/// very Space this desk was asked into, this desk stays in its own. The
/// record says nothing new: it is bound once the list holds this desk.
///
/// The caller holds the members' writer and has checked the pairing the ask
/// came over.
pub fn move_space(
    admission: &crate::members::Admission<'_>,
    desk_id: &str,
    key: &str,
    peer: Option<&Space>,
    ended: &CancellationToken,
) -> Result<Space, String> {
    let log = admission.log();
    let _held = records_held();
    let (record, current) = authorized(log, desk_id, key, ended)?;
    let Some(SpaceBinding::Moving { from, into, .. }) = &record.space else {
        return Err(RELINK.into());
    };
    let there = peer.filter(|space| space.id == *into).ok_or(RELINK)?;
    if current.is_none_or(|space| space.id != *into) {
        spaces::move_into(admission, from.as_deref(), there)?;
    }
    Ok(there.clone())
}

/// Check the authenticated offer separately from a new Personal ID: a
/// previously private peer cannot substitute an existing Space. Serialize
/// this choice with other grants and removal, including on simultaneous dials.
pub fn choose_space(
    log: &Log,
    desk_id: &str,
    key: &str,
    peer: Option<&Space>,
    created: Option<&Space>,
    ended: &CancellationToken,
) -> Result<Space, String> {
    let _held = records_held();
    let (mut record, current) = authorized(log, desk_id, key, ended)?;
    // A peer that was in no Space may have joined this desk's over a channel
    // that died before this desk heard it: it says so now.
    if let Some(SpaceBinding::Owner(expected)) = &record.space
        && peer.map(|space| &space.id) != expected.peer.as_ref()
        && !(expected.peer.is_none()
            && expected.local.is_some()
            && peer.map(|space| &space.id) == expected.local.as_ref())
    {
        return Err(RELINK.into());
    }
    let pending = matches!(
        record.space,
        Some(SpaceBinding::Owner(_) | SpaceBinding::Invited { .. })
    );
    let chosen = if let Some(here) = current {
        if peer.or(created).is_some_and(|there| there.id != here.id) {
            if pending {
                record.unconfirmed = None;
                record.space = Some(SpaceBinding::Conflict);
                append(log, &record)?;
            }
            return Err(DIFFERENT_SPACES.into());
        }
        here
    } else {
        // Unlike ensure(), join cannot return a Space created by another
        // action after our check and pass it off as this link's Personal.
        let space = peer.or(created).cloned().unwrap_or_else(spaces::personal);
        spaces::join(log, &space)?;
        space
    };
    if pending {
        record.space = Some(SpaceBinding::Chosen {
            id: chosen.id.clone(),
        });
        append(log, &record)?;
    }
    Ok(chosen)
}

/// Joining a Space by itself grants no access even to an offline roster. The
/// authenticated peer must have acknowledged that same id on this channel.
pub fn bind(
    log: &Log,
    desk_id: &str,
    key: &str,
    space: &Space,
    ended: &CancellationToken,
) -> Result<(), String> {
    let _held = records_held();
    let (mut record, current) = authorized(log, desk_id, key, ended)?;
    if current.as_ref().is_none_or(|here| here.id != space.id) {
        return Err(RELINK.into());
    }
    if record.confirmed_in(current.as_ref()) {
        return Ok(());
    }
    match &record.space {
        Some(SpaceBinding::Chosen { .. }) => {}
        Some(SpaceBinding::Moving { into, .. }) if *into == space.id => {
            spaces::moved(log, space)?;
        }
        _ => return Err(RELINK.into()),
    }
    record.space = Some(SpaceBinding::Bound {
        id: space.id.clone(),
        key: key.into(),
    });
    record.unconfirmed = None;
    append(log, &record)
}
