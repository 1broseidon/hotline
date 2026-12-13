//! A member desk's invitation for a phone its desktop owner already paired.
//! It spends a normal sealed phone window, never the one open in Settings.
use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::{agreement, rand::SystemRandom};

const DEVICES_MAX: usize = 16;

pub(super) struct Admission {
    pub(super) window: v2::Window,
    desk_id: String,
    public_key: String,
    url: String,
    // Disabling either a served or a desktop listener ends every invitation.
    listener: CancellationToken,
}

impl Admission {
    pub(super) fn live(&self, at: i64) -> bool {
        self.window.expires_at > at && !self.listener.is_cancelled()
    }

    /// The key comes from Noise, never from a field in the claim. A manual
    /// pairing or a revoke since issue wins under the same grant lock.
    pub(super) fn check(&self, saved: &Saved, key: &str) -> Result<(), String> {
        if self.public_key != key || !saved.can_admit(&self.desk_id, key) {
            return Err("Pairing is closed.".into());
        }
        Ok(())
    }
}

impl Live {
    /// A claim and a failed reply must spend and restore only their own window.
    pub(super) fn window_mut(&mut self, id: &str) -> Option<&mut v2::Window> {
        self.sealed_pairing
            .iter_mut()
            .chain(self.space_admissions.iter_mut().map(|a| &mut a.window))
            .find(|window| window.id == id)
    }
}

impl Saved {
    /// Inert bearer records stay revocable but do not block sealed pairing.
    pub(super) fn device_limit_reached(&self) -> bool {
        self.all_grants()
            .filter(|grant| grant.device.public_key.is_some())
            .count()
            + self.unconfirmed.len()
            >= DEVICES_MAX
    }

    fn can_admit(&self, desk_id: &str, key: &str) -> bool {
        desk_id != "local"
            && desk_id == self.desktop_id
            && crate::linked::valid_desk_id(desk_id)
            && !self.space_phone_revoked.contains(key)
            && !self
                .all_grants()
                .chain(self.unconfirmed.iter().map(|(g, _)| g))
                .any(|grant| grant.device.public_key.as_deref() == Some(key))
    }
}

/// Reject aliases (X25519 masks the high bit and reduces modulo 2^255 - 19)
/// and low-order inputs for which agreement wouldn't prove key possession.
fn phone_key(encoded: &str) -> Result<[u8; 32], String> {
    let invalid = "Invalid phone key.";
    if encoded.len() != 43 {
        return Err(invalid.into());
    }
    let key: [u8; 32] = URL_SAFE_NO_PAD
        .decode(encoded)
        .map_err(|_| invalid)?
        .try_into()
        .map_err(|_| invalid)?;
    if key[31] > 0x7f || (key[31] == 0x7f && key[1..31] == [0xff; 30] && key[0] >= 0xed) {
        return Err(invalid.into());
    }
    let probe = agreement::EphemeralPrivateKey::generate(&agreement::X25519, &SystemRandom::new())
        .map_err(|_| invalid)?;
    let peer = agreement::UnparsedPublicKey::new(&agreement::X25519, key);
    agreement::agree_ephemeral(probe, &peer, |_| ()).map_err(|_| invalid)?;
    Ok(key)
}

impl Remote {
    /// Only a paired desktop owner can ask. A lost reply may be fetched
    /// again, but cannot rotate a live secret or extend its expiry.
    pub(crate) fn space_admission(
        &self,
        id: &str,
        desk_id: &str,
        public_key: &str,
    ) -> Result<String, String> {
        let log = &self.agents()?.log;
        let key = phone_key(public_key)?;
        let (_, public) = self.noise_keys()?;
        let mut s = lock(&self.state);
        if key == public || s.endpoints.is_empty() || !s.saved.can_admit(desk_id, public_key) {
            return Err("This phone cannot be added automatically.".into());
        }
        if s.saved.device_limit_reached() {
            return Err("Device limit reached.".into());
        }
        let _membership = crate::spaces::hold_membership(log, id)?;
        let at = now();
        s.space_admissions.retain(|a| a.live(at));
        if let Some(a) = s
            .space_admissions
            .iter()
            .find(|a| a.public_key == public_key)
        {
            if a.desk_id == desk_id
                && a.window.result.is_none()
                && a.window
                    .space_phone
                    .as_ref()
                    .is_some_and(|scope| scope.id == id)
            {
                return Ok(a.url.clone());
            }
            return Err("This phone already has an invitation.".into());
        }
        if s.space_admissions.len() >= DEVICES_MAX {
            return Err("Too many phone invitations. Try again in a moment.".into());
        }
        let scope = v2::SpacePhone {
            id: id.into(),
            members: Vec::new(),
            root: false,
        };
        let (window, payload, url) = self.invitation(
            &s,
            public,
            DeviceRole::Owner,
            Some(PairKind::Phone),
            Some(Arc::new(scope)),
        )?;
        if !v2::phone_url_matches(&url, &payload.desk_key) {
            return Err("Check the addresses for this desk.".into());
        }
        let listener = s.cancel.clone();
        s.space_admissions.push(Admission {
            window,
            desk_id: desk_id.into(),
            public_key: public_key.into(),
            url: url.clone(),
            listener,
        });
        Ok(url)
    }
}
