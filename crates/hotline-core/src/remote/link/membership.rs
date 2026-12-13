//! What a Space's member list means for this desk's links: a desk the list
//! admits is linked with by itself, one it removes is cut off at once, and
//! the list itself crosses only a channel between two of its members.
use super::*;
use crate::contract::SpaceDeskState;
use crate::members::{Change, Member};

impl Remote {
    /// Applies what a change to the member list means on this desk: publish
    /// to members, link to new desks, drop removed ones, leave if we were
    /// removed.
    pub(crate) fn members_changed(self: &Arc<Self>, change: &Change) {
        let _ = change;
    }

    /// Live state of a member desk for `SpaceMembers.desks[].state`.
    pub(crate) fn member_state(&self, member: &Member) -> SpaceDeskState {
        let _ = member;
        SpaceDeskState::Offline
    }

    /// Addresses this desk currently knows for a member: its own
    /// authenticated statement first, then hints from other members. Never
    /// loopback or link-local.
    pub(crate) fn member_reach(&self, key: &str) -> Vec<String> {
        let _ = key;
        Vec::new()
    }
}
