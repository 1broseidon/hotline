//! Remote: the paired devices and the desk's status, a pairing invitation and
//! its link, and the relay a desk stands in on.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use ts_rs::TS;

use super::DeviceRole;

/// A desk's Space. The display name is not an identity or a grant.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "contract.ts")]
pub struct Space {
    pub id: String,
    pub name: String,
}

/// What one Space member record says: a desk or a device is in the Space, a
/// member is removed from it, or a setting of the Space changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum SpaceMemberType {
    Desk,
    Device,
    Remove,
    Setting,
}

/// What kind of computer a Space member is, as its record says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum SpaceMemberKind {
    Desktop,
    Server,
    Phone,
}

/// Who or what a Space member record is about. Only `id` and `key` are in
/// every record; a field left out is absent on the wire, never null, so the
/// record reads back as the bytes that were signed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct SpaceMemberSubject {
    pub id: String,
    /// Its Noise static public key, base64url.
    pub key: String,
    /// Its Ed25519 public key, base64url: what its own records are signed
    /// with. Desks only; a device signs nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub sign_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub name: Option<String>,
    /// Where it can be dialled: its addresses and its relay. Hints, never
    /// identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reach: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub kind: Option<SpaceMemberKind>,
}

/// One signed entry of a Space's member list, kept on every desk of the
/// Space as a room-stream event of kind `space_member` and passed between
/// desks whole (`federation.members`). `sig` is the signer desk's Ed25519
/// signature over the record's canonical JSON without `sig`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct SpaceMemberRecord {
    /// The record format's version: 1.
    pub v: u32,
    /// The Space's id.
    pub space: String,
    /// `type` on the wire: on the room stream `kind` is the event's.
    #[serde(rename = "type")]
    pub record_type: SpaceMemberType,
    pub subject: SpaceMemberSubject,
    /// The id of the desk that signed it.
    pub signer: String,
    /// The signer's own count of its records. Reserved: always written, and
    /// read as 0 when a record says none.
    #[serde(default)]
    pub seq: u64,
    /// When it was signed, in milliseconds.
    pub ts: i64,
    /// Reserved for what a later record needs to say: an open object,
    /// always written and signed with the rest.
    #[serde(default)]
    #[ts(type = "Record<string, unknown>")]
    pub ext: Map<String, Value>,
    pub sig: String,
}

/// How a desk of the Space stands, as this desk sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub enum SpaceDeskState {
    InSpace,
    Offline,
    NeedsUpdate,
}

/// One desk of the Space, for `spaces.members`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct SpaceDesk {
    pub desk_id: String,
    pub name: String,
    /// Its Noise static public key, base64url.
    pub key: String,
    pub state: SpaceDeskState,
    /// `self` on the wire: this row is the desk that answered.
    #[serde(rename = "self")]
    pub is_self: bool,
    /// A desktop or a server, as its admission says. Absent from a desk
    /// before 0.53.0-beta.4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub kind: Option<SpaceMemberKind>,
}

/// One device of the Space, for `spaces.members`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct SpaceDevice {
    pub id: String,
    pub key: String,
    pub name: String,
    pub kind: SpaceMemberKind,
}

/// One line of the Space's history, for `spaces.members`: a record without
/// its proof.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct SpaceLogEntry {
    /// The record's id: what a removal is named by, and what an admission's
    /// `ext.after` lists.
    pub id: String,
    pub ts: i64,
    pub signer: String,
    #[serde(rename = "type")]
    pub record_type: SpaceMemberType,
    /// A removal's subject carries the name its admission gave it.
    pub subject: SpaceMemberSubject,
    /// A setting's value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub on: Option<bool>,
}

/// A Space's member list as a window or a phone reads it: the desks and
/// devices in it now, what changed and who signed it, and whether its desks'
/// teammates may reach each other.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct SpaceMembers {
    pub space: Space,
    pub desks: Vec<SpaceDesk>,
    pub devices: Vec<SpaceDevice>,
    pub log: Vec<SpaceLogEntry>,
    pub comms: bool,
}

/// What `spaces.members` answers: the summary, and beside it the signed
/// records it was folded from, so a phone can check them itself.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct SpaceMembersAnswer {
    /// Retired identities whose removal is not fully represented in the
    /// bounded history. These can only take access away.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub retired: Option<Vec<SpaceRetired>>,
    #[serde(flatten)]
    pub members: SpaceMembers,
    pub records: Vec<SpaceMemberRecord>,
}

