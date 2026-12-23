//! What a socket may do, decided by the token it presented.

use super::Parts;
use super::socket::PHONE_CAPABILITIES;
use crate::contract::ThreadKind;
use crate::contract::{Command, PairKind, Target, ViewName};

/// Reasons a harness is unavailable that say nothing about the machine's
/// accounts or folders, which a companion may read as they are.
pub(super) const PLAIN_REASONS: &[&str] = &["Not installed", "is not published for this computer"];
/// What a companion reads in place of any other reason.
pub(super) const PRIVATE_REASON: &str = "Not available on this desk. Its owner can see why.";

/// What a socket may do, decided by the token it presented.
///
/// Owners have the same authority as the local desk. Companion sockets keep
/// the narrow phone command set; transport bounds and revocation are separate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seat {
    Desk,
    /// An authenticated owner whose grant has no kind: it was paired before
    /// kinds (0.53), and may be a phone or a computer. It keeps exactly what
    /// an owner could do in 0.52 (task-606, version floor), which is the
    /// local desk command set but for what is new in 0.53 ([`new_in_053`]):
    /// a desktop or desk invitation, its confirmation, and linking by one.
    /// For those it is told to pair again. A phone the desk's Space lists is
    /// a [`Seat::PhoneOwner`] without a kind on its grant.
    Owner,
    /// An owner whose grant came from a phone invitation: the owner set but
    /// for the desk-only set.
    PhoneOwner,
    /// An owner whose grant came from a desktop invitation: the desk-only
    /// set too, as the desk's own window, but no phone's pushes.
    DesktopOwner,
    /// A companion retains the existing phone permissions.
    Phone,
    /// A linked desk (ADR 0003) can send only ping and federation commands.
    /// Never seated on a socket of the wire. Its
    /// frames are answered by [`federation`](super::federation).
    Link,
}

impl Seat {
    /// The seat of a device's grant: its role, and for an owner the kind of
    /// invitation it was made from, never guessed. A relay grant has no
    /// `WireRole`, so there is no seat to ask for.
    pub(super) fn for_device(role: crate::remote::WireRole, kind: Option<PairKind>) -> Self {
        match (role, kind) {
            (crate::remote::WireRole::Owner, Some(PairKind::Desktop)) => Self::DesktopOwner,
            (crate::remote::WireRole::Owner, Some(PairKind::Phone)) => Self::PhoneOwner,
            (crate::remote::WireRole::Owner, _) => Self::Owner,
            (crate::remote::WireRole::Companion, _) => Self::Phone,
        }
    }

    pub(super) fn is_remote(self) -> bool {
        !matches!(self, Self::Desk)
    }

    /// An owner, whatever its grant's kind.
    pub(super) fn is_owner(self) -> bool {
        matches!(self, Self::Owner | Self::PhoneOwner | Self::DesktopOwner)
    }

    /// The invitation `command` makes on this seat (security review R1 of
    /// task-606): one any remote seat opens with no kind, for a device rather
    /// than a relay, is a phone's, and is stamped so on its window and its
    /// grant. Only the desk's own seat (`hotline pair --link` or `--json`)
    /// makes a grant with no kind, the one a window from before 0.53 claims
    /// and is seated by as [`Seat::Owner`]; were a remote seat to make one,
    /// a phone owner could mint itself that wider seat.
    pub(super) fn invitation(self, command: Command) -> Command {
        match command {
            Command::RemotePairing {
                role,
                kind: None,
                id: None,
                cancel: false,
            } if self.is_remote() && role != Some(crate::contract::DeviceRole::Relay) => {
                Command::RemotePairing {
                    role,
                    kind: Some(PairKind::Phone),
                    id: None,
                    cancel: false,
                }
            }
            command => command,
        }
    }

