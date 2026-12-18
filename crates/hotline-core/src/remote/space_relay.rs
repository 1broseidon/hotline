//! A signed setting chooses a route, never a peer key. The forwarding
//! identity is the desk's own authenticated Noise static with a dedicated
//! purpose. No owner credential is installed at the hub or given to a peer.
use super::*;
use crate::contract::{
    SpaceDeskState, SpaceMemberKind, SpaceMemberSubject, SpaceMemberType, SpaceRelayOffer,
    SpaceRelayStatus, SpaceSnapshot,
};
use crate::members::{self as list, Member, Members};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};

const CHANGED: &str = "The Space or its Relay changed. Review the choice again.";
const UNAVAILABLE: &str = "This desk needs a public HTTPS address and Remote turned on.";
/// A Relay choice refused at the list's cap. Every choice stays on the list
/// for good, so removing a desk or a device is not the way to make room.
const NO_ROOM: &str = "This Space’s member list is full, and every Relay choice stays on it for good, so this one could not be recorded. The Relay stays as it is.";

#[derive(Default, Clone, PartialEq, Eq)]
pub(super) struct Choice {
    pub revision: Option<String>,
    pub host: Option<SpaceRelayOffer>,
}

fn offer_bytes(offer: &SpaceRelayOffer) -> Vec<u8> {
    let mut unsigned = offer.clone();
    unsigned.sig.clear();
    let mut bytes = b"hotline-space-relay-offer-v1\0".to_vec();
    bytes.extend(serde_json::to_vec(&unsigned).expect("relay offer"));
    bytes
}

fn base_ok(base: &str, loopback: bool) -> bool {
    if base.len() > 260
        || !base.starts_with("https://")
        || base.ends_with('/')
        || base.contains(['@', '?', '#', '\\', '%'])
    {
        return false;
    }
    let Some(url) = url::Url::parse(base).ok() else {
        return false;
    };
    let public = match url.host() {
        Some(url::Host::Domain(domain)) => {
            let name = domain.trim_end_matches('.');
            name.contains('.')
                && name
                    .rsplit_once('.')
                    .is_none_or(|(_, suffix)| suffix != "local")
                && !name.ends_with(".internal")
                && !name.ends_with(".home.arpa")
        }
        Some(url::Host::Ipv4(ip)) => {
            !(ip.is_private()
                || ip.is_link_local()
                || (ip.is_loopback() && !loopback)
                || (ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1])))
        }
        Some(url::Host::Ipv6(ip)) => {
            !ip.is_unique_local()
                && !ip.is_unicast_link_local()
                && ip.to_ipv4_mapped().is_none()
                && (!ip.is_loopback() || loopback)
        }
        None => false,
    };
    if !public || url.port() == Some(0) {
        return false;
    }
    let normalized = url.as_str().trim_end_matches('/');
    let raw = format!("{base}/relay/probe");
    normalized == base
        && !url
            .path()
            .split('/')
            .any(|s| matches!(s, "." | ".." | "relay"))
        && client::dial_back_at(
            crate::contract::LinkReach {
                url: None,
                public: None,
                relay: Some(raw.clone()),
            },
            "probe",
            loopback,
        )
        .is_some_and(|r| r.relay.as_ref() == Some(&raw))
}

fn verified(m: &Members, o: &SpaceRelayOffer, loopback: bool) -> bool {
    m.root() == o.root
        && base_ok(&o.base, loopback)
        && relay::valid_desk(&o.desk_id)
        && m.desks.iter().any(|d| {
            d.subject.key == o.key
                && d.subject.id == o.desk_id
                && d.admission == o.admission
                && d.subject
                    .sign_key
                    .as_deref()
                    .is_some_and(|k| members::verify(k, &offer_bytes(o), &o.sig))
        })
        && m.desks
            .iter()
            .any(|d| d.admission == o.owner && d.kind == SpaceMemberKind::Desktop)
}