/// A former member's identity, never an admission or a route.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct SpaceRetired {
    pub id: String,
    pub key: String,
    pub kind: SpaceMemberKind,
}

/// A desk or a device a removal or a conversion names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct SpaceMemberNamed {
    pub id: String,
    pub name: String,
    pub kind: SpaceMemberKind,
}

/// What `spaces.remove` with `dryRun` answers: who else would leave the
/// Space with the member removed, and who of those it added would stay.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct SpaceRemoval {
    pub falls: Vec<SpaceMemberNamed>,
    pub keeps: Vec<SpaceMemberNamed>,
}

/// A linked desk this computer also operates, which `spaces.convert` would
/// make a member of the Space.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct SpaceConvertible {
    pub desk_id: String,
    pub name: String,
    pub kind: SpaceMemberKind,
}

/// What `spaces.convert` with `dryRun` answers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct SpaceConversion {
    /// Return this as `expected` to confirm exactly these desks and grants.
    pub preview: String,
    pub desks: Vec<SpaceConvertible>,
    /// A linked desk that is in the Space's member list already, while this
    /// desk has none: the Space was brought together there, so this desk
    /// converts nothing and is added from that desk. `desks` is empty then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub add_from: Option<String>,
}

/// What `spaces.convert_proof` answers: the Space this desk is in, as it
/// stores it, the root it has pinned for it if any, itself as its admission
/// must name it, and its signature (`sig`, under `signKey`) over the Space
/// id, its own Noise key and the Noise key its link with the asking desk
/// trusts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct SpaceJoinOffer {
    pub space: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub root: Option<String>,
    pub subject: SpaceMemberSubject,
    pub sign_key: String,
    pub sig: String,
}

/// What `spaces.tie` answers: the key this desk's own window operates the
/// asking desk under, when it is paired with it, so that desk can end that
/// pairing with this desk's membership.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct SpaceTie {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub window_key: Option<String>,
}

/// What an invitation is for, as the person chose when they made it on the
/// desk: a phone, a desktop that operates the desk, or another desk to link
/// with (ADR 0003). The desk keeps the kind its own window chose, never one
/// a claiming device says: it is a label the person set, not proof of
/// hardware.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "contract.ts")]
pub enum PairKind {
    Phone,
    Desktop,
    Desk,
}

#[derive(Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct RemoteDevice {
    pub id: String,
    pub name: String,
    pub paired_at: i64,
    #[serde(default)]
    pub role: DeviceRole,
    /// The kind of the invitation this grant was made from: a phone or a
    /// desktop. Absent on every grant made before kinds (0.53), and never
    /// guessed: such a grant is not a desktop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub kind: Option<PairKind>,
    // Older bearer grants remain visible for revocation, but only a public
    // key can authorize a sealed connection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub public_key: Option<String>,
    /// Set only on the grant a phone's own `remote.devices` came in on, so it
    /// can name itself and warn before revoking itself. Never saved true:
    /// the flag is put on a copy as the list is answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub current: Option<bool>,
}

#[derive(Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct RemoteStatus {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub space_route: Option<bool>,
    pub enabled: bool,
    pub host: String,
    pub endpoint: Option<String>,
    pub endpoints: Vec<String>,
    pub addresses: Vec<String>,
    pub devices: Vec<RemoteDevice>,
    pub error: Option<String>,
    /// The paired desk carrying visitors to this one, when one is chosen.
    pub relay: Option<RemoteRelay>,
    /// The person's own public address for this desk, kept whether or not
    /// Remote is on, and advertised to phones after this computer's own.
    pub public_url: Option<String>,
}

/// What the desk shows about the relay it stands in on.
#[derive(Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct RemoteRelay {
    /// The paired desk carrying this one's visitors.
    pub desk_id: String,
    pub name: String,
    /// Teammate links can only enter through this relay, never dial out.
    pub links_relay_only: bool,
    /// Where a visitor reaches this desk, once the relay has said.
    pub url: Option<String>,
    pub error: Option<String>,
}

/// A server this computer pairs with only to stand in on its relay (ADR
/// 0006). It is not a desk: its grant opens no wire, so it has no bridge and
/// is never in `desks.json`, where an older window would list it and dial
/// its `/v2`. The shell keeps these in `relays.json` beside that file.
#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct PairedRelay {
    pub desk_id: String,
    pub name: String,
    pub url: String,
    pub desk_key: String,
    /// The person's public address for the server, tried after its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub public: Option<String>,
}

