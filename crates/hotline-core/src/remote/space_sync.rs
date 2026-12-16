//! A Space scan subscribes exactly that owner phone at the scanned desk.
//! Never ask a teammate link to delegate authority. Use saved desktop-owner
//! keys, and check the peer's Space before disclosing a phone's public key.
//!
//! This is the sync of the released phone and of 0.53.0-beta.3, kept as it
//! was for them. It offers per-desk invitations and makes nobody a member:
//! from beta.4 a phone reads the Space from `spaces.members`, which starts
//! from the signed member list and never from the desks this computer can
//! open as an owner.
use super::{
    Phone,
    client::{Client, Connection, PairedDesk},
    floor, lock, relay, v2,
};
use crate::contract::{DeviceRole, PairKind, SpacePhoneMember};
use futures_util::{SinkExt, StreamExt, stream};
use serde_json::{Value, json};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

const DENIED: &str = "This phone is not linked to this Space.";

impl Phone {
    fn subscribed(&self) -> Result<(String, String), String> {
        let state = lock(&self.remote.state);
        let grant = state
            .saved
            .grants
            .iter()
            .find(|g| {
                state.saved.enabled
                    && g.device.id == self.id
                    && g.device.kind == Some(PairKind::Phone)
                    && g.device.role == DeviceRole::Owner
                    && !self.cancel.is_cancelled()
            })
            .ok_or(DENIED)?;
        let id = grant.space_phone_root.clone().ok_or(DENIED)?;
        let key = grant.device.public_key.clone().ok_or(DENIED)?;
        drop(state);
        let _membership = crate::spaces::hold_membership(&self.remote.agents()?.log, &id)?;
        Ok((id, key))
    }

    /// An owner pairing alone is not a Space admission. Recheck on each
    /// dispatch and snapshot, including after reconnects or a change of root.
    pub(crate) fn owns_work(&self) -> bool {
        use crate::contract::SpaceMemberKind;
        let Some(proof) = &self.work_owner else {
            return false;
        };
        self.role == DeviceRole::Owner
            && !self.cancel.is_cancelled()
            && self.remote.work_binding(&proof.key).as_ref() == Some(proof)
            && self.remote.member(&proof.key).is_some_and(|m| {
                m.admission == proof.admission
                    && matches!(
                        (self.kind, m.kind),
                        (Some(PairKind::Phone), SpaceMemberKind::Phone)
                            | (Some(PairKind::Desktop), SpaceMemberKind::Desktop)
                    )
            })
    }

    fn work_setter(&self) -> Result<String, String> {
        if !self.owns_work() {
            return Err(DENIED.into());
        }
        let key = &self.work_owner.as_ref().ok_or(DENIED)?.key;
        Ok(work_device(&self.shown_name(), key))
    }

    /// `desks.answer` from this owner's seat, a phone's or a desktop's,
    /// said to be its answer by the name this desk knows it by.
    pub(crate) fn answer_work(
        &self,
        ask: &str,
        answer: crate::contract::DeskAnswer,
    ) -> Result<(), String> {
        self.remote
            .answer_work_as(ask, answer, &self.work_setter()?, Some(self))
    }

    /// `desks.work` from this owner's seat: the setting, read or set, the
    /// change recorded under this seat's name.
    pub(crate) fn desk_work(
        &self,
        mode: Option<crate::contract::DeskMode>,
    ) -> Result<crate::contract::DeskWork, String> {
        self.remote
            .desk_work_as(mode, &self.work_setter()?, Some(self))
    }

    /// What this desk calls the device behind this seat: a paired one by
    /// the name it paired under; a member of the Space by the person's
    /// name for that desk here, else the name its record gave it.
    pub(crate) fn shown_name(&self) -> String {
        let Some(key) = &self.member else {
            return lock(&self.remote.state)
                .saved
                .all_grants()
                .find(|grant| grant.device.id == self.id)
                .map_or_else(
                    || "A paired device".to_owned(),
                    |grant| grant.device.name.clone(),
                );
        };
        let linked = self.remote.agents().ok().and_then(|agents| {
            crate::linked::records(&agents.log)
                .into_iter()
                .find(|record| record.key.as_deref() == Some(key.as_str()))
                .map(|record| record.shown())
        });
        linked
            .or_else(|| {
                self.remote
                    .member(key)
                    .and_then(|member| member.subject.name)
            })
            .unwrap_or_else(|| "A device of the Space".to_owned())
    }