/// Take the high-water mark over all authenticated records, including
/// superseded authors. Loss of either admission disables a choice forever.
/// A concurrent tie disables forwarding until the next explicit choice.
fn choice(m: &Members, loopback: bool) -> Choice {
    let mut records = m
        .records()
        .into_iter()
        .filter(|r| r.record_type == SpaceMemberType::Setting && r.subject.id == list::RELAY)
        .filter_map(|r| Some(((r.seq, list::record_id(&r)?), r)))
        .collect::<Vec<_>>();
    records.sort_by(|a, b| a.0.cmp(&b.0));
    let Some(((seq, id), record)) = records.pop() else {
        return Choice::default();
    };
    let prior = records.last().map(|((_, hash), _)| hash.clone());
    let host = (|| {
        if records.last().is_some_and(|((n, _), _)| *n == seq)
            || seq != records.last().map_or(1, |((n, _), _)| n + 1)
        {
            return None;
        }
        let o: SpaceRelayOffer = serde_json::from_value(record.ext.get("route")?.clone()).ok()?;
        (record.space == o.space
            && record.ext.get("prior") == Some(&json!(prior.as_deref().unwrap_or(m.root())))
            && o.seq == seq
            && o.previous == prior
            && record.ext.get("signerAdmission")?.as_str()? == o.owner
            && verified(m, &o, loopback))
        .then_some(o)
    })();
    Choice {
        revision: Some(id),
        host,
    }
}

#[derive(Clone)]
pub(super) struct Registration {
    pub revision: String,
    pub name: String,
    pub url: String,
    pub host: client::PairedDesk,
}

/// The name a member desk registers under at the Relay a choice names:
/// `s/{choice}/{admission}/relay/{desk}`. It keeps a recognizable
/// `/relay/<desk>` suffix for older readers, and its `s/` prefix is one a
/// legacy (bare desk id) control can never claim.
fn registration_name(revision: &str, desk: &Member) -> String {
    format!("s/{revision}/{}/relay/{}", desk.admission, desk.subject.id)
}

impl Choice {
    fn registration(&self, desk: &Member) -> Option<Registration> {
        let route = self.host.as_ref()?;
        let revision = self.revision.as_deref()?;
        if desk.admission == route.admission || !relay::valid_desk(&desk.subject.id) {
            return None;
        }
        let name = registration_name(revision, desk);
        Some(Registration {
            revision: revision.into(),
            name: name.clone(),
            url: format!("{}/{name}", route.base),
            host: client::PairedDesk {
                desk_id: route.desk_id.clone(),
                name: String::new(),
                url: route.base.clone(),
                desk_key: route.key.clone(),
                public: None,
                relay: None,
                relay_declined: false,
            },
        })
    }
}

/// Reads the active relay choice from the compact `SpaceSnapshot` when
/// available (falling back to v1 `RELAY` setting records).
fn choice_with_snapshot(
    m: &Members,
    snapshot: Option<&SpaceSnapshot>,
    loopback: bool,
) -> Choice {
    let v1 = choice(m, loopback);
    let Some(snap) = snapshot.filter(|snap| snap.root == m.root()) else {
        return v1;
    };
    let revision = match (&snap.relay, v1.revision) {
        (Some(_), _) => list::snapshot_id(snap),
        (None, Some(_)) => list::snapshot_id(snap),
        (None, None) if snap.epoch > 1 => list::snapshot_id(snap),
        (None, None) => None,
    };
    let host = snap
        .relay
        .clone()
        .filter(|offer| verified(m, offer, loopback));
    Choice { revision, host }
}

fn next_relay_seq(m: &Members, snapshot: Option<&SpaceSnapshot>) -> Option<u64> {
    let v1_max = m.next_seq(list::RELAY).unwrap_or(1).saturating_sub(1);
    let snap_max = snapshot
        .and_then(|snap| snap.relay.as_ref())
        .map_or(0, |offer| offer.seq);
    v1_max.max(snap_max).checked_add(1)
}

impl Remote {
    pub(super) fn v1_relay_offer(&self, m: &Members) -> Option<SpaceRelayOffer> {
        choice(m, self.loopback_here()).host
    }

    fn relay_base(&self) -> Option<String> {
        self.public_endpoint()
            .filter(|v| base_ok(v, self.loopback_here()))
    }

    pub(super) fn relay_choice(&self) -> Choice {
        let snapshot = self.current_snapshot();
        self.membership()
            .map(|(_, m, _)| choice_with_snapshot(&m, snapshot.as_ref(), self.loopback_here()))
            .unwrap_or_default()
    }