    pub fn permits(self, command: &Command) -> bool {
        // Neither a local command nor a legacy owner can stand in for these
        // authenticated seats. A phone can never mint admissions itself.
        match command {
            Command::DesksArchive { .. } => {
                return matches!(self, Seat::PhoneOwner | Seat::DesktopOwner);
            }
            Command::SpacesMove { .. } => {
                return matches!(self, Seat::Desk | Seat::DesktopOwner | Seat::PhoneOwner);
            }
            // Which computers and phones come into the Space, and whether this one goes
            // into another's, is said by the person at this desk alone.
            Command::SpacesSetup { .. }
            | Command::SpacesBring { .. }
            | Command::SpacesPhones { .. }
            | Command::SpacesAnswer { .. } => return self == Seat::Desk,
            // Asked by a desktop over the pairing it holds here. One made
            // before kinds may ask it too: it is how the computers of a
            // person who had no Spaces come together (`remote/coming.rs`).
            Command::SpacesJoin { .. } => {
                return matches!(self, Seat::Owner | Seat::DesktopOwner);
            }
            Command::SpacesReleaseStarter { .. } => return self == Seat::DesktopOwner,
            // The list is read by the desk, a member's desktop and the
            // person's phone: never a companion, nor a grant from before
            // kinds.
            Command::SpacesMembers {} | Command::SpacesChatMove { .. } => {
                return matches!(self, Seat::Desk | Seat::DesktopOwner | Seat::PhoneOwner);
            }
            // "Teammates on other desks can work here", its cards and
            // what ran under it belong to the person, wherever they are:
            // this desk's own window, their phone, or the window of any
            // desktop of the Space, the asking teammate's own desk
            // included (George, 2026-12-15). Each is an owner's seat its
            // device proved. A grant from before kinds, a companion and a
            // linked desk's frame never set, answer or read them, and
            // nothing a teammate runs holds an owner's seat.
            Command::DesksTags { .. }
            | Command::DesksWork { .. }
            | Command::DesksAnswer { .. }
            | Command::DesksActivity { .. }
            | Command::DesksAccess {}
            | Command::DesksStop { .. } => {
                return matches!(self, Seat::Desk | Seat::PhoneOwner | Seat::DesktopOwner);
            }
            _ => {}
        }
        // Discovery is the local desk's own (task-606): it looks on this
        // computer's network, and a found link is settled by the person at
        // it. No seat from another computer runs it, owner or not.
        // Only the local window may assemble a bundle. A paired desktop
        // can request only this desk's scoped invitation, naming its real ID.
        if self != Seat::Desk
            && matches!(command, Command::SpacesPairPhone { desk_id, members, .. } if desk_id == "local" || !members.is_empty())
        {
            return false;
        }
        if local_desk_only(command) && self != Seat::Desk {
            return false;
        }
        match self {
            // The federation commands speak for a linked desk, which only
            // the link's own authenticated channel can name.
            Seat::Desk => !federation_command(command),
            // An owner has the desk's authority over its room, but a backup
            // names a file on the desk's own disk and a restore restarts the
            // desk: both are the desk's, or `hotline backup` on its computer.
            //
            // Signing an agent in runs that agent's own login: the desk's,
            // a paired desktop's and the owner's phone's, whose own browser
            // opens the page. A grant from before kinds is given nothing
            // new, so it is told to sign in at the desk.
            //
            // The desk-only set is the desk's and a paired desktop's: a phone
            // that could make a desktop invitation could mint itself a
            // desktop grant, and the kind would mean nothing. A desktop has
            // no phone's pushes.
            //
            // A grant from before kinds keeps what it had in 0.52, links and
            // the outside-source card's answer included, and is given
            // nothing new: the owner's ruling, so no pairing loses anything
            // by the update (task-606, version floor).
            Seat::Owner => owner_command(command) && !new_in_053(command),
            Seat::PhoneOwner => {
                (owner_command(command) || agent_sign_in(command)) && !desk_only(command)
            }
            Seat::DesktopOwner => {
                (owner_command(command) || agent_sign_in(command))
                    && !matches!(command, Command::MobilePushRegister { .. })
            }
            Seat::Link => matches!(command, Command::Ping {}) || federation_command(command),
            // A phone answers for the person: a permission card, a
            // human, credential or passkey card is a teammate waiting on
            // someone. Capture is the one value-bearing answer: its live
            // card binds the origin and recipient before it can store and
            // grant a login or arm a passkey. Arbitrary secret management
            // and passkey arming remain at the desk, and so does the yes to
            // a teammate's proposal of an outside source, which is a
            // standing grant as `inbound.add` is: the phone reads that card
            // and its answer is refused with where to give it.
            // Which model and how hard it thinks are settings the person
            // owns anywhere.
            //
            // Who a teammate is — its name and its goal — the person owns
            // anywhere too, through the narrow `mobile.persona_update`; and
            // letting one go takes nothing a teammate could use, so the
            // phone may `persona.delete` as the desk does, and
            // `persona.archive`, which lets go of less. `persona.restore`
            // stays with the person's own seats: it puts back a teammate's
            // whole standing reach. An owner's phone restores with
            // `desks.archive` instead, which names the archived record it
            // listed and brings its schedules back paused.
            //
            // What stays at the desk is the standing grant rather than the
            // single answer: how far a teammate reaches, which tools and
            // servers it has, whether it keeps a computer — all of that is
            // `persona.update`. A harness mode goes with them, because for
            // some harnesses the mode is the standing permission posture
            // under another name, and `session.set_config` is narrowed to
            // effort for the same reason. Which agent a teammate runs on
            // (`session.set_backend`) is the owner's too: a harness runs
            // its own shell outside the wall, so moving a teammate onto one
            // widens what it reaches (`docs/security.md`, Switching a
            // teammate's agent).
            //
            // A resting teammate's session reports no models and no configs,
            // so a phone reads what this desk can reach the way the window
            // does. Both are lists of what exists, not grants of anything.
            //
            // A file a teammate sent is part of the conversation the phone
            // already reads, so the phone reads the file too. `file.read`
            // names a message, never a path, and serves only what the desk
            // kept for that message.
            //
            // A turn that failed may be tried again from the phone too:
            // `session.retry` sends a line already on the tape once more and
            // writes nothing new, so it is no more than the phone already did.
            Seat::Phone => {
                !desk_only(command)
                    && !attaches_by_path(command)
                    && (phone_thread_command(command)
                        || matches!(
                            command,
                            Command::SpacesStatus {}
                    | Command::MobilePrompt { .. }
                    | Command::MobileAttachment { .. }
                    | Command::MobilePushRegister { .. }
                    // A narrow create, confined in core rather than by
                    // leaving fields out of the phone's form: see
                    // `mobile_persona_create` in `wire/commands/persona.rs`.
                    | Command::MobilePersonaCreate { .. }
                    // Name and goal only, confined by the command's shape.
                    | Command::MobilePersonaUpdate { .. }
                    | Command::PersonaDelete { .. }
                    | Command::PersonaArchive { .. }
                    // Which harnesses this desk can run and whether each is
                    // ready. Read-only, and carries no credential.
                    | Command::BackendsList { .. }
                    | Command::SessionCancel { .. }
                    | Command::SessionRetry { .. }
                    | Command::HumanAnswer { .. }
                    | Command::SecretsPasskeyAnswer { .. }
                    | Command::SecretsUseAnswer { .. }
                    | Command::ComputerCookieOffers { .. }
                    | Command::ComputerCookieAnswer { .. }
                    | Command::ComputerCookieRemove { .. }
                    | Command::SecretsCaptureAnswer(..)
                    | Command::SessionAnswerPermission { .. }
                    | Command::SessionSetModel { .. }
                    // The picker's reading of the plan, which the phone's
                    // picker shows as the desk's does.
                    | Command::PlanRefresh { .. }
                    | Command::SessionSetConfig { .. }
                    | Command::ModelsList { .. }
                    | Command::ModelsEfforts { .. }
                    | Command::ComputerCapacity { .. }
                    | Command::ComputerStatus { .. }
                    // The picture the desk's PIP shows, of a page the
                    // teammate opened. Taking the browser over and driving
                    // it (`browser.take_over`, `browser.input` and the
                    // rest) is the owner's, as the desk's pane is.
                    | Command::BrowserSnapshot { .. }
                    | Command::ComputerStart { .. }
                    | Command::ComputerStop { .. }
                    // Proof the link is alive, and a card for a link already
                    // in a conversation the phone reads.
                    | Command::Ping { .. }
                    | Command::LinkPreview { .. }
                    | Command::FileRead { .. }
                    // A picture is no more private than the name beside it.
                    | Command::AvatarRead { .. }
                    | Command::TeammatesExchangeStop { .. }
                    | Command::TeammatesExchangeResume { .. }
                    // The same card's answer for one teammate at its
                    // hourly limit on quiet turns.
                    | Command::TeammateQuietResume { .. }
                    | Command::TeammateQuietStop { .. }
                    // A side thread is a conversation with a teammate the
                    // person already talks to from the phone; starting,
                    // speaking in, stopping and archiving one grant nothing
                    // a prompt and a cancel do not. Speaking is in words:
                    // files go by `mobile.prompt`, from the phone's own
                    // uploads (`attaches_by_path`).
                    | Command::SideStart { .. }
                    | Command::SidePrompt { .. }
                    | Command::SideCancel { .. }
                    | Command::SideArchive { .. }
                    | Command::SideContinue { .. }
                    | Command::SideList { .. }
                    | Command::SideAnswerPermission { .. }
                    // What a teammate's threads told it, which the person
                    // reads as they read its threads, and marks as read.
                    | Command::AsideList { .. }
                    | Command::AsideSeen { .. }
                    // A teammate's inbox, read as its threads are read.
                    | Command::InboxList { .. }
                    | Command::InboxItem { .. }
                    // A teammate's open loops, to read and dismiss from the phone.
                    | Command::LoopsList { .. }
                    | Command::LoopsDismiss { .. }
                    // The desk's inbound sources, to read, and to mute or
                    // unmute one: quieting a grant is the person's anywhere,
                    // while adding one, widening it or removing it stays at
                    // the desk.
                    | Command::InboundList { .. }
                    | Command::InboundUpdate {
                        muted: Some(_),
                        teammates: None,
                        max_level: None,
                        files_allowed: None,
                        rate: None,
                        ..
                    }
                        ))
            }
        }
    }