#[derive(Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct SealedPairing {
    pub payload: PairingPayload,
    pub link: String,
    pub id: String,
    pub url: String,
    pub qr_svg: String,
    pub expires_at: i64,
}

/// The link and SSH formats carry the same short-lived capability as the QR.
#[derive(Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct PairingPayload {
    pub version: u8,
    pub url: String,
    pub desk_key: String,
    pub secret: String,
    pub role: DeviceRole,
    pub expires_at: i64,
    pub name: String,
    /// The desk's address on its relay, when it stands in on one: the same
    /// desk and key, reached through a desk that carries sealed records.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub relay: Option<String>,
    /// The person's public address for the desk, tried after `url` and
    /// before the relay when the device is not on the desk's own network.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub public: Option<String>,
    /// What the invitation is for. Absent, as from a desk before kinds, it
    /// is a phone's, and a desktop claims it as it always has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub kind: Option<PairKind>,
    /// The generation of the desk that made it (task-606, version floor):
    /// 53 from 0.53 on, absent from any desk before. A window on 0.53 does
    /// not claim an invitation from a desk under its floor, so the
    /// invitation is not spent; the desk's sealed hello says it again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub generation: Option<u32>,
}

/// A desktop or desk invitation once it is claimed: who claimed it and the
/// code both computers show. Until the desk that made the invitation says
/// yes (`remote.confirm`), what the claim made opens nothing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct PairingClaim {
    pub name: String,
    pub kind: PairKind,
    /// Six digits from the claim's sealed handshake, the same on both. Never
    /// said for a claim from a desk that found this one on the network
    /// (`found`): the person types the code that desk shows instead, so no
    /// window and no seat can read it off this desk.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub code: Option<String>,
    /// The claim came from a desk that found this desk's invitation on the
    /// network (task-606, discovery): `remote.confirm`'s yes needs `code`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(as = "Option<bool>", optional)]
    pub found: bool,
}

/// A desk heard on this computer's network offering a link (task-606,
/// discovery), as `desks.discover` answers it and `desks.link_found` takes
/// it back. Anything on the network can say anything, so the desk checks a
/// row again when the window hands it back, as it would a pasted link.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export, export_to = "contract.ts")]
pub struct FoundDesk {
    /// What it calls itself, as plain text of at most 40 characters.
    pub name: String,
    /// Its Noise public key, base64url: what the claim is sealed to.
    pub key: String,
    /// Its commitment to the nonce its answer reveals, base64url.
    pub commit: String,
    /// At most two `https://<address>:<port>` of its own listener, each on
    /// a private network this computer is on.
    pub at: Vec<String>,
    /// The generation it said, at or above the floor.
    pub generation: u32,
}

/// One look for desks on the network (`desks.discover`): what it has heard
/// so far, and whether it still listens.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct DeskDiscovery {
    pub id: String,
    pub desks: Vec<FoundDesk>,
    pub listening: bool,
}

/// The code shown by the claiming window and the exact local claim it settles.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct FoundInvitation {
    pub desk_id: String,
    pub key: String,
    pub claim_id: String,
    pub name: String,
    pub code: String,
}

/// A link this desk claimed from a found desk, while it waits on the person
/// here (`desks.link_settle`): whether that desk took the code.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct FoundLink {
    pub taken: bool,
}

/// What `desks.link_with` made: the other desk, and the code both desks
/// show until that desk confirms.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, export_to = "contract.ts")]
pub struct LinkInvited {
    pub desk_id: String,
    pub name: String,
    pub code: String,
}

impl PairingPayload {
    pub fn link(&self) -> Result<String, String> {
        Ok(format!(
            "hotline://pair?p={}",
            URL_SAFE_NO_PAD.encode(serde_json::to_vec(self).map_err(|error| error.to_string())?)
        ))
    }

    pub fn from_link(link: &str) -> Result<Self, String> {
        let url = url::Url::parse(link).map_err(|_| "Invalid pairing link.")?;
        if url.scheme() != "hotline" || url.host_str() != Some("pair") {
            return Err("Invalid pairing link.".into());
        }
        let encoded = url
            .query_pairs()
            .find(|(key, _)| key == "p")
            .ok_or("This pairing link has no payload.")?
            .1;
        if encoded.len() > 16384 {
            return Err("Pairing link is too large.".into());
        }
        let bytes = URL_SAFE_NO_PAD
            .decode(encoded.as_bytes())
            .map_err(|_| "Invalid pairing payload.")?;
        serde_json::from_slice(&bytes).map_err(|_| "Invalid pairing payload.".into())
    }
}