    pub(super) fn authorize_host(
        &self,
        previous: Option<&str>,
        base: &str,
        caller: Option<&Phone>,
    ) -> Result<SpaceRelayOffer, String> {
        let (space, m, key) = self.membership().ok_or(CHANGED)?;
        let snapshot = self.current_snapshot();
        let me = m.trusts(&key).ok_or(CHANGED)?;
        if self.relay_base().as_deref() != Some(base) {
            return Err(UNAVAILABLE.into());
        }
        if choice_with_snapshot(&m, snapshot.as_ref(), self.loopback_here())
            .revision
            .as_deref()
            != previous
        {
            return Err(CHANGED.into());
        }
        let owner = match caller {
            Some(p) if p.owns_work() => p.work_owner.as_ref().ok_or(CHANGED)?.admission.clone(),
            None if self.served.is_none() => me.admission.clone(),
            _ => return Err(CHANGED.into()),
        };
        let mut offer = SpaceRelayOffer {
            space: space.id,
            root: m.root().into(),
            seq: next_relay_seq(&m, snapshot.as_ref()).ok_or(CHANGED)?,
            previous: previous.map(str::to_owned),
            owner,
            desk_id: me.subject.id.clone(),
            key,
            admission: me.admission.clone(),
            base: base.into(),
            sig: String::new(),
        };
        offer.sig = URL_SAFE_NO_PAD.encode(self.signing_key()?.sign(&offer_bytes(&offer)));
        if !verified(&m, &offer, self.loopback_here()) {
            return Err(CHANGED.into());
        }
        Ok(offer)
    }

    pub(super) fn choose_relay(
        self: &Arc<Self>,
        previous: Option<&str>,
        route: Option<&SpaceRelayOffer>,
    ) -> Result<(), String> {
        let (space, m, key) = self.membership().ok_or(CHANGED)?;
        let me = m.trusts(&key).ok_or(CHANGED)?;
        let snapshot = self.ensure_snapshot()?;
        let current = choice_with_snapshot(&m, snapshot.as_ref(), self.loopback_here());
        let expected_seq = next_relay_seq(&m, snapshot.as_ref());
        if self.served.is_some()
            || me.kind != SpaceMemberKind::Desktop
            || current.revision.as_deref() != previous
            || route.is_some_and(|o| {
                o.space != space.id
                    || o.previous.as_deref() != previous
                    || o.owner != me.admission
                    || Some(o.seq) != expected_seq
                    || !verified(&m, o, self.loopback_here())
            })
        {
            return Err(CHANGED.into());
        }
        // Snapshot edits never block on v1 `RECORDS_MAX`.
        let updated_snapshot = if snapshot.is_some() {
            self.update_snapshot(|snap, _| {
                snap.relay = route.cloned();
            })?
        } else {
            None
        };
        let v1_prior = choice(&m, self.loopback_here()).revision;
        let v1_matches = v1_prior.as_deref() == previous && expected_seq == m.next_seq(list::RELAY);
        let mut change = crate::members::Change {
            stored: updated_snapshot.is_some(),
            ..Default::default()
        };
        if v1_matches {
            let subject = SpaceMemberSubject {
                id: list::RELAY.into(),
                key: String::new(),
                kind: None,
                sign_key: None,
                reach: None,
                name: None,
            };
            let mut ext = serde_json::Map::new();
            // The member record canonical format forbids JSON null.
            ext.insert("prior".into(), json!(previous.unwrap_or(m.root())));
            let mut wire = route.map_or_else(|| json!(false), |offer| json!(offer));
            if previous.is_none()
                && let Some(fields) = wire.as_object_mut()
            {
                fields.remove("previous");
            }
            ext.insert("route".into(), wire);
            let record = self.sign_member(SpaceMemberType::Setting, subject, ext)?;
            if Some(record.seq) == m.next_seq(list::RELAY)
                && record.ext.get("signerAdmission") == Some(&json!(me.admission))
            {
                match self.apply(record) {
                    Ok((_, v1_change)) => change = v1_change,
                    Err(error) if error == list::FULL && updated_snapshot.is_some() => {}
                    Err(error) => {
                        return Err(if error == list::FULL {
                            NO_ROOM.to_string()
                        } else {
                            error
                        });
                    }
                }
            }
        }
        self.members_changed(&change);
        Ok(())
    }