    /// Why this seat may not run `command`, in words its person reads: for a
    /// card only the desk answers, where to answer it.
    pub(super) fn refusal(self, command: &Command) -> &'static str {
        if matches!(command, Command::DesksWork { .. }) {
            return WORK_AT_THE_DESK;
        }
        if matches!(
            command,
            Command::DesksAnswer { .. } | Command::DesksActivity { .. }
        ) {
            return ANSWER_AS_OWNER;
        }
        if local_desk_only(command) {
            return ON_THAT_COMPUTER;
        }
        if backup_command(command) {
            return BACKUP_AT_THE_DESK;
        }
        if agent_sign_in(command) {
            return SIGN_IN_AT_THE_DESK;
        }
        if answers_desk_only_card(command) && matches!(self, Seat::Phone | Seat::PhoneOwner) {
            return DESK_ONLY;
        }
        if self == Seat::Owner && new_in_053(command) {
            return PAIR_AGAIN;
        }
        if self == Seat::PhoneOwner && desk_only(command) {
            return AT_A_DESK;
        }
        if self != Seat::Phone {
            return "That seat may not run this command.";
        }
        if attaches_by_path(command) {
            OWN_UPLOADS
        } else if matches!(command, Command::SessionSetBackend { .. }) {
            AGENT_AT_THE_DESK
        } else {
            "That seat may not run this command."
        }
    }

    /// What this seat's hello says it can do: the phone's list;
    /// `agentSwitch` (`session.set_backend`) for the desk and the owner;
    /// `personaAccess`, `personaComputer`, `browserDrive` (taking a
    /// teammate's desk browser over and driving it) and `browserVisitAnyway`
    /// (`browser.visit_anyway` on one taken over) for the owner alone; and
    /// for the window to offer only what it keeps (task-606), `deskLinks`
    /// (the link commands of 0.52: linking over this seat and every switch
    /// of a link) where the seat has them, and `deskInvitations` (a desktop
    /// or desk invitation, its confirmation, linking by one) where it has
    /// those; and `agentSignIn` (`backend.auth.*`) for the owner's phone.
    pub(super) fn capabilities(self) -> Vec<&'static str> {
        let mut capabilities = PHONE_CAPABILITIES.to_vec();
        if self == Seat::Desk {
            capabilities.push("spaceSetup");
        }
        if self == Seat::Desk || self.is_owner() {
            capabilities.push("agentSwitch");
        }
        if matches!(self, Seat::Desk | Seat::Owner | Seat::DesktopOwner) {
            capabilities.push(DESK_LINKS);
        }
        if matches!(self, Seat::Desk | Seat::PhoneOwner | Seat::DesktopOwner) {
            capabilities.push(DESK_ASKS);
            capabilities.push(DESK_WORK);
            capabilities.push(DESK_TAGS);
            capabilities.push("teammateMove");
            if self != Seat::Desk {
                capabilities.push("deskArchive");
            }
        }
        // A desk on Windows runs no sign-in for a person away from it.
        if self == Seat::PhoneOwner && cfg!(unix) {
            capabilities.push("agentSignIn");
        }
        if matches!(self, Seat::Desk | Seat::DesktopOwner) {
            capabilities.push(DESK_INVITATIONS);
            capabilities.push("spacePhone");
        }
        if self.is_owner() {
            capabilities.push("personaAccess");
            capabilities.push("personaComputer");
            capabilities.push("browserDrive");
            capabilities.push("browserVisitAnyway");
        }
        capabilities
    }

    /// The capabilities, and `browserStream` for a seat away from the desk
    /// that may watch a teammate's browser, where `room`'s browser is a live
    /// screen.
    pub(super) fn capabilities_with(
        self,
        parts: &Parts,
        room: &dyn super::RoomHandle,
    ) -> Vec<&'static str> {
        let mut capabilities = self.capabilities_for(parts);
        if (self.is_owner() || self == Seat::Phone) && room.browser_streams() {
            capabilities.push("browserStream");
        }
        capabilities
    }

    /// [`Self::capabilities_with`], worked out off the runtime's own threads:
    /// what the desk's voice can do is read from the OS credential store, and
    /// a slow one held up every other connection while a hello waited on it.
    pub(super) async fn capabilities_now(
        self,
        parts: &Parts,
        room: &std::sync::Arc<dyn super::RoomHandle>,
    ) -> Vec<&'static str> {
        let (parts, room) = (parts.clone(), room.clone());
        match tokio::task::spawn_blocking(move || self.capabilities_with(&parts, room.as_ref()))
            .await
        {
            Ok(capabilities) => capabilities,
            Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
            // The desk is closing, and its connections with it.
            Err(_) => Vec::new(),
        }
    }

    pub(super) fn capabilities_for(self, parts: &Parts) -> Vec<&'static str> {
        let mut capabilities = self.capabilities();
        // Looking for desks on the network: the local desk's own window, on
        // a desktop app (never a served desk or a relay-only server).
        if self == Seat::Desk
            && parts
                .remote
                .upgrade()
                .is_some_and(|remote| remote.discovers())
        {
            capabilities.push(DESK_DISCOVERY);
        }
        // Only a desk that has a member list now says it answers with one,
        // and only to the seats that may read it.
        if matches!(self, Seat::Desk | Seat::PhoneOwner | Seat::DesktopOwner)
            && parts
                .remote
                .upgrade()
                .is_some_and(|remote| remote.has_space_members())
        {
            if self != Seat::Desk {
                capabilities.push(SPACE_MEMBERS);
                capabilities.push("spaceChatMove");
            }
            capabilities.push(SPACE_MEMBERS_PUSH);
            if self == Seat::PhoneOwner
                && parts
                    .remote
                    .upgrade()
                    .is_some_and(|remote| remote.desktop_member())
            {
                capabilities.push(SPACE_LEAVE);
            }
        }
        // Only where these settings are the Space's: the desk is in a
        // Space's list now. A seat from another device keeps it only while
        // it owns the Space (`owner_of_the_space`).
        if matches!(self, Seat::Desk | Seat::PhoneOwner | Seat::DesktopOwner)
            && parts
                .remote
                .upgrade()
                .is_some_and(|remote| remote.keeps_space_settings())
        {
            capabilities.push(SPACE_SETTINGS);
        }
        if (self.is_owner() || self == Seat::Desk)
            && let Some(voice) = &parts.voice
        {
            let offers = voice.offers();
            if offers.audio || offers.text {
                capabilities.push("voice");
                capabilities.push("voiceDirectCalls");
                capabilities.push(crate::voice::LISTEN_WHILE_THINKING);
            }
            if offers.text {
                capabilities.push("voiceTextInput");
            }
            if offers.front {
                capabilities.push(crate::voice::VOICE_FRONT);
            }
        }
        capabilities
    }

    pub fn permits_sub(self, target: &Target) -> bool {
        // Read by the seats that may inspect or answer remote work.
        if matches!(
            target,
            Target::View(
                ViewName::ComputerAccess
                    | ViewName::DeskAsks
                    | ViewName::DeskAnswers
                    | ViewName::SpaceMembers
            )
        ) {
            return matches!(self, Seat::Desk | Seat::PhoneOwner | Seat::DesktopOwner);
        }
        match self {
            Seat::Desk | Seat::Owner | Seat::PhoneOwner | Seat::DesktopOwner => true,
            Seat::Link => false,
            // A teammate's schedules are a read of one list, not the room
            // stream they are kept on, which also carries every setting.
            // A thread between two teammates is read the way a tape is: the
            // phone already reads the marker for it on either tape, and the
            // thread holds what was said, never a setting. A subagent's run
            // is the same: its line is on the tape, and the run holds the
            // task, its steps and what it said.
            Seat::Phone => {
                !matches!(target, Target::Tape(id) if !phone_may_read_tape(id))
                    && match target {
                        Target::ThreadId(thread) => phone_may_read(thread),
                        _ => matches!(
                            target,
                            Target::Tape(_)
                                | Target::Thread(_)
                                | Target::Run(_)
                                | Target::Side(_)
                                | Target::View(ViewName::Roster)
                                | Target::Schedules(_)
                                | Target::Inbox(_)
                                | Target::Loops(_)
                        ),
                    }
            }
        }
    }
}

