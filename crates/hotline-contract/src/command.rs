//! `Command`: everything a client may ask the room.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use ts_rs::TS;

use super::*;

/// The two Space IDs as shown to the owner of the initiating desk. Null
/// explicitly means ungrouped; omitting either side is not consent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "contract.ts")]
pub struct LinkSpaces {
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub local: Option<String>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub peer: Option<String>,
}

/// A short-lived invitation from an owned desk, only carried inside a sealed reply.
#[derive(Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export, export_to = "contract.ts")]
pub struct SpacePhoneMember {
    pub desk_id: String,
    pub url: String,
}

impl std::fmt::Debug for SpacePhoneMember {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SpacePhoneMember(..)")
    }
}

/// Everything a client may ask the room to do or to answer.
///
/// One enum, so the window's whole API is generated from it and a command the
/// core does not know is a parse failure rather than a silent no-op. The names
/// are `noun.verb` and the frame is `{id, cmd, params}` — the tag and the
/// content of this enum, with the id beside them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TS)]
#[serde(
    tag = "cmd",
    content = "params",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
#[ts(export, export_to = "contract.ts", optional_fields)]
pub enum Command {
    #[serde(rename = "voice.status")]
    VoiceStatus {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_mode: Option<VoiceInputMode>,
    },
    #[serde(rename = "voice.call_start")]
    VoiceCallStart {
        call_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread: Option<ThreadId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        persona_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stream_audio: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_mode: Option<VoiceInputMode>,
        /// Omitted: use Settings. `front` requires a live model; `pipeline`
        /// is the person's explicit choice of Turn by turn for this call. A
        /// failed live call never changes mode.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<VoiceCallMode>,
        /// The rate of the microphone audio a front call will send:
        /// 16000 or 24000. Omitted, the front's own rate.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_rate: Option<u32>,
        /// Turn by turn: the desk decides where the person's turns end, and
        /// the client sends what it hears with `voice.listen` (audio) or
        /// `voice.partial` (its own words) instead of finished turns. The
        /// answer's `endpoint` says whether the desk took it; an older desk
        /// ignores this and the client ends turns itself, as before.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        endpoint: Option<bool>,
        /// The language the person speaks, as a BCP 47 tag ("en-US"): on a
        /// call the desk ends turns on, only English words are judged
        /// finished early. Omitted, the desk judges by the words themselves.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        locale: Option<String>,
    },
    /// One finalized on-device transcript; partial recognition is never submitted.
    #[serde(rename = "voice.text")]
    VoiceText {
        call_id: String,
        seq: u32,
        text: String,
        /// How long the client waited after the person stopped speaking
        /// before it ended the turn, in milliseconds: diagnostics for the
        /// desk's turn timing line. Older clients omit it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        silence_ms: Option<u32>,
    },
    /// Negotiated PCM16 little-endian mono, 16 kHz. Empty final commits.
    #[serde(rename = "voice.audio")]
    VoiceAudio {
        call_id: String,
        seq: u32,
        index: u32,
        data: String,
        r#final: bool,
        /// On the final chunk: how long the client waited after the person
        /// stopped speaking before it ended the turn, in milliseconds, for
        /// the desk's turn timing line. Older clients omit it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        silence_ms: Option<u32>,
    },
    /// A call the desk ends turns on (`endpoint`), hearing audio: the
    /// microphone, all of it while the call listens, as PCM16 mono at 16 kHz
    /// in pieces of at most 32 KiB, `index` rising by one per piece from 0.
    /// The desk says where turns start and end (`endpoint` events). A piece
    /// sent while the call is not listening is not heard.
    #[serde(rename = "voice.listen")]
    VoiceListen {
        call_id: String,
        index: u32,
        data: String,
    },
    /// A call the desk ends turns on (`endpoint`), with the client's own
    /// recognizer: the draft of turn `seq` so far, whole, and whether the
    /// person's voice is on by the client's meter. Sent whenever either
    /// changes. `at` is now and `voiceAt` when the voice last changed (when
    /// it began if `speaking`, else when it was last heard), both in
    /// milliseconds on one monotonic clock of the client's. `locale` is the
    /// language the recognizer hears in: only English gets the shorter pause
    /// after words that sound finished. The desk commits the turn with the
    /// latest draft; the client sends no `voice.text`.
    #[serde(rename = "voice.partial")]
    VoicePartial {
        call_id: String,
        seq: u32,
        text: String,
        speaking: bool,
        at: u64,
        voice_at: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        locale: Option<String>,
    },
    /// Front call: microphone PCM16 mono at the negotiated input rate, at most
    /// 32 KiB, sequence increasing. A desk that is behind refuses the frame;
    /// drop it rather than queue it.
    #[serde(rename = "voice.front_audio")]
    VoiceFrontAudio {
        call_id: String,
        seq: u32,
        data: String,
    },
    /// Front call: the person spoke over the front. `playedMs` is how much of
    /// the front's current reply the speaker had played, which is all the
    /// front keeps of it.
    #[serde(rename = "voice.front_barge")]
    VoiceFrontBarge { call_id: String, played_ms: u32 },
    #[serde(rename = "voice.utterance")]
    VoiceUtterance {
        call_id: String,
        seq: u32,
        mime_type: String,
        data: String,
        duration_ms: u32,
        /// How long the client waited after the person stopped speaking
        /// before it ended the turn, in milliseconds: diagnostics for the
        /// desk's turn timing line. Older clients omit it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        silence_ms: Option<u32>,
    },
    /// A Turn by turn caller's own capture has the floor before a finalized
    /// clip or text arrives.
    #[serde(rename = "voice.input_state")]
    VoiceInputState { call_id: String, speaking: bool },
    /// The person cut the call's speech off. `played` says where playback
    /// stood, so the next turn is told what was heard; older clients omit it.
    #[serde(rename = "voice.interrupt")]
    VoiceInterrupt {
        call_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        played: Option<VoicePlayed>,
    },
    /// `played`, on a hold, as on `voice.interrupt`.
    #[serde(rename = "voice.hold")]
    VoiceHold {
        call_id: String,
        hold: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        played: Option<VoicePlayed>,
    },
    /// `played`, on a hang-up, as on `voice.interrupt`.
    #[serde(rename = "voice.call_end")]
    VoiceCallEnd {
        call_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        played: Option<VoicePlayed>,
    },
    /// The desk's own speech models and where each stands. Owner only, like
    /// the rest of `voice.*`; a download in progress is polled here.
    #[serde(rename = "voice.models")]
    VoiceModels {},
    /// Starts downloading a model. The download is checked against the hash
    /// Hotline pins for it before anything of it is unpacked.
    #[serde(rename = "voice.model_install")]
    VoiceModelInstall { model_id: String },
    #[serde(rename = "voice.model_cancel")]
    VoiceModelCancel { model_id: String },
    #[serde(rename = "voice.model_remove")]
    VoiceModelRemove { model_id: String },
    /// One clip heard by the desk's own model, outside any call: a 16 kHz
    /// mono PCM16 WAV or AAC in MP4, at most two minutes.
    #[serde(rename = "voice.transcribe")]
    VoiceTranscribe { mime_type: String, data: String },
    /// Listener and pairing controls require an owner or the local desk.
    #[serde(rename = "remote.status")]
    RemoteStatus {},
    #[serde(rename = "remote.configure")]
    RemoteConfigure { enabled: bool, host: String },
    #[serde(rename = "remote.devices")]
    RemoteDevices {},
    #[serde(rename = "remote.revoke")]
    RemoteRevoke { device_id: String },
    /// Stand in on a paired desk's relay so visitors reach this desk through
    /// it, or stop with no desk named. Kept, and used whenever Remote is on.
    #[serde(rename = "remote.relay")]
    RemoteRelay {
        #[serde(default)]
        desk_id: Option<String>,
        /// Require teammate links to enter here through that relay. Omitted
        /// keeps the current policy (direct first on a new desk).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        links_relay_only: Option<bool>,
    },
    /// The servers this computer is paired with only as a relay, each with
    /// what it last said it runs. They are chosen with `remote.relay`.
    #[serde(rename = "remote.relays")]
    RemoteRelays {},
    /// Sent by a paired device to a served desk: move the caller's own owner
    /// grant to a relay grant (ADR 0006 § Migration). It names no device;
    /// the grant is the one the caller's handshake authenticated.
    #[serde(rename = "remote.become_relay")]
    RemoteBecomeRelay {},
    /// Keep the https address a tunnel or proxy gives this desk, for phones
    /// away from home, or clear it with none or a blank one.
    #[serde(rename = "remote.public_url")]
    RemotePublicUrl {
        #[serde(default)]
        url: Option<String>,
    },
    /// Start a sealed invitation, or poll/cancel its id. `kind` is what it
    /// is for, saved with the invitation here: a desktop or desk one is made
    /// only from a desk-only seat. Polled once claimed, a desktop or desk
    /// invitation answers a `PairingClaim`, a phone one the device.
    #[serde(rename = "remote.pairing")]
    RemotePairing {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<DeviceRole>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<PairKind>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default)]
        cancel: bool,
    },
    /// The person's answer to who claimed a desktop or desk invitation `id`,
    /// once both computers show the same code: yes lets the pairing or the
    /// link in, no deletes it. Desk-only. A claim from a desk that found
    /// this one on the network is let in only with `code`, the six digits
    /// that desk shows, typed here; a wrong one deletes the claim.
    #[serde(rename = "remote.confirm")]
    RemoteConfirm {
        id: String,
        yes: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        code: Option<String>,
    },
    /// Looks for desks on this computer's network offering a link (task-606,
    /// discovery). With no `id` it starts a look, replacing any other: it
    /// asks for two seconds and listens for at most two minutes. With `id`
    /// it answers what that look heard; with `stop` too it ends it. The
    /// look also ends when the socket that started it closes. The local
    /// desk's own window only, on a desktop app.
    #[serde(rename = "desks.discover")]
    DesksDiscover {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        #[ts(as = "Option<bool>", optional)]
        stop: bool,
    },
    /// Claims a link with `desk`, a row `desks.discover` answered, checked
    /// again here. Answers a `FoundInvitation` whose code the person types on
    /// that desk; nothing opens until `desks.link_settle` says yes. The
    /// local desk's own window only.
    #[serde(rename = "desks.link_found")]
    DesksLinkFound { desk: FoundDesk },
    /// A link claimed from a found desk: with no `yes`, whether that desk
    /// took the code (a `FoundLink`); yes once it has, to open the link; no
    /// to delete it. The local desk's own window only.
    #[serde(rename = "desks.link_settle")]
    DesksLinkSettle {
        desk_id: String,
        key: String,
        claim_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        yes: Option<bool>,
    },
    /// This desk's Space, or null for a private, ungrouped desk.
    #[serde(rename = "spaces.status")]
    SpacesStatus {},
    #[serde(rename = "spaces.move")]
    SpacesMove { action: MoveAction },
    #[serde(rename = "spaces.setup")]
    SpacesSetup {
        #[serde(default)]
        #[ts(optional)]
        name: Option<String>,
        #[serde(default)]
        #[ts(optional)]
        ack: Option<String>,
    },
    #[serde(rename = "spaces.releaseStarter")]
    SpacesReleaseStarter { id: String, key: String },
    /// Name the Space on this desk. Naming a private desk starts a new Space.
    #[serde(rename = "spaces.rename")]
    SpacesRename { name: String },
    /// Leave the named Space. In a Space with a member list this desk signs
    /// its own removal, tells the members it reaches, and ends its links
    /// and every grant the Space gave; a Space without one is left only
    /// after removing every team link.
    #[serde(rename = "spaces.leave")]
    SpacesLeave { id: String },
    #[serde(rename = "spaces.pair_phone")]
    SpacesPairPhone {
        id: String,
        desk_id: String,
        members: Vec<SpacePhoneMember>,
    },
    /// Only a phone paired to this Space. Identity comes from the socket.
    #[serde(rename = "spaces.sync_phone")]
    SpacesSyncPhone {},
    /// A desktop owner requests one key-bound admission, never a delegation.
    #[serde(rename = "spaces.admit_phone")]
    SpacesAdmitPhone {
        id: String,
        desk_id: String,
        public_key: String,
    },
    /// The Space's member list, as a `SpaceMembersAnswer`: the desks and
    /// devices in it, its history, and the signed records behind them; null
    /// on a desk with no member list. The desk's own seat, a desktop or a
    /// phone owner.
    #[serde(rename = "spaces.members")]
    SpacesMembers {},
    /// A completed Home move for one conversation, confirmed on both desks.
    #[serde(rename = "spaces.chatMove")]
    SpacesChatMove { persona_id: String },
    /// Removes a desk or a device from the Space, by its id. `compromised`
    /// keeps nothing it added: those leave with it. With `dryRun` nothing
    /// is removed and the answer is a `SpaceRemoval`. The desk's own seat
    /// or a desktop owner, on a desktop of the Space.
    #[serde(rename = "spaces.remove")]
    SpacesRemove {
        id: String,
        /// Match the selected key as well. An id alone must be unique.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        key: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        #[ts(as = "Option<bool>", optional)]
        compromised: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        #[ts(as = "Option<bool>", optional)]
        dry_run: bool,
    },
    /// Turns communications between the Space's desks on or off. The desk's
    /// own seat or a desktop owner.
    #[serde(rename = "spaces.set_comms")]
    SpacesSetComms { on: bool },
    /// Makes members of the desks this desktop is both linked with and
    /// operates, after the person said so once here. With `dryRun` nothing
    /// changes and the answer is a `SpaceConversion`. The desk's own seat
    /// only, on a desktop.
    #[serde(rename = "spaces.convert")]
    SpacesConvert {
        /// The preview the person confirmed, required when applying.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        expected: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        #[ts(as = "Option<bool>", optional)]
        dry_run: bool,
    },
    /// The first step of a conversion, sent by the converting desktop over
    /// its own pairing with this desk: this desk's word, as a
    /// `SpaceJoinOffer`, that it joins its Space's member list through the
    /// linked desk `deskId`. Nothing changes. A desktop's pairing only.
    #[serde(rename = "spaces.convert_proof")]
    SpacesConvertProof { desk_id: String },
    /// The second step: with `root` and `records`, this desk joins the list
    /// its admission is in; then the pairing the command came in on is tied
    /// to the member desk `deskId`, and ends with its membership. Answers a
    /// `SpaceTie`. A desktop's pairing only.
    #[serde(rename = "spaces.tie")]
    SpacesTie {
        desk_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        root: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        records: Option<Vec<SpaceMemberRecord>>,
    },
    /// The desks this one is linked with (ADR 0003): how each link is doing
    /// and that desk's teammates. Owner or local desk only.
    #[serde(rename = "desks.links")]
    DesksLinks {},
    /// Links this desk with a desk it is paired with, so their teammates can
    /// see and message each other. The other desk records the link over this
    /// computer's owner seat there, and this one dials it from then on.
    #[serde(rename = "desks.link")]
    DesksLink {
        key: String,
        desk_id: String,
        expected: LinkSpaces,
    },
    /// Links this desk with the desk that made `link`, a desk invitation
    /// (`remote.pairing` with kind `desk`), with no owner seat on either:
    /// each keeps a link record and nothing else. Answers a `LinkInvited`;
    /// the link opens once that desk confirms the code.
    #[serde(rename = "desks.link_with")]
    DesksLinkWith { link: String },
    /// The other half of `desks.link`, asked of the desk being linked with
    /// over the linking computer's owner seat: trust `key`, that desk's own
    /// identity, for `/v2/link`. Answers this desk's id and name.
    #[serde(rename = "desks.link_accept")]
    DesksLinkAccept {
        desk_id: String,
        name: String,
        key: String,
        /// Only optional so a pre-0.53 desk can hear the update refusal.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        expected: Option<LinkSpaces>,
        /// The asking desk's generation (task-606, version floor): 53 from
        /// 0.53 on, absent from any desk before. A desk on 0.53 refuses an
        /// ask that says none, with words the older desk's person reads.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        generation: Option<u32>,
    },
    /// Ends a link on both desks: now here, and on the other desk as soon as
    /// it hears. Messages waiting for it fail with a sentence.
    /// The key seen when choosing the link is required. The empty string
    /// explicitly selects a legacy record without a pin, for local removal.
    #[serde(rename = "desks.unlink")]
    DesksUnlink { key: String, desk_id: String },
    /// Turns this desk's side of "Allow cross-desk communications" with a
    /// linked desk off or on again. Off sends that desk nothing and takes
    /// nothing from it: each item is refused at the door, their cards come
    /// down, what is held for them and every Always is kept, and what this
    /// desk had not yet delivered there closes. On again, they apply, and
    /// this desk asks the other to turn its side on too, unless `quiet`:
    /// the window that sets both sides itself asks nobody.
    #[serde(rename = "desks.take_messages")]
    DesksTakeMessages {
        key: String,
        desk_id: String,
        on: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        #[ts(as = "Option<bool>", optional)]
        quiet: bool,
    },
    /// The person's answer to a linked desk's ask to turn this side of
    /// "Allow cross-desk communications" on: Allow turns it on, Deny keeps
    /// it off and that desk is not asked again for a day. Owner or local
    /// desk seat only.
    #[serde(rename = "desks.answer_comms")]
    DesksAnswerComms {
        key: String,
        desk_id: String,
        allow: bool,
    },
    /// Names a linked desk here: the rail, the cards and every sentence on
    /// this desk say `name` for it from then on. An empty name gives it back
    /// its own, cut to a short form. Answers the link as `desks.links`
    /// lists it.
    #[serde(rename = "desks.rename")]
    DesksRename {
        key: String,
        desk_id: String,
        name: String,
    },
    /// Home moves require both a local window and a desktop owner’s
    /// authenticated connection to the destination server.
    #[serde(rename = "spaces.home")]
    SpacesHome {},
    #[serde(rename = "spaces.previewHome")]
    SpacesPreviewHome { target: HostPin },
    #[serde(rename = "spaces.allowHome")]
    SpacesAllowHome { plan: Box<HomePlan> },
    #[serde(rename = "spaces.prepareHome")]
    SpacesPrepareHome { plan: Box<HomePlan>, permit: String },
    #[serde(rename = "spaces.finishHome")]
    SpacesFinishHome {
        transfer: String,
        #[serde(default)]
        resume_background: bool,
    },
    #[serde(rename = "spaces.cancelHome")]
    SpacesCancelHome { transfer: String },
    /// A teammate's placement belongs to the desk it lives on. Sharing
    /// capacity with the Space is controlled by the desk that supplies it.
    #[serde(rename = "spaces.computers")]
    SpacesComputers {},
    #[serde(rename = "spaces.offer")]
    SpacesOffer { root: String, enabled: bool },
    /// Where one teammate's computer runs and the desks it could run on.
    #[serde(rename = "spaces.placement")]
    SpacesPlacement { persona_id: String },
    /// `pin` is a desk chosen by hand and `here` the teammate's own desk
    /// chosen by hand; neither is Automatic, which keeps a computer where
    /// it is and chooses only for one that is nowhere yet.
    #[serde(rename = "spaces.place")]
    SpacesPlace {
        root: String,
        persona_id: String,
        workload: Option<String>,
        pin: Option<HostPin>,
        #[serde(default)]
        here: bool,
        enabled: bool,
    },
    #[serde(rename = "spaces.stopHosted")]
    SpacesStopHosted { workload: String },
    #[serde(rename = "spaces.resumeHosted")]
    SpacesResumeHosted { workload: String },
    /// The desk that runs an MCP server shares it and chooses each teammate
    /// on another desk; its own window or a paired desktop, never a phone.
    #[serde(rename = "spaces.tools")]
    SpacesTools {},
    #[serde(rename = "spaces.shareTool")]
    SpacesShareTool { server: String, shared: bool },
    #[serde(rename = "spaces.grantTool")]
    SpacesGrantTool {
        tool: String,
        teammate: DeskTeammate,
    },
    #[serde(rename = "spaces.revokeTool")]
    SpacesRevokeTool { grant: String },
    /// What this computer lets teammates on other desks do, and what they
    /// did. Visible only in the local window.
    #[serde(rename = "desks.access")]
    DesksAccess {},
    /// An owner reads only the names and incarnations of archived teammates.
    /// A restore names exactly the archived record reviewed on that wire.
    #[serde(rename = "desks.archive")]
    DesksArchive {
        #[serde(default)]
        restore: Option<String>,
        #[serde(default)]
        archived_at: Option<i64>,
    },
    /// Read the desk's hosting choices or change one as a current owner.
    #[serde(rename = "desks.tags")]
    DesksTags {
        #[serde(default)]
        change: Option<DeskTagChange>,
    },
    /// "Teammates on other desks can work here": reads the setting, and
    /// sets it when `mode` is given. Answered `DeskWork`. The desk's own
    /// window, the owner's phone and a desktop of the Space; never a
    /// companion, a grant from before kinds or a link.
    #[serde(rename = "desks.work")]
    DesksWork {
        #[serde(default)]
        mode: Option<DeskMode>,
    },
    /// Answers the card a teammate's ask raised, from any of the seats
    /// that may set `desks.work`; `always` sets it to Always allow. The
    /// first answer wins: a later one is refused and changes nothing.
    #[serde(rename = "desks.answer")]
    DesksAnswer { ask: String, answer: DeskAnswer },
    /// One page of Recent activity, newest first (`DeskActivity`). The
    /// seats of `desks.work`, on a desk whose hello says `deskWork`.
    #[serde(rename = "desks.activity")]
    DesksActivity {
        #[serde(default)]
        before: Option<DeskActivityCursor>,
    },
    #[serde(rename = "desks.stop")]
    DesksStop { operation: String },
    /// Federation: a linked desk's teammates, as it publishes them. Only a
    /// linked desk's seat sends the `federation.*` commands, and they are
    /// all it may send. The first one on a channel is its hello: `features`
    /// says what of the link's traffic the sending desk takes (`asides`),
    /// and a desk older than features sends none.
    /// `comms` is the sending desk's side of "Allow cross-desk
    /// communications" (`features` has `comms`); a desk older than the switch
    /// sends none, and an older desk reading it leaves it out.
    /// `reach` is where the desk that made the link can be dialled back
    /// (`features` has `dialback`), sent only to a desk that said `dialback`
    /// itself; absent says nothing, and an empty one says nowhere.
    #[serde(rename = "federation.roster")]
    FederationRoster {
        teammates: Vec<LinkedTeammate>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[ts(as = "Option<Vec<String>>", optional)]
        features: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        comms: Option<LinkSide>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        reach: Option<LinkReach>,
    },
    /// Federation: a message for one of this desk's teammates, or the answer
    /// to one of theirs, for the exchange queue.
    #[serde(rename = "federation.deliver")]
    FederationDeliver { delivery: LinkedDelivery },
    /// One MCP JSON-RPC message inside the authenticated link. The home
    /// core binds the teammate and turn outside the tool arguments.
    #[serde(rename = "federation.mcp")]
    FederationMcp {
        teammate: String,
        target: String,
        turn: String,
        #[ts(type = "unknown")]
        request: Value,
    },
    /// Federation: the other desk ended the link.
    #[serde(rename = "federation.unlink")]
    FederationUnlink {},
    /// Federation: the other desk's person turned its side of "Allow cross
    /// desk communications" on and asks this desk's to be turned on too. It
    /// carries nothing: the asker is the desk the channel proved. The one
    /// frame a desk whose side is off still takes (`docs/security.md`,
    /// Allow cross-desk communications). Answered with a `CommsAnswer`.
    #[serde(rename = "federation.ask_comms")]
    FederationAskComms {},
    /// Federation: Space member records the sending desk holds, each whole
    /// and signed, for the receiving desk's own list. Sent only between two
    /// members of that list (`features` has `members`). `reach` is where
    /// the sending desk reaches other members, by Noise key: hints for a
    /// dial sealed to that key, never part of a record, and second to what
    /// a desk says of itself.
    #[serde(rename = "federation.members")]
    FederationMembers {
        records: Vec<SpaceMemberRecord>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        reach: Option<std::collections::BTreeMap<String, Vec<String>>>,
    },
    /// A paired phone supplies a stable operation id; retries never run twice.
    /// `replyTo` is the id of the message this one answers, as on
    /// `session.prompt`. `thread` says it in one of the teammate's work
    /// threads instead of the main conversation, with the same files and
    /// replies; absent, it is the main conversation. `aboutItem` is an inbox
    /// item the line follows up on, as on `session.prompt`; in the main
    /// conversation only.
    #[serde(rename = "mobile.prompt")]
    MobilePrompt {
        operation_id: String,
        persona_id: String,
        text: String,
        #[serde(default)]
        attachment_ids: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reply_to: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread: Option<ThreadId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        about_item: Option<String>,
    },
    #[serde(rename = "mobile.attachment")]
    MobileAttachment { upload: MobileAttachmentChunk },
    /// Operator-only server paths for remote pickers and file transfer.
    #[serde(rename = "files.browse")]
    FilesBrowse { path: String },
    #[serde(rename = "files.mkdir")]
    FilesMkdir { path: String },
    #[serde(rename = "files.download")]
    FilesDownload { path: String, offset: u64 },
    #[serde(rename = "files.upload_start")]
    FilesUploadStart(UploadDestination),
    #[serde(rename = "files.upload_chunk")]
    FilesUploadChunk {
        upload_id: String,
        offset: u64,
        data: String,
    },
    #[serde(rename = "files.upload_finish")]
    FilesUploadFinish { upload_id: String },
    #[serde(rename = "files.upload_cancel")]
    FilesUploadCancel { upload_id: String },
    /// A teammate file or a retained user image on that teammate's tape.
    /// `index` selects the original attachment position, defaulting to zero;
    /// teammate files accept only zero. The answer is a [`FileChunk`].
    #[serde(rename = "file.read")]
    FileRead {
        persona_id: String,
        event_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        index: Option<u32>,
        #[serde(default)]
        offset: i64,
        /// A picture at most this many px on its longer side, as a JPEG the
        /// desk keeps, rather than the file itself: what a phone draws in
        /// the conversation. Only a picture has one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<u32>,
    },
    /// A teammate's kept picture, named by the hash on its record. Any seat
    /// may read one. The answer is a [`FileChunk`], a part at a time from
    /// `offset`.
    #[serde(rename = "avatar.read")]
    AvatarRead {
        persona_id: String,
        hash: String,
        #[serde(default)]
        offset: i64,
        /// The picture at most this many px wide, still a PNG, rather than
        /// as kept: what a list row or a bubble's face needs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<u32>,
    },
    /// Gives a new teammate a face at setup, when the person left Picture on:
    /// one the desk draws at once from the teammate's id and bubble colour,
    /// in a creature style, and puts on the roster. No job is made and no
    /// model turn is spent: the teammate draws a face of its own only when
    /// the person asks it to. Answers `null` once the seeded face is kept.
    /// Refused when the person chose the current picture.
    #[serde(rename = "avatar.generate")]
    AvatarGenerate { persona_id: String },
    /// The face setup would draw for a teammate made with this seed (a
    /// draft's `faceSeed`), as an [`AvatarPreview`]: the same drawing in the
    /// same style and bubble colour, with nothing written or kept. Up to 64
    /// letters, digits, `-` and `_`. Any seat that may `persona.create` may
    /// ask; the phone may not.
    #[serde(rename = "avatar.preview")]
    AvatarPreview { seed: String },
    /// Where to notify this phone: the token its push service issued, and
    /// which platform it is for. Sent by the phone after it connects.
    #[serde(rename = "mobile.push_register")]
    MobilePushRegister { token: String, platform: String },
    /// A narrow create for the phone seat. Core builds the whole draft and
    /// fills in everything posture-related with its safest defaults —
    /// workspace reach, a workspace this desk makes, no computer, no
    /// background work — because the phone has no way to ask for more.
    /// `requestId` is a phone-made uuid and becomes the teammate's id, so a
    /// retry after a lost acknowledgement returns the teammate already made
    /// instead of a second one. `backendId` must be a harness `backends.list`
    /// reports as ready; anything else is refused.
    #[serde(rename = "mobile.persona_create")]
    MobilePersonaCreate {
        request_id: String,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        goal: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        backend_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort_id: Option<String>,
    },
    /// A narrow edit for the phone seat: a new name, a new goal, or both,
    /// and nothing else a patch could carry. An absent field is left as it
    /// is; an empty goal clears it; a blank name is refused. Everything
    /// that is a standing grant — reach, tools, servers, computer,
    /// background work — stays behind `persona.update` at the desk.
    #[serde(rename = "mobile.persona_update")]
    MobilePersonaUpdate {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        goal: Option<String>,
    },
    /// The owner phone's access controls for a teammate: how far a Hotline
    /// Agent teammate reaches, which mode a harness teammate runs in (for
    /// some harnesses the mode is the permission posture), and whether it
    /// may keep its own background work. Owner seat only; a companion phone
    /// is refused. An absent field is left as it is. Reach and background
    /// work restart a live session the way `persona.update` does; a mode
    /// switches live when the teammate is running and is kept for its next
    /// start either way.
    #[serde(rename = "mobile.persona_access")]
    MobilePersonaAccess {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reach: Option<Reach>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        background_work: Option<bool>,
    },
    /// The owner phone's narrow computer controls. Omitted fields are kept;
    /// explicit null CPUs clear the limit. Limits apply on the next creation.
    #[serde(rename = "mobile.persona_computer")]
    MobilePersonaComputer {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        enabled: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        memory: Option<String>,
        #[serde(
            default,
            with = "present_option",
            skip_serializing_if = "Option::is_none"
        )]
        #[ts(as = "Option<f64>", optional = nullable)]
        cpus: Option<Option<f64>>,
    },
    #[serde(rename = "persona.create")]
    PersonaCreate { draft: PersonaDraft },
    /// The patch is folded over the teammate's record and the whole record is
    /// written again, because a stream folds by id and a partial line would
    /// leave the fold holding half a teammate.
    #[serde(rename = "persona.update")]
    PersonaUpdate {
        id: String,
        #[ts(type = "Partial<Persona>")]
        patch: Value,
    },
    #[serde(rename = "persona.delete")]
    PersonaDelete { id: String },
    /// Archives a teammate: it leaves every roster and is stopped, and
    /// everything it has is kept (`Persona::archived_at`). The person's own
    /// seats and a companion phone, which may delete one.
    #[serde(rename = "persona.archive")]
    PersonaArchive { id: String },
    /// Puts an archived teammate back on the roster as it was. Its jobs go
    /// on from now by the clock's rule for missed times. The person's own
    /// seats only.
    #[serde(rename = "persona.restore")]
    PersonaRestore { id: String },
    /// Takes the person's Always for `from` to hand `to` work away, on every
    /// agent it covered: the next request asks again. The person's own
    /// seats only; a companion phone is refused.
    #[serde(rename = "collaboration.revoke")]
    CollaborationRevoke { from: String, to: String },
    /// Pins a teammate to the top of the desk at `slot` (0-based), or unpins
    /// it when `slot` is absent. Pinning shifts the pins at and after the slot
    /// along, moving an already pinned teammate reorders, and a fourth pin is
    /// refused. Owners only: a companion phone sees the pins on the roster.
    #[serde(rename = "persona.pin")]
    PersonaPin {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        slot: Option<u8>,
    },
    /// Puts the desk's teammates in the order `ids` names, first to last:
    /// the list under the pins, as the window lists it. A teammate the list
    /// does not name has no place and is listed after those that do; an
    /// empty list leaves the desk unarranged. Ids of teammates who are not
    /// on the desk are dropped. Owners only, as `persona.pin`.
    #[serde(rename = "persona.arrange")]
    PersonaArrange { ids: Vec<String> },
    /// Makes `id` the desk's lead, moving the role from whoever had it, or
    /// clears the lead when `id` is absent. A desk has at most one. A desk
    /// of one teammate always has that one as lead, so clearing it there is
    /// refused. Owners only, as `persona.pin`.
    #[serde(rename = "persona.lead")]
    PersonaLead {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    /// One key at a time, `null` clearing a key back to its default.
    #[serde(rename = "settings.update")]
    SettingsUpdate {
        #[ts(type = "Record<string, unknown>")]
        patch: Map<String, Value>,
    },
    #[serde(rename = "images.status")]
    ImagesStatus {},
    /// Each web search provider: whether the desk has it on and whether a key
    /// is saved for it, never the key. Owner or local desk only.
    #[serde(rename = "websearch.status")]
    WebsearchStatus {},
    /// Switches one provider on or off for the whole desk. Off stays off for
    /// every teammate. Answers the status. Owner or local desk only.
    #[serde(rename = "websearch.set_enabled")]
    WebsearchSetEnabled {
        provider: WebSearchProvider,
        enabled: bool,
    },
    /// Saves a provider's API key in the vault, or forgets it when `key` is
    /// absent or blank. A key moves its provider ahead of the keyless ones.
    /// The key is never answered back. Owner or local desk only.
    #[serde(rename = "websearch.set_key")]
    WebsearchSetKey {
        provider: WebSearchProvider,
        #[serde(default)]
        key: Option<String>,
    },
    /// Sets the URL of a provider the person runs themselves (SearXNG), or
    /// clears it when `url` is absent or blank, which also switches the
    /// provider off. An http or https URL with a host and no credentials,
    /// query or fragment; any other provider is refused. Answers the status.
    /// Owner or local desk only.
    #[serde(rename = "websearch.set_url")]
    WebsearchSetUrl {
        provider: WebSearchProvider,
        #[serde(default)]
        url: Option<String>,
    },
    /// The card for a link written in a message, read by the desk; `null`
    /// when the page has none, is not one the desk will read, or link
    /// previews are off.
    #[serde(rename = "link.preview")]
    LinkPreview { url: String },
    /// A site's icon (`https://<site>/favicon.ico`), fetched once by the
    /// desk and answered as a `data:` URL; `null` when it has none, is not
    /// one the desk will read, or link previews are off.
    #[serde(rename = "link.icon")]
    LinkIcon { site: String },
    /// Nothing but proof the link is alive both ways: answered `null`. A
    /// phone that named `lean` sends one every so often, and a lean socket
    /// that has heard nothing at all for the wire's idle limit is
    /// closed as gone.
    #[serde(rename = "ping")]
    Ping {},
    #[serde(rename = "capabilities.options")]
    CapabilitiesOptions {},
    #[serde(rename = "credential.create")]
    CredentialCreate {
        provider_id: String,
        label: String,
        secret: String,
    },
    /// Starts a device-code login. The command runs sequentially per socket,
    /// which is why this is start-then-poll rather than one blocking call:
    /// a waiting authorize would hold every later command on that socket
    /// until the person signed in.
    #[serde(rename = "credential.login")]
    CredentialLogin { provider_id: String },
    /// Stops a pending login, including its callback listener or device polling.
    #[serde(rename = "credential.login_cancel")]
    CredentialLoginCancel { login_id: String },
    /// Connects an Ollama server and discovers the models installed there.
    #[serde(rename = "credential.connect_local")]
    CredentialConnectLocal { base_url: String },
    #[serde(rename = "credential.custom_save")]
    CredentialCustomSave {
        id: Option<String>,
        draft: CustomProviderDraft,
    },
    /// Discovery can run before saving; a failed fetch leaves the connection alone.
    #[serde(rename = "credential.custom_models")]
    CredentialCustomModels {
        id: Option<String>,
        base_url: String,
        secret: Option<String>,
    },
    #[serde(rename = "credential.login_status")]
    CredentialLoginStatus { login_id: String },
    /// Discovers models through the connection's native Rig client and answers with
    /// that provider's catalogue as `models.catalog` would. An absent
    /// connection or a failed fetch is an error; the previous list survives.
    #[serde(rename = "credential.refresh_models")]
    CredentialRefreshModels { provider_id: String },
    #[serde(rename = "credential.revoke")]
    CredentialRevoke { id: String },
    /// Renames an account: what the person calls it in Settings and the
    /// model picker. The secret and everything the account holds stay.
    #[serde(rename = "credential.rename")]
    CredentialRename { id: String, label: String },
    #[serde(rename = "credential.delete")]
    CredentialDelete { id: String },
    /// Every agent harness this machine can start, and the ones it knows of
    /// but cannot, with the reason.
    #[serde(rename = "backends.list")]
    BackendsList {},
    /// Where each harness this desk runs stands on updates, as last checked;
    /// a check runs in the background when the last is six hours old.
    #[serde(rename = "harness.updates")]
    HarnessUpdates {},
    /// Checks every harness now, and answers when done.
    #[serde(rename = "harness.updates.check")]
    HarnessUpdatesCheck {},
    /// Updates one harness, every part of it that is behind, and answers
    /// with where it stands after. The person's action, from Updates.
    #[serde(rename = "harness.update")]
    HarnessUpdate { backend_id: String },
    /// The skills catalog: the built-ins, the gateway folder's entries valid
    /// or not, and — given a teammate — the skills in its own workspace.
    #[serde(rename = "skills.list")]
    SkillsList {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        persona_id: Option<String>,
    },
    /// Copies a skill folder the person picked into the gateway, under its
    /// own name. Refused when the folder is not a skill or the gateway already
    /// has one of that name; the answer is the entry as `skills.list` lists it.
    #[serde(rename = "skills.add")]
    SkillsAdd { path: String },
    /// Removes a gateway skill by name. Teammates granted it lose it at
    /// their next start.
    #[serde(rename = "skills.remove")]
    SkillsRemove { name: String },
    /// Offers one of the person's own skills — a `home` entry — to
    /// teammates, or withdraws it. Nothing is copied: the skill is read from
    /// the person's folder at every start. Refused when the folder has no
    /// valid skill of that name; the answer is the entry as `skills.list`
    /// lists it. Teammates granted a withdrawn one lose it at their next
    /// start.
    #[serde(rename = "skills.offer")]
    SkillsOffer { name: String, offered: bool },
    /// Every credential the room knows of, never a secret.
    #[serde(rename = "credential.list")]
    CredentialList {},
    /// Starts OAuth discovery and a native callback for one HTTP MCP server.
    /// The answer carries only the authorization URL, login id and callback
    /// address; client secrets and tokens stay in the protected vault.
    #[serde(rename = "mcp.auth_start")]
    McpAuthStart { server_id: String },
    #[serde(rename = "mcp.auth_callback")]
    McpAuthCallback {
        login_id: String,
        callback_url: String,
    },
    #[serde(rename = "mcp.auth_status")]
    McpAuthStatus { server_id: String },
    #[serde(rename = "mcp.auth_reconnect")]
    McpAuthReconnect { server_id: String },
    #[serde(rename = "mcp.auth_sign_out")]
    McpAuthSignOut { server_id: String },
    /// Saves the token an HTTP MCP server in bearer or header mode sends,
    /// in the protected vault, bound to the server's URL. The settings entry
    /// never carries it; `mcp.auth_sign_out` forgets it.
    #[serde(rename = "mcp.secret_set")]
    McpSecretSet {
        server_id: String,
        url: String,
        secret: String,
    },
    /// Every provider Hotline Agent can hold a key for, whether or not this
    /// desk holds one.
    #[serde(rename = "providers.list")]
    ProvidersList {},
    /// Every model the desk's keys can reach, grouped by provider. An empty
    /// struct rather than a unit so `"params": {}` — what a client that
    /// always sends params spells it — reads the same as no params at all.
    #[serde(rename = "models.list")]
    ModelsList {},
    /// Every model the catalogue lists for one provider, flagged by the
    /// room's `enabledModels` filter. A subscription whose account list is
    /// on disk lists only those models. An unwired provider is an error.
    #[serde(rename = "models.catalog")]
    ModelsCatalog { provider_id: String },
    /// Replaces manual ids for the active connection, without changing its
    /// endpoint, credentials, selected models, or enabled-model filter.
    #[serde(rename = "models.manual_set")]
    ModelsManualSet {
        provider_id: String,
        model_ids: Vec<String>,
    },
    /// The effort levels a catalogue model offers, as picker choices. Empty
    /// when the id is unknown or the model has no `effort` option.
    #[serde(rename = "models.efforts")]
    ModelsEfforts { model_id: String },
    /// Operator-only harness sign-in. Executable configuration never crosses this wire.
    #[serde(rename = "agent.auth.start")]
    AgentAuthStart {
        persona_id: String,
        method_id: String,
    },
    #[serde(rename = "agent.auth.poll")]
    AgentAuthPoll { persona_id: String, id: String },
    #[serde(rename = "agent.auth.input")]
    AgentAuthInput {
        persona_id: String,
        id: String,
        input: String,
    },
    #[serde(rename = "agent.auth.cancel")]
    AgentAuthCancel { persona_id: String, id: String },
    /// Signs an agent in from its row in the switcher, with no teammate on
    /// it (`driver/acp/signin.rs`). The desk's own seat only; only the
    /// agent's id crosses this wire, and the attempt is the asking socket's.
    #[serde(rename = "backend.auth.start")]
    BackendAuthStart {
        backend_id: String,
        /// The size of the terminal a terminal login is shown in, so the
        /// agent draws its login to fit; the desk keeps it within bounds.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cols: Option<u16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rows: Option<u16>,
    },
    #[serde(rename = "backend.auth.poll")]
    BackendAuthPoll { backend_id: String, id: String },
    #[serde(rename = "backend.auth.input")]
    BackendAuthInput {
        backend_id: String,
        id: String,
        input: String,
    },
    #[serde(rename = "backend.auth.cancel")]
    BackendAuthCancel { backend_id: String, id: String },
    #[serde(rename = "session.start")]
    SessionStart { persona_id: String },
    #[serde(rename = "session.stop")]
    SessionStop { persona_id: String },
    /// Runs the teammate's last turn again when it failed, without writing
    /// the person's message a second time.
    #[serde(rename = "session.retry")]
    SessionRetry { persona_id: String },
    /// `replyTo` is the id of the message this one answers, and the
    /// attachments are files handed to the teammate alongside the words.
    /// `aboutItem` is an inbox item the line follows up on: the person's
    /// Ask a follow-up, which the teammate is told about so it can send the
    /// line on into the same conversation with its colleague.
    #[serde(rename = "session.prompt")]
    SessionPrompt {
        persona_id: String,
        text: String,
        reply_to: Option<String>,
        attachments: Option<Vec<Attachment>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        about_item: Option<String>,
    },
    /// Stops the main conversation's turn in flight and drops what waited
    /// behind it. `interrupt` is the window's Interrupt (and Esc) rather than
    /// the person's Stop: an answer the turn was giving a colleague ends with
    /// the person having interrupted it, to be asked again if still needed,
    /// never as their stop of it, and a first-contact card stays up. Without
    /// it, as from the phone or an older window, it is the Stop.
    #[serde(rename = "session.cancel")]
    SessionCancel {
        persona_id: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        #[ts(as = "Option<bool>", optional)]
        interrupt: bool,
    },
    /// Stops one command the teammate left running. The teammate is not
    /// woken by its end: the person stopped it.
    #[serde(rename = "process.stop")]
    ProcessStop { persona_id: String, id: String },
    /// The whole command and the latest of its output, as `ProcessOutput`.
    #[serde(rename = "process.output")]
    ProcessOutput { persona_id: String, id: String },
    #[serde(rename = "session.set_model")]
    SessionSetModel {
        persona_id: String,
        model_id: String,
    },
    /// Moves a teammate to another agent (backend), with a model when one
    /// is named. The record changes now; a turn in progress finishes on the
    /// agent it started on, and the teammate restarts on the new one once
    /// it is idle, fresh, with no stale session of that agent reopened.
    #[serde(rename = "session.set_backend")]
    SessionSetBackend {
        persona_id: String,
        backend_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model_id: Option<String>,
    },
    /// Switches the agent's mode. Only an agent that offers modes has one; the
    /// pickers a session reports are what says whether it does.
    #[serde(rename = "session.set_mode")]
    SessionSetMode { persona_id: String, mode_id: String },
    /// Sets a config the session offers beyond the model and the mode —
    /// Hotline Agent's effort, or an ACP harness's own option. For Hotline Agent
    /// the persona is written first, the same as `session.set_model`.
    #[serde(rename = "session.set_config")]
    SessionSetConfig {
        persona_id: String,
        config_id: String,
        value: String,
    },
    /// The model picker opened on this teammate: its login's plan is read
    /// again, out of band, when the reading kept is two minutes old, and
    /// otherwise left as it is. Answers at once; the reading arrives on the
    /// `SessionInfo.planUsage` of every teammate on that login.
    #[serde(rename = "plan.refresh")]
    PlanRefresh { persona_id: String },
    /// Answers a permission card the agent is waiting behind. Refused when
    /// nothing is waiting any more — the turn ended, the session stopped, or
    /// somebody else answered first — so a stale card cannot silently let an
    /// agent through.
    #[serde(rename = "session.answer_permission")]
    SessionAnswerPermission {
        persona_id: String,
        request_id: String,
        option_id: String,
    },
    /// Resets a paused pair's message count and releases its durable queue.
    #[serde(rename = "teammates.exchange_resume")]
    TeammatesExchangeResume { a: String, b: String },
    /// Stops a pair's queued automatic exchange without changing its grants.
    #[serde(rename = "teammates.exchange_stop")]
    TeammatesExchangeStop { a: String, b: String },
    /// Keep going on a teammate paused at its hourly limit on quiet turns:
    /// its count starts afresh and it hears what waited.
    #[serde(rename = "teammate.quiet_resume")]
    TeammateQuietResume { persona_id: String },
    /// Stop on a teammate paused at its hourly limit on quiet turns: it
    /// begins none until the person next writes to it.
    #[serde(rename = "teammate.quiet_stop")]
    TeammateQuietStop { persona_id: String },
    /// Answers a card the agent posted with `request_human`. Refused when
    /// nothing is waiting any more — the deadline passed, the session
    /// stopped, the room restarted, or somebody else answered first. The
    /// note, when there is one, reaches the agent word for word.
    #[serde(rename = "human.answer")]
    HumanAnswer {
        persona_id: String,
        action_id: String,
        status: HumanAnswer,
        #[serde(default)]
        note: Option<String>,
    },
    #[serde(rename = "search.thread")]
    SearchThread {
        persona_id: String,
        query: String,
        limit: Option<i64>,
    },
    #[serde(rename = "search.all")]
    SearchAll { query: String, limit: Option<i64> },
    /// Older lines of a teammate's tape than the window its subscription
    /// opened with: the `limit` lines before `before`, or, with `through`,
    /// every line from a little before `through` up to `before`, so a search
    /// hit or a quoted reply can be scrolled to. Answers `{ events, more }`.
    #[serde(rename = "tape.page")]
    TapePage {
        persona_id: String,
        before: String,
        limit: Option<i64>,
        through: Option<String>,
    },
    #[serde(rename = "chapter.list")]
    ChapterList { persona_id: String },
    /// Writes a backup of this desk to `path`, a file on the desk's own disk
    /// whose name ends in `.hotlinebackup`, replacing a file already there.
    /// The desk's own seat alone: secrets, pairings, links and the desk's
    /// identity are never in it (`docs/backup.md`).
    #[serde(rename = "backup.create")]
    BackupCreate { path: String },
    /// Reads and checks the backup at `path` whole, and says what it holds,
    /// whether this desk made it, and what of this desk a restore could not
    /// keep. Nothing is written.
    #[serde(rename = "backup.inspect")]
    BackupInspect { path: String },
    /// When this desk last made a backup, and its last restore.
    #[serde(rename = "backup.status")]
    BackupStatus {},
    /// Lets the teammates a restored file brought work: what they bring may
    /// start turns by itself again. The desk's own seat alone.
    #[serde(rename = "backup.release")]
    BackupRelease {},
    /// Closes the teammate's open chapter now, and answers with the chapter it
    /// closed — its title and its note, which the summariser has written by
    /// the time this returns.
    #[serde(rename = "chapter.start_fresh")]
    ChapterStartFresh { persona_id: String },
    /// Reopens the previous chapter's full context in place of the current
    /// one. Only the chapter immediately before is offered.
    #[serde(rename = "chapter.resume")]
    ChapterResume { persona_id: String },
    /// What tools this teammate was given, where they came from, and — for
    /// anything absent — why. Null when it has never started under a Hotline
    /// that keeps a ledger.
    #[serde(rename = "teammate.tools")]
    TeammateTools { persona_id: String },
    /// Times are milliseconds. `when` is a one-shot's fire, milliseconds
    /// since epoch; `every` is a loop's interval. A loop at a time of day
    /// gives `at` (`09:00`, 24-hour, on the desk's clock) and `days`
    /// (`["mon", "wed"]`, or `["weekdays"]`; daily when left out) instead
    /// of `every`, read by the same code as the teammate's `loop` tool.
    /// `reminder` makes it a plain reminder: the prompt is posted to the chat
    /// when it fires, and no work is done.
    #[serde(rename = "schedule.create")]
    ScheduleCreate {
        persona_id: String,
        kind: ScheduleKind,
        when: Option<i64>,
        every: Option<i64>,
        #[serde(default)]
        at: Option<String>,
        #[serde(default)]
        days: Option<Vec<String>>,
        prompt: String,
        quiet: Option<bool>,
        #[serde(default)]
        reminder: Option<bool>,
    },
    #[serde(rename = "schedule.list")]
    ScheduleList {},
    /// Ends a living job, with a final post saying where it stood, or takes
    /// an ended one off the list. Its thread stays readable either way.
    #[serde(rename = "schedule.cancel")]
    ScheduleCancel { id: String },
    #[serde(rename = "schedule.set_quiet")]
    ScheduleSetQuiet { id: String, quiet: bool },
    /// Starts a side thread with this teammate: a second conversation, in its
    /// own context and in parallel with the main one, about the task in
    /// `text`. Answers the new thread's `SideThreadSummary`. With two already
    /// live, the one least recently used is parked to make room; refused only
    /// when both are mid-turn.
    #[serde(rename = "side.start")]
    SideStart { persona_id: String, text: String },
    /// Says something in a side thread. A parked thread is brought back first.
    /// Returns at once; the teammate's answer arrives on the thread's
    /// `{"side": sideId}` subscription.
    #[serde(rename = "side.prompt")]
    SidePrompt {
        side_id: String,
        text: String,
        #[serde(default)]
        attachments: Option<Vec<Attachment>>,
    },
    /// Stops the turn in flight in a side thread and drops what waited behind
    /// it. The thread stays live.
    #[serde(rename = "side.cancel")]
    SideCancel { side_id: String },
    /// Archives a side thread: its agent is stopped, its chip goes, and the
    /// main conversation's marker becomes a one-line result with Open.
    #[serde(rename = "side.archive")]
    SideArchive { side_id: String },
    /// Brings an archived or parked side thread back: a new agent, resuming
    /// the saved session when the harness can and reading the thread's own
    /// transcript when it cannot. Answers the thread's `SideThreadSummary`.
    #[serde(rename = "side.continue")]
    SideContinue { side_id: String },
    /// Every side thread this teammate has had: live first, then parked, then
    /// archived, each newest first.
    #[serde(rename = "side.list")]
    SideList { persona_id: String },
    /// Answers a permission card raised inside a side thread.
    #[serde(rename = "side.answer_permission")]
    SideAnswerPermission {
        side_id: String,
        request_id: String,
        option_id: String,
    },
    /// Every thread this teammate has with another teammate, newest first.
    /// The events of one of them are a `{"thread": "<key>"}` subscription,
    /// which is a stream like any other.
    #[serde(rename = "peers.list")]
    PeersList { persona_id: String },
    /// Says that these messages in a peer thread have been read, and answers
    /// how many of them that actually moved. A message that is already read,
    /// or an id naming nothing, moves nothing.
    #[serde(rename = "peers.mark_read")]
    PeersMarkRead { key: String, event_ids: Vec<String> },
    /// Every runtime this machine knows how to drive, rootless-available first.
    #[serde(rename = "computer.runtimes")]
    ComputerRuntimes {},
    /// Read-only capacity for computer resource controls, available to every seat.
    #[serde(rename = "computer.capacity")]
    ComputerCapacity {},
    /// The release a new computer is created on, as the desk knows it now.
    #[serde(rename = "computer.releases")]
    ComputerReleases {},
    /// Asks the releases endpoint now instead of on the six-hour clock —
    /// the Settings button — and answers the same as `computer.releases`.
    #[serde(rename = "computer.releases.check")]
    ComputerReleasesCheck {},
    /// Where a fresh room stands on its way to a first turn.
    #[serde(rename = "welcome")]
    Welcome {},
    /// The window has the person, focused and used lately (`true`, said
    /// again while they keep at it), or has lost them: blurred, hidden or
    /// closed (`false`). While it has them, the phone is not notified of
    /// what the window already shows.
    #[serde(rename = "desk.looking")]
    DeskLooking { looking: bool },
    /// A peek: never wakes the container.
    #[serde(rename = "computer.status")]
    ComputerStatus { persona_id: String },
    /// The picture of a teammate's desk browser the PIP and the phone show.
    /// With `fresh`, while the person has taken the browser over, the page
    /// is pictured again first (at most a few times a second) instead of
    /// answering the picture of its last move: what a seat driving it polls.
    #[serde(rename = "browser.snapshot")]
    BrowserSnapshot {
        persona_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fresh: Option<bool>,
    },
    /// Takes a teammate's desk browser over, as the pane's Take over does:
    /// the teammate's moves wait until it is handed back. Answers the
    /// `BrowserView`. Owner or local desk only.
    #[serde(rename = "browser.take_over")]
    BrowserTakeOver { persona_id: String },
    /// Hands a taken browser back to the teammate, as the pane's Hand back
    /// does. Answers the `BrowserView`. Owner or local desk only.
    #[serde(rename = "browser.hand_back")]
    BrowserHandBack { persona_id: String },
    /// The person's tap, scroll, typing or key on a browser they have taken
    /// over. Answers a fresh `BrowserSnapshot`. Owner or local desk only.
    #[serde(rename = "browser.input")]
    BrowserInput {
        persona_id: String,
        input: BrowserInput,
    },
    /// Back, forward or reload on a browser the person has taken over.
    /// Answers a fresh `BrowserSnapshot`. Owner or local desk only.
    #[serde(rename = "browser.step")]
    BrowserStep {
        persona_id: String,
        step: BrowserStep,
    },
    /// An address the person typed, on a browser they have taken over: it
    /// opens as one typed in the pane's bar does, a bare name as https, a
    /// local one with no card, the desk's own ports never. Answers a fresh
    /// `BrowserSnapshot`. Owner or local desk only.
    #[serde(rename = "browser.go")]
    BrowserGo { persona_id: String, url: String },
    /// Visit anyway, on a browser the person has taken over whose last load
    /// was refused for its certificate: that very certificate, by its hash,
    /// is let through for this teammate, host and port until the desk
    /// stops, and the page loads again, as the pane's Visit anyway does.
    /// Answers a fresh `BrowserSnapshot`. Owner or local desk only; a desk
    /// that takes it says `browserVisitAnyway` in its hello.
    #[serde(rename = "browser.visit_anyway")]
    BrowserVisitAnyway { persona_id: String },
    /// Brings the computer up from the teammate's pane, with the session it
    /// serves: a teammate at rest starts, and a running one whose computer was
    /// stopped is attached to it again between turns.
    #[serde(rename = "computer.start")]
    ComputerStart { persona_id: String },
    #[serde(rename = "computer.stop")]
    ComputerStop { persona_id: String },
    #[serde(rename = "computer.remove")]
    ComputerRemove { persona_id: String },
    /// Recreates the computer on the release it would be created on now,
    /// and starts the teammate again if it was running. The volumes survive.
    #[serde(rename = "computer.update")]
    ComputerUpdate { persona_id: String },
    /// Makes the computer again with the memory and CPU limits the teammate
    /// has now, between turns if it is running. The volumes survive.
    #[serde(rename = "computer.restart")]
    ComputerRestart { persona_id: String },
    /// The person's answer to the upgrade notice's question of what
    /// becomes of the snapshots from before split mode. Owner or local desk
    /// only.
    #[serde(rename = "computer.migration.answer")]
    ComputerMigrationAnswer {
        persona_id: String,
        snapshots: SnapshotAnswer,
    },
    /// The person's cookies lent to this teammate, one row a site, whether
    /// lent from its pane or on a card it raised. Metadata only. Owner or
    /// local desk only.
    #[serde(rename = "computer.cookies.lends")]
    ComputerCookieLends { persona_id: String },
    /// The sites the person is signed into across the cookie sources
    /// switched on, with where each is from: site names only, read from the
    /// host's browsers when Add Cookies opens and never before. Owner or
    /// local desk only.
    #[serde(rename = "computer.cookies.lendable")]
    ComputerCookieLendable {},
    /// Lends one site's cookies to the teammate's browser, its computer's or
    /// its desk browser, from the first switched-on source signed into it.
    /// The values go host to browser and never reach the wire, the tape or
    /// the model. Owner or local desk only; no agent tool reaches it.
    #[serde(rename = "computer.cookies.lend")]
    ComputerCookieLend { persona_id: String, site: String },
    /// A lend's options: whether it is kept fresh from its source, and when
    /// it ends. Owner or local desk only.
    #[serde(rename = "computer.cookies.lend.set")]
    ComputerCookieLendSet {
        persona_id: String,
        id: String,
        #[serde(default)]
        keep_fresh: Option<bool>,
        #[serde(default)]
        ends: Option<CookieLendEnds>,
    },
    /// Each browser profile on this machine Hotline could read cookies from,
    /// and whether it is switched on; reads no cookie store. Owner or local
    /// desk only.
    #[serde(rename = "computer.cookies.sources")]
    ComputerCookieSources {},
    /// Switches one browser profile on or off as a cookie source. Off, it is
    /// read for nothing at all. Owner or local desk only.
    #[serde(rename = "computer.cookies.source.set")]
    ComputerCookieSourceSet {
        browser_id: String,
        profile_id: String,
        on: bool,
    },
    /// The local addresses a teammate's desk browser may always open, the
    /// person's "Always allow" answers, as host:port. Owner or local desk
    /// only.
    #[serde(rename = "browser.local.list")]
    BrowserLocalList { persona_id: String },
    /// Takes one of those answers back: the teammate's next `navigate` to
    /// it asks again. Owner or local desk only.
    #[serde(rename = "browser.local.remove")]
    BrowserLocalRemove { persona_id: String, origin: String },
    /// Every teammate holding the person's cookies, with the sites. Owner or
    /// local desk only.
    #[serde(rename = "computer.cookies.holders")]
    ComputerCookieHolders {},
    /// Selected laptop cookies, available to an owner or the local desk.
    #[serde(rename = "computer.cookies.push")]
    ComputerCookiesPush {
        persona_id: String,
        transfer: CookieTransfer,
    },
    /// The secrets the operator has stored for teammates: names and when
    /// each changed, never a value. Owner or local desk only.
    /// The single owner/phone door for a live credential card.
    #[serde(rename = "secrets.capture.answer")]
    SecretsCaptureAnswer(CredentialAnswer),
    /// The person's sign-ins lent to a teammate, as metadata only.
    #[serde(rename = "computer.cookies.offers")]
    ComputerCookieOffers { persona_id: String },
    /// On-demand host-name discovery; desk and owner only.
    #[serde(rename = "computer.cookies.sites")]
    ComputerCookieSites {},
    /// Answers a teammate's live cookie ask (`cookie_ask`): Use Cookies from
    /// `source`, or the browser the card lists first; Open Browser; or Not now.
    /// Sign In is `secrets.capture.answer` with the ask's id.
    #[serde(rename = "computer.cookies.answer")]
    ComputerCookieAnswer {
        persona_id: String,
        id: String,
        answer: CookieOfferAnswer,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        source: Option<CookieOfferSource>,
    },
    #[serde(rename = "computer.cookies.remove")]
    ComputerCookieRemove { persona_id: String, id: String },
    #[serde(rename = "secrets.use.set")]
    SecretsUseSet { name: String, r#use: SecretUse },
    /// Answers one live computer use; desk, owner and phone only.
    #[serde(rename = "secrets.use.answer")]
    SecretsUseAnswer {
        persona_id: String,
        use_id: String,
        answer: SecretUseAnswer,
    },
    #[serde(rename = "secrets.list")]
    SecretsList {},
    /// Stores a secret under `name`, or replaces the one there, and hands the
    /// new value to every running computer granted that name. The value goes
    /// to the OS credential store and is never answered back — not by this
    /// command, not by a list, not by a subscription. Owner or local desk only.
    ///
    /// `usedWith` is a variable's "Used with"; absent keeps the one it had.
    #[serde(rename = "secrets.set")]
    SecretsSet {
        name: String,
        value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        used_with: Option<UsedWith>,
    },
    /// Sets or clears a stored variable's "Used with" without its value
    /// being typed again, and hands every running computer granted it the
    /// new set. Owner or local desk only.
    #[serde(rename = "secrets.used_with.set")]
    SecretsUsedWithSet {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        used_with: Option<UsedWith>,
    },
    /// The services a key can be used with, from `services.json`, with the
    /// prefixes that suggest each.
    #[serde(rename = "secrets.services")]
    SecretsServices {},
    /// Takes a stored secret away, and out of every running computer it was
    /// granted to. Owner or local desk only.
    #[serde(rename = "secrets.delete")]
    SecretsDelete { name: String },
    /// Stores a login under `name`, or replaces the record there: the sites
    /// its fields may be typed on, a username, a password, and a TOTP seed
    /// when the sign-in asks for a code. Answered like `secrets.set`. Desk
    /// seat only.
    #[serde(rename = "secrets.login.set")]
    SecretsLoginSet {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        r#use: Option<SecretUse>,
        name: String,
        sites: Vec<String>,
        username: String,
        password: String,
        #[serde(default)]
        totp: Option<String>,
    },
    /// Arms `persona_id`'s computer, starting it if need be, to make one
    /// passkey for `rp_id` in the next ten minutes, to be stored under
    /// `name` and ticked for that teammate. The person then adds the passkey
    /// in the site's own settings through the computer's screen, or asks the
    /// teammate to. Owner or local desk only.
    #[serde(rename = "secrets.passkey.register")]
    SecretsPasskeyRegister {
        name: String,
        persona_id: String,
        rp_id: String,
    },
    /// Where that stands: polled by the window while armed. `asked` carries
    /// the site's request, which waits for the card on the teammate's tape
    /// to be answered; the look that finds the passkey made stores it,
    /// ticks it, hands the computer its set, ends the arming and answers
    /// `stored`. Owner or local desk only.
    #[serde(rename = "secrets.passkey.registration")]
    SecretsPasskeyRegistration { persona_id: String },
    /// Answers the passkey card on a teammate's tape. Approved, the browser
    /// makes the passkey and the room stores it and ticks it; denied, the
    /// site hears no and the arming ends. One answer to one request, which
    /// the phone may give too; refused when no such request is waiting.
    #[serde(rename = "secrets.passkey.answer")]
    SecretsPasskeyAnswer {
        persona_id: String,
        ask_id: String,
        approved: bool,
    },
    /// Ends an arming without a passkey. Owner or local desk only.
    #[serde(rename = "secrets.passkey.cancel")]
    SecretsPasskeyCancel { persona_id: String },
    /// Says which of the wire's newer shapes this socket understands, so the
    /// core sends it those and not the older ones: `threads2` is `link` events
    /// and `ThreadDelta`s in place of the per-kind markers and deltas. Answers
    /// `{capabilities}`, what the core can do for this seat, and takes effect
    /// on every frame sent after it, including on subscriptions already open.
    /// A name the core does not know is ignored.
    #[serde(rename = "client.hello")]
    ClientHello { capabilities: Vec<String> },
    /// The threads of one teammate, or of the whole room when `personaId` is
    /// absent: each kind's own rows as one `ThreadSummary`, live first, then
    /// parked, then closed, each newest first. A phone is not shown pairs.
    #[serde(rename = "thread.list")]
    ThreadList { persona_id: Option<String> },
    /// Opens a work thread with this teammate about `text`, already running
    /// its first turn. Empty `text` opens it untitled and idle, named by the
    /// first line said in it. Answers the new thread's `ThreadSummary`.
    #[serde(rename = "thread.open")]
    ThreadOpen { persona_id: String, text: String },
    /// Says something in a thread, and returns at once: the answer arrives on
    /// the thread's `{"threadId": …}` subscription. A parked work thread is
    /// brought back first. The person speaks in the main conversation, in a
    /// work thread and in a job's thread, until the job has ended; a pair, a
    /// run and a call are not spoken in.
    #[serde(rename = "thread.prompt")]
    ThreadPrompt {
        thread: ThreadId,
        text: String,
        reply_to: Option<String>,
        attachments: Option<Vec<Attachment>>,
    },
    /// Stops the turn in flight and drops what waited behind it; the thread
    /// stays as it was. On a pair it stops the automatic exchange. Without
    /// `interrupt` it is the person's Stop, which ends a colleague's handoff
    /// or answer the turn was working on. `interrupt` is the window's
    /// Interrupt (and Esc): in a work thread it only cuts the turn, what
    /// waited behind it is heard next, and the work the turn was doing goes
    /// on in the next one; in the main conversation it is `session.cancel`'s.
    /// Elsewhere it changes nothing.
    #[serde(rename = "thread.cancel")]
    ThreadCancel {
        thread: ThreadId,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        #[ts(as = "Option<bool>", optional)]
        interrupt: bool,
    },
    /// Lets go of a work thread's agent and keeps the thread open: saying
    /// something in it brings one back.
    #[serde(rename = "thread.park")]
    ThreadPark { thread: ThreadId },
    /// Ends a work thread: its agent is stopped and its transcript is kept,
    /// read-only until it is continued. The person ending one a teammate
    /// handed over releases the handoff, and its opener is left a note aside.
    #[serde(rename = "thread.close")]
    ThreadClose { thread: ThreadId },
    /// Brings a parked or closed work thread back, as a `ThreadSummary`. On a
    /// pair it lets a paused exchange go on.
    #[serde(rename = "thread.continue")]
    ThreadContinue { thread: ThreadId },
    /// Answers a card raised in a thread: a permission, or a request the
    /// teammate made of the person. Routed by the kind's policy; a thread
    /// whose cards nobody answers (a run, a call) refuses.
    #[serde(rename = "thread.answer")]
    ThreadAnswer {
        thread: ThreadId,
        answer: ThreadAnswer,
    },
    /// Older lines of a thread than its subscription opened with, as
    /// `tape.page` reads a tape's: the `limit` lines before `before`, or with
    /// `through` every line from a little before it. Answers `{events, more}`.
    #[serde(rename = "thread.page")]
    ThreadPage {
        thread: ThreadId,
        before: String,
        limit: Option<i64>,
        through: Option<String>,
    },
    /// The asides a teammate has been left, newest first, heard or not, as
    /// `Aside`s: what other threads told it without telling the person.
    #[serde(rename = "aside.list")]
    AsideList { persona_id: String },
    /// The person has read the teammate's asides: each not yet seen is marked
    /// seen, which the roster row's `asidesNew` counts. The teammate's
    /// hearing of them is its own and does not change.
    #[serde(rename = "aside.seen")]
    AsideSeen { persona_id: String },
    /// A teammate's inbox, as an `InboxView`: its open items, its closed
    /// ones and the items it sent others, newest first, and how many open
    /// ones it has not read. The `{"inbox": "<personaId>"}` subscription
    /// sends the same, again whenever it changes.
    #[serde(rename = "inbox.list")]
    InboxList { persona_id: String },
    /// One inbox item by id, wherever it is kept, as an `InboxItemDetail`:
    /// the item with its receipts and the work thread it started, and the
    /// items that answer it.
    #[serde(rename = "inbox.item")]
    InboxItem { id: String },
    /// One teammate's living open loops, as `OpenLoop`s.
    #[serde(rename = "loops.list")]
    LoopsList { persona_id: String },
    /// Archives an open loop on the operator's tap, taking it out of active
    /// working memory while keeping it searchable.
    #[serde(rename = "loops.dismiss")]
    LoopsDismiss { persona_id: String, id: String },
    /// Loops a colleague into a work thread: an item from the thread's
    /// teammate lands in the colleague's inbox, and its answer is heard back
    /// in the thread.
    #[serde(rename = "thread.loop_in")]
    ThreadLoopIn {
        thread: ThreadId,
        persona_id: String,
    },
    /// The desk's inbound sources, oldest first, as `InboundSource`s.
    #[serde(rename = "inbound.list")]
    InboundList {},
    /// The person adds an inbound source: who it may aside, how loudly, with
    /// files or not, how often, and the stored secret a transport will use,
    /// by name. Answers the new `InboundSource`. The owner's alone.
    #[serde(rename = "inbound.add")]
    InboundAdd { draft: InboundDraft },
    /// Changes what is given of a source. Unmuting it releases its brake. A
    /// phone may only mute and unmute. Answers the `InboundSource`.
    #[serde(rename = "inbound.update")]
    InboundUpdate {
        id: String,
        muted: Option<bool>,
        teammates: Option<Vec<String>>,
        max_level: Option<AsideLevel>,
        files_allowed: Option<bool>,
        rate: Option<u32>,
    },
    /// Removes a source: it delivers nothing more. What it delivered stays.
    #[serde(rename = "inbound.remove")]
    InboundRemove { id: String },
}

/// With `default`, absence is None; a present null is Some(None).
mod present_option {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn deserialize<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
    where
        D: Deserializer<'de>,
        T: Deserialize<'de>,
    {
        Option::<T>::deserialize(deserializer).map(Some)
    }

    #[expect(
        clippy::ref_option,
        reason = "serde's serialize_with hands over the field by reference"
    )]
    pub fn serialize<S, T>(value: &Option<Option<T>>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
        T: Serialize,
    {
        value.serialize(serializer)
    }
}