    pub(super) fn space_relay_status(
        &self,
        offer: Option<SpaceRelayOffer>,
    ) -> (Option<String>, SpaceRelayStatus) {
        let selected = self.relay_choice();
        let mut status = SpaceRelayStatus {
            revision: selected.revision.clone(),
            base: self.relay_base(),
            offer,
            registered: false,
            ready: Vec::new(),
            away: Vec::new(),
            affected: Vec::new(),
        };
        if let Some((_, m, me)) = self.membership() {
            for d in &m.desks {
                let id = &d.subject.id;
                let here = d.subject.key == me;
                let host = selected
                    .host
                    .as_ref()
                    .is_some_and(|o| o.admission == d.admission);
                let away = !here && self.member_state(d) != SpaceDeskState::InSpace;
                if away {
                    status.away.push(id.clone());
                }
                let ready = host
                    || selected.registration(d).is_some_and(|r| {
                        if here {
                            lock(&self.state).relay.url.as_ref() == Some(&r.url)
                        } else {
                            self.relay.confirmed(&r.name)
                        }
                    });
                if ready {
                    status.ready.push(id.clone());
                }
                if here {
                    status.registered = ready;
                }
                if !away
                    && !host
                    && (if here {
                        self.relay_base().is_none()
                    } else {
                        !self.member_reach(&d.subject.key).iter().any(|raw| {
                            client::relay_desk_id(raw).is_none()
                                && base_ok(raw, self.loopback_here())
                                && url::Url::parse(raw).is_ok_and(|url| url.domain().is_some())
                        })
                    })
                {
                    status.affected.push(id.clone());
                }
            }
        }
        (selected.host.map(|o| o.desk_id), status)
    }

    pub(super) fn space_hosting(&self) -> bool {
        self.relay_choice().host.is_some_and(|o| {
            o.desk_id == self.status_desktop_id() && self.relay_base().as_ref() == Some(&o.base)
        })
    }

    pub(super) fn successor(
        &self,
        peer: &str,
        root: Option<&str>,
        prior: Option<&str>,
    ) -> Option<crate::contract::SpaceMemberRecord> {
        let (_, m, _) = self.membership()?;
        if root != Some(m.root()) || !m.desks.iter().any(|d| d.subject.key == peer) {
            return None;
        }
        let selected = self.relay_choice();
        let previous = selected.host?.previous?;
        if Some(previous.as_str()) != prior {
            return None;
        }
        let id = selected.revision?;
        m.records()
            .into_iter()
            .find(|r| r.subject.id == list::RELAY && list::record_id(r).as_ref() == Some(&id))
    }

    pub(super) fn current_registration(&self, reg: &Registration) -> bool {
        lock(&self.state).relay.revision.as_ref() == Some(&reg.revision)
    }

    /// HTTP route eligibility is cheap. Authorisation remains inside Noise.
    pub(super) fn forwarding(&self) -> bool {
        let s = lock(&self.state);
        s.relay.hosting
            || s.relay
                .drain
                .as_ref()
                .is_some_and(|d| d.host && !d.cancel.is_cancelled())
    }

    /// Only a callback for an existing registration is admitted while draining.
    pub(super) fn callback_registrar(self: &Arc<Self>, name: &str, public: &[u8]) -> Option<Phone> {
        if let Some(phone) = self.registrar(name, public) {
            return Some(phone);
        }
        if !self.relay.confirmed(name) {
            return None;
        }
        let (_, m, _) = self.membership()?;
        let desk = m
            .desks
            .iter()
            .find(|d| d.subject.key == URL_SAFE_NO_PAD.encode(public))?;
        let state = lock(&self.state);
        let drain = state.relay.drain.as_ref()?;
        if !drain.host
            || drain.cancel.is_cancelled()
            || name != registration_name(&drain.revision, desk)
        {
            return None;
        }
        Some(Phone {
            remote: self.clone(),
            id: name.into(),
            role: DeviceRole::Relay,
            kind: None,
            work_owner: None,
            member: None,
            cancel: drain.cancel.child_token(),
        })
    }