/// What a phone is told when it answers a card only the desk answers.
pub(super) const DESK_ONLY: &str =
    "A new outside source is approved at your desk. Answer this card there.";

/// What an owner phone is told when it asks for the desk-only set.
pub(super) const AT_A_DESK: &str = "Do this at a desk.";

/// What an owner paired before kinds (0.53) is told when it asks for what
/// is new in 0.53: a computer pairs again with a desktop invitation.
pub(super) const PAIR_AGAIN: &str = "Desk only, or pair again.";

/// The capability of a seat that has the link commands of 0.52.
pub(super) const DESK_LINKS: &str = "deskLinks";
/// The capability of a seat that makes desktop and desk invitations.
pub(super) const DESK_INVITATIONS: &str = "deskInvitations";
/// The capability of the seat that looks for desks on its network.
pub(super) const DESK_DISCOVERY: &str = "deskDiscovery";

/// The capability of an owner's seat on a desk that has a member list.
pub(super) const SPACE_MEMBERS: &str = "spaceMembers";
/// The capability of a seat that may subscribe to `ViewName::SpaceMembers`.
pub(super) const SPACE_MEMBERS_PUSH: &str = "spaceMembersPush";
/// The capability of the Space's own phone at a desktop that can sign its
/// leaving (`spaces.leave_phone`).
pub(super) const SPACE_LEAVE: &str = "spaceLeave";
/// The capability of a seat whose desk keeps `SpaceSetting`'s settings for
/// its Space: `settings.update` and `spaces.rename` there change them for
/// every desk of the Space. A desk that does not say it keeps them as its
/// own.
pub(super) const SPACE_SETTINGS: &str = "spaceSettings";

