//! Owner controls for one desk. Computer hosting and the chosen relay keep
//! their original stores so an upgrade cannot hide or revoke either.
use super::*;
use crate::contract::{DeskTagChange, DeskTags};

const FILE: &str = "desk-teammates.json";
const UNREADABLE: &str = "This desk could not read its Teammates setting.";

fn enabled(root: &Path) -> Result<bool, String> {
    match crate::credentials::private_read(&root.join(FILE)) {
        Ok(file) => serde_json::from_reader(file).map_err(|_| UNREADABLE.into()),
        // An existing desk that can already host agents keeps that ability.
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(_) => Err(UNREADABLE.into()),
    }
}

/// Hold through the append so a simultaneous removal sees the new teammate.
pub(crate) fn admit_teammate(root: &Path) -> Result<std::sync::MutexGuard<'static, ()>, String> {
    let guard = crate::members::hold_updates();
    if !enabled(root)? {
        return Err("Turn on Teammates for this desk in Settings → Devices first.".into());
    }
    Ok(guard)
}

impl Remote {
    pub(crate) fn desk_tags(
        self: &Arc<Self>,
        change: Option<&DeskTagChange>,
        owner: Option<&Phone>,
    ) -> Result<DeskTags, String> {
        // Choosing commits a signed member record under the member writer.
        // Only the local desktop may sign, never an owner seat on its behalf.
        if let Some(DeskTagChange::ChooseRelay { previous, route }) = change {
            if owner.is_some() {
                return Err("Choose the Relay from this Space’s desktop window.".into());
            }
            self.choose_relay(previous.as_deref(), route.as_deref())?;
        }
        let _updates = crate::members::hold_updates();
        let mut offer = None;
        if owner.is_some_and(|seat| !seat.owns_work() || !Arc::ptr_eq(self, &seat.remote)) {
            return Err("This device no longer owns this desk.".into());
        }
        let log = &self.agents()?.log;
        let mut teammates = enabled(log.root())?;
        let mut computers = self.computer_tag(None)?;
        match change {
            Some(DeskTagChange::Teammates { enabled }) if *enabled != teammates => {
                if !enabled && self.receiving_teammates()? {
                    return Err("Finish the move to this desk before turning off Teammates.".into());
                }
                if !enabled && !crate::room::roster(log).is_empty() {
                    return Err("Move or archive the teammates on this desk first.".into());
                }
                atomic_write(
                    &log.root().join(FILE),
                    if *enabled { b"true" } else { b"false" },
                )
                .map_err(message)?;
                teammates = *enabled;
            }
            Some(DeskTagChange::Computers { enabled }) => {
                computers = self.computer_tag(Some(*enabled))?;
            }
            Some(DeskTagChange::OfferRelay { previous, base }) => {
                offer = Some(self.authorize_host(previous.as_deref(), base, owner)?);
            }
            _ => {}
        }
        let (relay_id, space_relay) = self.space_relay_status(offer);
        Ok(DeskTags {
            teammates,
            computers,
            relay_id,
            relay_capable: space_relay.base.is_some(),
            space_relay: Some(space_relay),
        })
    }
}

impl Phone {
    /// An older owner window may still offer a server. It cannot bypass
    /// current admission or stop a running computer via the old switch.
    pub(crate) fn legacy_offer(&self, root: &str, enabled: bool) -> Result<(), String> {
        let _updates = crate::members::hold_updates();
        if !self.owns_work()
            || self
                .work_owner
                .as_ref()
                .is_none_or(|proof| proof.root != root)
        {
            return Err("Reopen Devices to check this Space.".into());
        }
        self.remote.computer_tag(Some(enabled)).map(drop)
    }

    pub(crate) fn desk_tags(&self, change: Option<&DeskTagChange>) -> Result<DeskTags, String> {
        self.remote.desk_tags(change, Some(self))
    }
}

impl Phone {
    pub(crate) async fn desk_archive(
        &self,
        id: Option<&str>,
        at: Option<i64>,
    ) -> Result<Value, String> {
        let desk = self.remote.agents()?;
        if !self.owns_work() {
            return Err("This device no longer owns this desk.".into());
        }
        match (id, at) {
            (Some(id), Some(at)) => {
                let seat = self.clone();
                desk.room
                    .restore_reviewed(id, at, Box::new(move || seat.owns_work()))
                    .await?;
            }
            (None, None) => {}
            _ => return Err("Choose the teammate again.".into()),
        }
        let _updates = crate::members::hold_updates();
        if !self.owns_work() {
            return Err("This device no longer owns this desk.".into());
        }
        Ok(Value::Array(
            crate::room::archived(&desk.log)
                .into_iter()
                .filter(|p| desk.log.can_restore_teammate(&p.id))
                .map(|p| json!({"id":p.id,"name":p.name,"archivedAt":p.archived_at}))
                .collect(),
        ))
    }
}