    pub(super) fn registrar(self: &Arc<Self>, name: &str, public: &[u8]) -> Option<Phone> {
        let (_, m, me) = self.membership()?;
        let c = self.relay_choice();
        let host = c.host.as_ref()?;
        if host.key != me || self.relay_base().as_ref() != Some(&host.base) {
            return None;
        }
        let key = URL_SAFE_NO_PAD.encode(public);
        let member = m.desks.iter().find(|d| d.subject.key == key)?;
        if c.registration(member)?.name != name {
            return None;
        }
        let live = lock(&self.state);
        if live.cancel.is_cancelled() || live.relay.revision != c.revision {
            return None;
        }
        Some(Phone {
            remote: self.clone(),
            id: name.into(),
            role: DeviceRole::Relay,
            kind: None,
            work_owner: None,
            member: None,
            cancel: live.relay.cancel.as_ref()?.child_token(),
        })
    }

    /// Even a clear is authoritative. Never fall through to a cached URL.
    pub(super) fn member_route(&self, key: &str) -> Option<Option<String>> {
        let (_, m, _) = self.membership()?;
        let selected = self.relay_choice();
        selected.revision.as_ref()?;
        let member = m.desks.iter().find(|d| d.subject.key == key)?;
        Some(
            if let Some(o) = &selected.host
                && member.admission == o.admission
            {
                Some(o.base.clone())
            } else {
                selected.registration(member).map(|r| r.url)
            },
        )
    }

    pub(super) fn refresh_space_relay(self: &Arc<Self>, removed: bool) {
        let selected = self.relay_choice();
        // Member removal already ends its own links. No Space registration
        // exists to revoke on desks using independent standalone pairings.
        if selected.revision.is_none() && lock(&self.state).relay.revision.is_none() {
            return;
        }
        let hosting = self.space_hosting();
        let changed = {
            let mut s = lock(&self.state);
            let changed = s.relay.revision != selected.revision
                || s.relay.hosting != hosting
                || s.relay.choice != selected.host.as_ref().map(|o| o.desk_id.clone());
            if changed {
                s.link_route.cancel();
                s.link_route = CancellationToken::new();
            }
            changed
        };
        if changed || removed {
            self.replace_standing(!removed);
        }
        if lock(&self.state)
            .relay
            .drain
            .as_ref()
            .is_some_and(|d| d.host && !d.cancel.is_cancelled())
        {
            return;
        }
        self.relay.keep_space_registrations(if hosting {
            self.membership()
                .map(|(_, m, _)| {
                    m.desks
                        .iter()
                        .filter_map(|d| selected.registration(d).map(|r| r.name))
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        });
    }

    pub(super) fn registration(&self, selected: &Choice) -> Option<Registration> {
        let (_, m, key) = self.membership()?;
        selected.registration(m.trusts(&key)?)
    }
}

impl Remote {
    /// Sent only inside the one-use Space QR's sealed reply. A listing or
    /// hello is never an enrollment. The phone pins this before first sync.
    pub(super) fn enrollment_pin(&self, space: &str, key: &str) -> Option<serde_json::Value> {
        let (here, members, me) = self.membership()?;
        if here.id != space
            || self.served.is_some()
            || members.trusts(&me)?.kind != SpaceMemberKind::Desktop
            || members.trusts(key)?.kind != SpaceMemberKind::Phone
        {
            return None;
        }
        let snapshot = self.current_snapshot();
        let policy = choice_with_snapshot(&members, snapshot.as_ref(), self.loopback_here());
        let seq = next_relay_seq(&members, snapshot.as_ref())
            .unwrap_or(1)
            .saturating_sub(1);
        Some(serde_json::json!({
            "root":members.root(),
            "revision":policy.revision.as_deref().unwrap_or_else(||members.root()),
            "seq":seq,"disabled":policy.host.is_none()
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::base_ok;
    #[test]
    fn only_public_https_bases_can_be_offered() {
        for bad in [
            "http://plain.example",
            "https://127.0.0.1",
            "https://studio.local",
            "https://172.16.1.4",
            "https://[::1]",
            "https://[fd00::2]",
            "https://169.254.0.1",
            "https://100.71.12.4",
            "https://me@host.example",
            "https://desk.example/relay/another",
            "https://desk.example/%2e",
            "https://host.example#x",
            "https://desk.example/path?key=x",
        ] {
            assert!(!base_ok(bad, false), "{bad}");
        }
        assert!(base_ok("https://relay.example/door", false));
    }
}