/// The capabilities a seat from another device keeps only while the Space
/// holds its device as the person's own phone or one of its desktops
/// (`Phone::owns_work`, rechecked at each hello): what it would answer or
/// change is the Space's, and its grant alone is not proof of that.
pub(super) fn owner_of_the_space(capability: &str) -> bool {
    [DESK_TAGS, DESK_WORK, DESK_ASKS, SPACE_SETTINGS, SPACE_LEAVE].contains(&capability)
}

/// What a seat that may not set "Teammates on other desks can work here"
/// is told.
pub(super) const WORK_AT_THE_DESK: &str =
    "Change this from a desktop of the Space or from your own phone.";

/// What a seat that may not answer a teammate's ask to work here is told.
pub(super) const ANSWER_AS_OWNER: &str =
    "Answer this from a desktop of the Space or from your own phone.";

/// The capability of a seat that reads and answers the cards of teammates
/// on other desks asking to work on this one.
pub(super) const DESK_ASKS: &str = "deskAsks";

/// The capability of a seat that may also set this desk's "Teammates on
/// other desks can work here" (`desks.work`, answered `DeskWork`), read
/// its Recent activity a page at a time (`desks.activity`) and who
/// answered each card (`deskAnswers`), on a desktop or a server alike.
pub(super) const DESK_WORK: &str = "deskWork";
pub(super) const DESK_TAGS: &str = "deskTags";