    pub(crate) fn admit_space_phone(
        &self,
        id: &str,
        desk_id: &str,
        public_key: &str,
    ) -> Result<Value, String> {
        if self.kind != Some(PairKind::Desktop)
            || self.role != DeviceRole::Owner
            || self.pairing_cancel().is_cancelled()
        {
            return Err(DENIED.into());
        }
        self.remote
            .space_admission(id, desk_id, public_key)
            .map(Value::String)
    }

    pub(crate) async fn sync_space(&self) -> Result<Value, String> {
        let (id, key) = self.subscribed()?;
        let here = self.remote.status_desktop_id();
        let mut seen = std::collections::HashSet::new();
        // A desk the Space's member list holds removed is offered to no
        // phone, whatever pairing this computer still keeps with it.
        let removed = self.remote.removed_member_keys();
        let peers: Vec<_> = relay::paired(&self.remote.root)
            .into_iter()
            .filter(|p| {
                !removed.contains(&p.desk_key)
                    && p.desk_id != here
                    && crate::linked::valid_desk_id(&p.desk_id)
                    && seen.insert(p.desk_id.clone())
            })
            .collect();
        // Bound work even on a failing route. Deliver partial success; the
        // next authenticated connection can fill gaps without a new scan.
        let mut members = Vec::new();
        let gather = async {
            let requests = stream::iter(peers)
                .map(|peer| {
                    let request = self.request_member(peer, &id, &key);
                    async move {
                        tokio::time::timeout(Duration::from_secs(4), request)
                            .await
                            .ok()
                            .flatten()
                    }
                })
                .buffer_unordered(6);
            tokio::pin!(requests);
            while let Some(result) = requests.next().await {
                if let Some(member) = result {
                    members.push(member);
                    if members.len() == 24 {
                        break;
                    }
                }
            }
        };
        let _ = tokio::time::timeout(Duration::from_secs(10), gather).await;
        self.subscribed()?;
        let owned = relay::paired(&self.remote.root);
        members.retain(|member| {
            owned.iter().any(|p| {
                p.desk_id == member.desk_id && v2::phone_url_matches(&member.url, &p.desk_key)
            })
        });
        Ok(json!({"id":id,"members":members}))
    }

    async fn request_member(
        &self,
        peer: PairedDesk,
        id: &str,
        key: &str,
    ) -> Option<SpacePhoneMember> {
        let mut owner = Client::new(self.remote.store.clone())
            .open(&peer, None)
            .await
            .ok()?;
        let hello = receive(&mut owner).await?;
        if hello["type"] != "hello"
            || hello["protocolVersion"] != 2
            || hello["desktopId"] != peer.desk_id
            || !floor::current(floor::said(&hello))
            || !hello["capabilities"]
                .as_array()?
                .iter()
                .any(|c| c == "spacePhoneAdmission")
        {
            return None;
        }
        if ask(&mut owner, 1, "spaces.status", json!({})).await?["id"] != id {
            return None;
        }
        self.subscribed().ok()?;
        let params = json!({"id":id,"deskId":peer.desk_id,"publicKey":key});
        let answer = ask(&mut owner, 2, "spaces.admit_phone", params).await?;
        let url = answer.as_str()?;
        if !v2::phone_url_matches(url, &peer.desk_key) {
            return None;
        }
        Some(SpacePhoneMember {
            desk_id: peer.desk_id,
            url: url.into(),
        })
    }
}

pub(super) async fn receive(owner: &mut Connection) -> Option<Value> {
    let Message::Text(text) = owner.next().await?.ok()? else {
        return None;
    };
    serde_json::from_str(&text).ok()
}

pub(super) async fn ask(
    owner: &mut Connection,
    id: u32,
    cmd: &str,
    params: Value,
) -> Option<Value> {
    let request = json!({"id":id,"cmd":cmd,"params":params});
    owner.send(Message::text(request.to_string())).await.ok()?;
    loop {
        let mut reply = receive(owner).await?;
        if reply["id"] == id {
            return (reply["ok"] == true).then(|| reply["result"].take());
        }
    }
}

/// A stable reference distinguishes equally named devices.
fn work_device(name: &str, key: &str) -> String {
    let short = uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, key.as_bytes())
        .simple()
        .to_string();
    format!("{} ({})", crate::linked::plain(name, 64), &short[..12])
}

impl super::Remote {
    pub(super) fn work_binding(&self, key: &str) -> Option<super::WorkOwner> {
        let (_, list, me) = self.membership()?;
        Some(super::WorkOwner {
            key: key.into(),
            root: list.root().into(),
            local: list.trusts(&me)?.admission.clone(),
            target: me,
            admission: list.trusts(key)?.admission.clone(),
        })
    }

    pub(crate) fn local_work_setter(&self) -> String {
        work_device(&super::desktop_name(), &self.status_desktop_id())
    }
}