/// What a seat away from the desk is told of discovery.
pub(super) const ON_THAT_COMPUTER: &str = "Do this on that computer.";

/// Discovery's commands (task-606): the local desk's own seat alone.
pub(super) fn local_desk_only(command: &Command) -> bool {
    matches!(
        command,
        Command::RemoteConfirm {
            join_space: true,
            ..
        } | Command::DesksDiscover { .. }
            | Command::DesksLinkFound { .. }
            | Command::DesksLinkSettle { .. }
    )
}

/// An owner's command set, before the desk-only set: the desk's, but for
/// what only a linked desk sends, a backup and an agent's sign-in, which a
/// paired desktop alone is given back.
fn owner_command(command: &Command) -> bool {
    !federation_command(command) && !backup_command(command) && !agent_sign_in(command)
}

/// What of the desk-only set is new in 0.53, which an owner paired before
/// kinds was never given: making a desktop or desk invitation, confirming a
/// claim of one, linking by one, Spaces and the link relay policy.
/// Everything else in the desk-only set
/// (linking over an owner seat, unlinking, a link's switches and name, and
/// the outside-source card's answer) an owner had in 0.52, and keeps
/// (task-606, version floor).
pub(super) fn new_in_053(command: &Command) -> bool {
    matches!(
        command,
        Command::RemotePairing {
            kind: Some(PairKind::Desktop | PairKind::Desk),
            ..
        } | Command::RemoteConfirm { .. }
            | Command::RemoteRelay {
                links_relay_only: Some(_),
                ..
            }
            | Command::SpacesStatus {}
            | Command::SpacesChatMove { .. }
            | Command::SpacesComputers {}
            | Command::SpacesPlacement { .. }
            | Command::SpacesPlace { .. }
            | Command::SpacesStopHosted { .. }
            | Command::SpacesResumeHosted { .. }
            | Command::SpacesTools {}
            | Command::SpacesShareTool { .. }
            | Command::SpacesRename { .. }
            | Command::SpacesLeave { .. }
            | Command::SpacesLeavePhone { .. }
            | Command::SpacesPairPhone { .. }
            | Command::SpacesRemove { .. }
            | Command::SpacesSetComms { .. }
            | Command::DesksLinkWith { .. }
    )
}

/// The desk-only set (A.3): what changes who reaches this desk, or how it
/// meets another, which only the desk itself or a paired desktop does.
/// Making a desktop or desk invitation, confirming a claim of one, linking,
/// unlinking and every switch of a link, and answering a teammate's
/// proposal of a standing outside source.
pub(super) fn desk_only(command: &Command) -> bool {
    matches!(
        command,
        Command::RemotePairing {
            kind: Some(PairKind::Desktop | PairKind::Desk),
            ..
        } | Command::RemoteConfirm { .. }
            | Command::RemoteRelay {
                links_relay_only: Some(_),
                ..
            }
            | Command::DesksLink { .. }
            | Command::SpacesComputers {}
            | Command::SpacesPlacement { .. }
            | Command::SpacesPlace { .. }
            | Command::SpacesStopHosted { .. }
            | Command::SpacesResumeHosted { .. }
            // Which of its servers a desk shares with the Space.
            | Command::SpacesTools {}
            | Command::SpacesShareTool { .. }
            | Command::SpacesRename { .. }
            | Command::SpacesLeave { .. }
            | Command::SpacesPairPhone { .. }
            // Who is in the Space, and whether its desks' teammates reach
            // each other: the desk's or a member desktop's, never a phone's.
            | Command::SpacesRemove { .. }
            | Command::SpacesSetComms { .. }
            | Command::DesksLinkWith { .. }
            | Command::DesksLinkAccept { .. }
            | Command::DesksUnlink { .. }
            | Command::DesksRename { .. }
    ) || answers_desk_only_card(command)
}

/// What a companion, and a grant that does not say what it is, are told when
/// they ask to sign an agent in.
pub(super) const SIGN_IN_AT_THE_DESK: &str = "Sign in at the desk.";

/// An agent's sign-in with no teammate on it (`driver/acp/signin.rs`), which
/// the desk's own seat, a paired desktop's and the owner's phone's run.
fn agent_sign_in(command: &Command) -> bool {
    matches!(
        command,
        Command::BackendAuthStart { .. }
            | Command::BackendAuthPoll { .. }
            | Command::BackendAuthInput { .. }
            | Command::BackendAuthReturn { .. }
            | Command::BackendAuthCancel { .. }
    )
}

/// What a companion is told when it names a file by its path on the desk.
pub(super) const OWN_UPLOADS: &str =
    "A phone attaches only files it uploaded: send them with mobile.prompt.";

/// What a companion is told when it asks to move a teammate to another agent.
pub(super) const AGENT_AT_THE_DESK: &str =
    "Change which agent a teammate runs on at your desk or on the owner phone.";

/// Whether `command` answers a teammate's proposal of a standing outside
/// source (`propose_inbound`), in the main conversation or a work thread.
/// Its yes adds a grant that lets something outside Hotline reach the team,
/// so it is the desk's to give, as adding a source with `inbound.add` is
/// (`docs/security.md`, Inbound sources); a phone sees the card and may not
/// answer it either way.
fn answers_desk_only_card(command: &Command) -> bool {
    let action_id = match command {
        Command::HumanAnswer { action_id, .. } => action_id,
        Command::ThreadAnswer {
            answer: crate::contract::ThreadAnswer::Human { action_id, .. },
            ..
        } => action_id,
        _ => return false,
    };
    action_id.starts_with(crate::session::INBOUND_SOURCE_CARD)
}

/// Whether `command` hands the teammate files by their path on the desk.
/// The desk opens such a path itself, outside any teammate's wall, so naming
/// one is the authenticated desk's: a phone attaches only what it uploaded,
/// by the ids `mobile.prompt` resolves among this phone's own uploads
/// (`remote/attachments.rs`), never a path it chose. An empty list attaches
/// nothing.
fn attaches_by_path(command: &Command) -> bool {
    match command {
        Command::SidePrompt { attachments, .. }
        | Command::ThreadPrompt { attachments, .. }
        | Command::SessionPrompt { attachments, .. } => {
            attachments.as_ref().is_some_and(|files| !files.is_empty())
        }
        _ => false,
    }
}

/// What a seat away from the desk is told when it asks for a backup.
pub(super) const BACKUP_AT_THE_DESK: &str = "Backups are made on the desk's own computer: in Hotline there, or with hotline backup and hotline restore.";

/// A backup's commands, which name files on the desk's own disk.
fn backup_command(command: &Command) -> bool {
    matches!(
        command,
        Command::BackupCreate { .. }
            | Command::BackupInspect { .. }
            | Command::BackupStatus {}
            | Command::BackupRelease {}
    )
}

/// The commands only a linked desk sends.
fn federation_command(command: &Command) -> bool {
    matches!(
        command,
        Command::FederationRoster { .. }
            | Command::FederationDeliver { .. }
            | Command::FederationUnlink {}
            | Command::FederationMcp { .. }
            | Command::FederationMembers { .. }
    )
}

/// The `thread.*` commands a companion may run, each as what it already may do
/// with the same thing under the older name: the person speaks to a teammate
/// from the phone through `mobile.prompt`, so `thread.prompt` is for a work
/// thread only; a pair raises no card, so there is none there for it to
/// answer; a job is cancelled, and its firing stopped,
/// only where `schedule.cancel` is run; and a thread it could not subscribe to it
/// cannot page, under either name (`thread.page`, or `tape.page` for a DM).
/// `thread.list` leaves out what it could not read.
fn phone_thread_command(command: &Command) -> bool {
    match command {
        Command::ThreadPrompt { thread, .. } => thread.kind == ThreadKind::Side,
        Command::ThreadAnswer {
            answer: crate::contract::ThreadAnswer::Credential(_),
            ..
        } => false,
        Command::ThreadAnswer { thread, .. } => thread.kind != ThreadKind::Pair,
        // Closing a job cancels it, which `schedule.cancel` never let a
        // companion do, and stopping its firing is the same owner's call.
        Command::ThreadClose { thread } | Command::ThreadCancel { thread, .. } => {
            thread.kind != ThreadKind::Job
        }
        // Looping a colleague into a work thread is the person's own grant,
        // which the phone gives as the desk does.
        Command::ThreadLoopIn { thread, .. } => thread.kind == ThreadKind::Side,
        Command::ThreadPage { thread, .. } => phone_may_read(thread),
        // Older lines of a tape the phone already reads, by the same rule
        // as its subscription and `thread.page` on the DM.
        Command::TapePage { persona_id, .. } => phone_may_read_tape(persona_id),
        Command::ClientHello { .. }
        | Command::ThreadList { .. }
        | Command::ThreadOpen { .. }
        | Command::ThreadPark { .. }
        | Command::ThreadContinue { .. } => true,
        _ => false,
    }
}

/// Whether a companion may read this thread: the way it reads a tape, a pair,
/// a work thread, a run and a job, but never the voice dispatcher's tape, and never a
/// call, which is a voice surface it is not seated on.
pub(super) fn phone_may_read(thread: &crate::contract::ThreadId) -> bool {
    match thread.kind {
        ThreadKind::Dm => phone_may_read_tape(&thread.key),
        ThreadKind::Call => false,
        ThreadKind::Side | ThreadKind::Pair | ThreadKind::Run | ThreadKind::Job => true,
    }
}

/// Whether a companion may open the tape named `id`, to subscribe to it or
/// page it (`{"tape"}`, `{"threadId"}` on a DM, `tape.page`, `thread.page`):
/// one a teammate's id could name, and not the voice dispatcher's under any
/// spelling the disk would open as it. A teammate on a linked desk has no
/// tape here (`Room::try_write_value`), so its node-qualified id, which
/// carries a `/`, names nothing a phone reads. The name is a file name, and a case-insensitive disk (APFS,
/// NTFS) opens `Voice-Dispatcher` as `voice-dispatcher`, as Windows does
/// `voice-dispatcher.` or an 8.3 short name; a teammate's id is ASCII
/// letters, digits, `-` and `_` (`valid_persona_id`), so a name outside that
/// is no teammate's, and the ban is checked without case.
fn phone_may_read_tape(id: &str) -> bool {
    crate::paths::valid_persona_id(id) && !id.eq_ignore_ascii_case(VOICE_DISPATCHER)
}

/// The historical tape of the voice dispatcher, which no seat away from the
/// desk reads (`docs/security.md`, Voice calls).
pub(super) const VOICE_DISPATCHER: &str = "voice-dispatcher";
