import type {
	Aside,
	AvatarPreview,
	BackupMade,
	BackupStatus,
	BackupSummary,
	BackendChoice,
	BrowserSnapshot,
	BrowserView,
	CatalogModel,
	ChapterSummary,
	Command,
	ComputerCapacity,
	ComputerReleases,
	ComputerStatus,
	ConfigChoice,
	CookieHolder,
	CookieLend,
	CookieOffer,
	CookieOfferSites,
	CookieSite,
	CookieSources,
	Credential,
	DeskAccess,
	DeskActivity,
	DeskWork,
	DeskTags,
	SpaceComputers,
	ComputerPlace,
	SpaceTools,
	HomeStatus,
	HomeChat,
	HomePlan,
	DeskDiscovery,
	DeskLink,
	Space,
	SpaceAsk,
	SpaceComing,
	SpacePhoneComing,
	SpaceMembersAnswer,
	SpaceRemoval,
	EffortChoices,
	FileChunk,
	FoundInvitation,
	FoundLink,
	GlobalSearchHit,
	HarnessUpdate,
	HarnessUpdates,
	CapabilityOptions,
	ImagesStatus,
	InboundSource,
	InboxItemDetail,
	InboxView,
	LinkInvited,
	LinkPreview,
	LoginPrompt,
	LoginStatus,
	OpenLoop,
	PasskeyRegistration,
	PeerThreadSummary,
	PairedRelay,
	PairingClaim,
	ProcessOutput,
	Persona,
	PersonaSaved,
	Provider,
	RefusalCode,
	RemoteDevice,
	RemoteStatus,
	SealedPairing,
	RosterEntry,
	RuntimeReport,
	ScheduledJob,
	SessionInfo,
	SecretService,
	SharedSecret,
	SideThreadSummary,
	SkillEntry,
	SpeechModel,
	Target,
	TeammateToolLedger,
	ThreadSearchHit,
	ThreadSummary,
	TranscriptEvent,
	Welcome,
	VoiceCall,
	VoiceStatus,
	VoiceTranscript,
	WebSearchStatus,
} from "./generated/contract";
import { activeDeskId, allDesks, wireFor } from "./desks";

export type { RosterEntry, Target };

/**
 * The window's one way of speaking to the core.
 *
 * Command names and params come from the generated `Command` union, so a
 * name the core does not know, or a field it renamed, is a type error here
 * and at every caller. Results are not generated yet, so they stay in the
 * table below — the only hand-written piece of the command surface.
 */

// ---------------------------------------------------------------------------
// The shapes the core has not exported yet
// ---------------------------------------------------------------------------

/** `search.thread`'s answer: what matched, and whether the index stopped early. */
type ThreadSearchResult = { hits: ThreadSearchHit[]; truncated: boolean };

/** `search.all`'s answer: the same hits, each named with whose tape they came from. */
type GlobalSearchResult = { hits: GlobalSearchHit[]; truncated: boolean };

/** OAuth gateway status; access and refresh tokens never cross this type. */
export type McpOAuthStatus = {
	serverId: string;
	status: "signed_out" | "pending" | "signed_in" | "failed";
	loginId?: string;
	authorizationUrl?: string;
	redirectUri?: string;
	error?: string;
};

// ---------------------------------------------------------------------------
// The command surface
// ---------------------------------------------------------------------------

export type CommandName = Command["cmd"];

type Params<N extends CommandName> = Extract<Command, { cmd: N }> extends {
	params: infer P;
}
	? P
	: Record<string, never>;

/**
 * What each command answers. The core does not generate result types yet, so
 * this table is the window's one remaining spelling of the reply.
 */
type Results = {
	"voice.status": VoiceStatus;
	"voice.call_start": VoiceCall;
	"voice.utterance": null;
	"voice.text": null;
	"voice.audio": null;
	"voice.listen": null;
	"voice.partial": null;
	"voice.front_audio": null;
	"voice.front_barge": null;
	"voice.interrupt": null;
	"voice.input_state": null;
	"voice.hold": null;
	"voice.call_end": null;
	"voice.models": SpeechModel[];
	"voice.model_install": SpeechModel[];
	"voice.model_cancel": SpeechModel[];
	"voice.model_remove": SpeechModel[];
	"voice.transcribe": VoiceTranscript;
    "remote.status": RemoteStatus;
    "remote.configure": RemoteStatus;
    "remote.devices": RemoteDevice[];
    "remote.revoke": RemoteStatus;
    "remote.relay": RemoteStatus;
	/** The servers this computer is paired with only as a relay, chosen with `remote.relay`. */
	"remote.relays": PairedRelay[];
    "remote.public_url": RemoteStatus;
    "remote.pairing": SealedPairing | RemoteDevice | PairingClaim | null;
	/** The person's answer to who claimed a desktop or desk invitation. */
	"remote.confirm": null;
	/** The desks this one is linked with (ADR 0003), and how each link is doing. */
	"spaces.status": Space | null;
	"spaces.move": HomePlan | HomeStatus | string;
	/** This desk's Space, the computers still on their way into it, and the desktops asking this one into theirs. */
	"spaces.setup": { space: Space | null; upgraded: boolean; coming: SpaceComing[]; asks: SpaceAsk[]; phones: SpacePhoneComing[] };
	"spaces.bring": null;
	"spaces.phones": null;
	"spaces.answer": null;
	/** One desktop's desk to another's, never sent by a window. */
	"spaces.join": string;
	"spaces.releaseStarter": null;
	"spaces.rename": Space;
	"spaces.leave": null;
	"spaces.leave_phone": null;
	"spaces.pair_phone": SealedPairing;
	/** The Space's member list and the signed records behind it; null on an ungrouped desk. */
	"spaces.members": SpaceMembersAnswer | null;
	/** With `dryRun`, who would leave with the member and who it added would stay. */
	"spaces.remove": SpaceRemoval | null;
	"spaces.set_comms": null;
	"spaces.chatMove": HomeChat | null;
	"spaces.computers": SpaceComputers;
	"spaces.placement": ComputerPlace;
	"spaces.place": PersonaSaved;
	"spaces.stopHosted": null;
	"spaces.resumeHosted": null;
	/** Settings → Tools → the Space: this desk's servers, whom it shares them with, and other desks' shared with teammates here. */
	"spaces.tools": SpaceTools;
	"spaces.shareTool": null;
	"desks.access": DeskAccess;
	/** "Teammates on other desks can work here": read, and set when `mode` is given; who last chose it and when, where the desk recorded it. */
	"desks.work": DeskWork;
	"desks.tags": DeskTags;
	/** The answer to a teammate's ask to work on this desk. The first answer wins. */
	"desks.answer": null;
	/** A page of the desk's Recent activity, newest first. */
	"desks.activity": DeskActivity;
	"desks.archive": { id: string; name: string; archivedAt: number }[];
	"desks.stop": null;
	"desks.links": DeskLink[];
	"desks.link": DeskLink;
	/** A link made by a desk invitation, waiting on that desk's yes to the code. */
	"desks.link_with": LinkInvited;
	"desks.link_accept": { deskId: string; name: string };
	/** A look for desks on this computer's network: what it heard so far, and whether it still listens. The desk's own window only. */
	"desks.discover": DeskDiscovery;
	/** A link claimed from a found desk: the code to type on that desk. */
	"desks.link_found": FoundInvitation;
	/** With no `yes`, whether that desk took the code; yes opens the link, no deletes it. */
	"desks.link_settle": FoundLink | null;
	"desks.unlink": null;
	/** The link renamed here, as `desks.links` lists it. */
	"desks.rename": DeskLink;
	/** Only a linked desk's channel sends these; the window never does. */
	"federation.roster": null;
	"federation.deliver": null;
	"federation.unlink": null;
	"federation.members": null;
	"federation.mcp": never;
    "agent.auth.start": { id: string };
    "agent.auth.poll": { state: "running" | "succeeded" | "failed"; output: string; error?: string };
    "agent.auth.input": null;
    "agent.auth.cancel": null;
	/** An agent signed in from its row in the switcher, no teammate on it. */
	"backend.auth.start": { id: string };
	/**
	 * `method` once chosen: the agent's own login in the browser, or in the
	 * private terminal. `open`, said once and only by a desk on another
	 * computer: the address the login asked a browser to open, for this one's.
	 * `code`, with it: what to type there, when nothing has to come back.
	 */
	"backend.auth.poll": { state: "running" | "succeeded" | "failed"; output: string; error?: string; method?: "agent" | "terminal" | "api-key"; open?: string; code?: string; confirming?: boolean };
	/** The address that browser came back to, for the login to take. */
	"backend.auth.return": null;
	"backend.auth.input": null;
	"backend.auth.cancel": null;
	"persona.create": Persona;
	/** The record as written, and who now hands it work further unasked when the change grew its access. */
	"persona.update": PersonaSaved;
	"persona.delete": null;
	/** Archived: kept whole, on no roster, at no work, until restored. */
	"persona.archive": null;
	"persona.restore": null;
	"collaboration.revoke": null;
	"persona.pin": string[];
	/** The desk's order of its team, as it now stands. */
	"persona.arrange": string[];
	/** The desk's lead id, or null when it has none. */
	"persona.lead": string | null;
	"settings.update": Record<string, unknown>;
	"images.status": ImagesStatus;
	/** Each web search provider, on or off at the desk and whether a key is saved; never the key. */
	"websearch.status": WebSearchStatus;
	"websearch.set_enabled": WebSearchStatus;
	"websearch.set_key": WebSearchStatus;
	"websearch.set_url": WebSearchStatus;
	"link.preview": LinkPreview | null;
	/** A site's icon as a `data:` URL the desk fetched and keeps. */
	"link.icon": string | null;
	ping: null;
	"capabilities.options": CapabilityOptions;
	"credential.create": Credential;
	"credential.rename": Credential;
	"session.set_backend": SessionInfo;
	"credential.login": LoginPrompt;
	"credential.login_cancel": null;
	"credential.connect_local": Credential;
	"credential.custom_save": Credential;
	"credential.custom_models": string[];
	"credential.login_status": LoginStatus;
	"credential.refresh_models": CatalogModel[];
	"credential.revoke": null;
	"credential.delete": null;
	"credential.list": Credential[];
	"mcp.auth_start": McpOAuthStatus;
	"mcp.auth_callback": McpOAuthStatus;
	"mcp.auth_status": McpOAuthStatus;
	"mcp.auth_reconnect": McpOAuthStatus;
	"mcp.auth_sign_out": null;
	"mcp.secret_set": null;
	"backends.list": BackendChoice[];
	"harness.updates": HarnessUpdates;
	"harness.updates.check": HarnessUpdates;
	"harness.update": HarnessUpdate;
	"skills.list": SkillEntry[];
	"skills.add": SkillEntry;
	"skills.remove": null;
	"skills.offer": SkillEntry;
	"providers.list": Provider[];
	"models.list": ConfigChoice[];
	"models.catalog": CatalogModel[];
	"models.manual_set": CatalogModel[];
	"models.efforts": EffortChoices;
	"session.start": SessionInfo;
	"session.stop": null;
	"session.retry": null;
	"session.prompt": null;
	"mobile.prompt": { state: "accepted" | "unknown" };
	"mobile.attachment": { offset: number; complete: boolean };
	"mobile.push_register": null;
	"mobile.persona_create": Persona;
	"mobile.persona_update": Persona;
	"mobile.persona_access": Persona;
	"mobile.persona_computer": Persona;
	"session.cancel": null;
	"process.stop": null;
	/** Answers at once; the reading arrives on the teammate's `session.planUsage`. */
	"plan.refresh": null;
	"process.output": ProcessOutput;
	"session.set_model": SessionInfo;
	"session.set_mode": SessionInfo;
	"session.set_config": SessionInfo;
	"session.answer_permission": null;
	"teammates.exchange_resume": null;
	"teammate.quiet_resume": null;
	"teammate.quiet_stop": null;
	"teammates.exchange_stop": null;
	"human.answer": null;
	"search.thread": ThreadSearchResult;
	/** Older lines of a tape than its window, oldest first. */
	"tape.page": { events: TranscriptEvent[]; more: boolean };
	"search.all": GlobalSearchResult;
	/** One part of a file a teammate sent, by its message. */
	"file.read": FileChunk;
	/** One part of a teammate's picture, by the hash on its record. */
	"avatar.read": FileChunk;
	"avatar.generate": null;
	/** The face a teammate made with this seed is given, drawn by the desk. */
	"avatar.preview": AvatarPreview;
	"files.browse": {
		path: string;
		parent: string | null;
		entries: { name: string; path: string; directory: boolean; size: number }[];
	};
	"files.mkdir": { path: string };
	"files.download": Omit<FileChunk, "next"> & { next: number | null };
	"files.upload_start": { uploadId: string; offset: number; path: string };
	"files.upload_chunk": { offset: number };
	"files.upload_finish": { path: string; size: number };
	"files.upload_cancel": null;
	"chapter.list": ChapterSummary[];
	"chapter.start_fresh": ChapterSummary;
	"chapter.resume": ChapterSummary;
	"backup.create": BackupMade;
	"backup.inspect": BackupSummary;
	"backup.status": BackupStatus;
	"backup.release": BackupStatus;
	"teammate.tools": TeammateToolLedger | null;
	"schedule.create": ScheduledJob;
	"schedule.list": ScheduledJob[];
	"schedule.cancel": null;
	"schedule.set_quiet": null;
	"peers.list": PeerThreadSummary[];
	/** The new thread, already running its first turn. */
	"side.start": SideThreadSummary;
	"side.prompt": null;
	"side.cancel": null;
	"side.archive": null;
	/** A parked or archived thread, back with an agent. */
	"side.continue": SideThreadSummary;
	/** Live threads first, then parked, then archived, each newest first. */
	"side.list": SideThreadSummary[];
	"side.answer_permission": null;
	/** How many bubbles that receipt actually moved. */
	"peers.mark_read": number;
	/** What this core can do for the seat; declares `threads2` when it names it. */
	"client.hello": { capabilities: string[] };
	/** Every kind of thread as one list: live first, then parked, then closed. */
	"thread.list": ThreadSummary[];
	/** The new work thread, already running its first turn. */
	"thread.open": ThreadSummary;
	"thread.prompt": null;
	"thread.cancel": null;
	"thread.park": null;
	"thread.close": null;
	/** The thread, live again. */
	"thread.continue": ThreadSummary;
	"thread.answer": null;
	/** Older lines of any thread than its window, oldest first. */
	"thread.page": { events: TranscriptEvent[]; more: boolean };
	/** What a teammate's threads told it without telling the person, newest first. */
	"aside.list": Aside[];
	/** The person has seen them: the row's `asidesNew` goes. */
	"aside.seen": null;
	/** A teammate's inbox: open, closed, what it sent, and its unread count. */
	"inbox.list": InboxView;
	/** One item with its receipts, and the items that answer it. */
	"inbox.item": InboxItemDetail;
	/** One teammate's living open loops in display order. */
	"loops.list": OpenLoop[];
	/** Dismisses one open loop, returning its archived record. */
	"loops.dismiss": OpenLoop;
	/** The colleague has an item in its inbox, and its answer is heard in the thread. */
	"thread.loop_in": null;
	/** The desk's inbound sources, oldest first. */
	"inbound.list": InboundSource[];
	"inbound.add": InboundSource;
	"inbound.update": InboundSource;
	"inbound.remove": null;
	"computer.capacity": ComputerCapacity;
	"computer.runtimes": RuntimeReport[];
	"computer.releases": ComputerReleases;
	"computer.releases.check": ComputerReleases;
	"computer.status": ComputerStatus;
	"browser.snapshot": BrowserSnapshot;
	/** Taking a teammate's desk browser over from away, and handing it back: the browser then. */
	"browser.take_over": BrowserView | null;
	"browser.hand_back": BrowserView | null;
	/** The person's input from away, and the page pictured after it. */
	"browser.input": BrowserSnapshot | null;
	"browser.step": BrowserSnapshot | null;
	"browser.go": BrowserSnapshot | null;
	/** Visit anyway: the certificate the last load was refused for is let through, and the page pictured once it loads. */
	"browser.visit_anyway": BrowserSnapshot | null;
	"computer.start": null;
	"computer.stop": null;
	"computer.remove": null;
	"computer.update": null;
	"computer.restart": null;
	"computer.migration.answer": null;
	/** The person's cookies shared with a teammate, a row a site. */
	"computer.cookies.lends": CookieLend[];
	/** The sites the switched-on sources are signed into; names only. */
	"computer.cookies.lendable": CookieOfferSites;
	"computer.cookies.lend": CookieLend;
	"computer.cookies.lend.set": CookieLend;
	"computer.cookies.sources": CookieSources;
	"computer.cookies.source.set": CookieSources;
	"computer.cookies.holders": CookieHolder[];
	/** The local addresses a teammate's desk browser may always open, as host:port. */
	"browser.local.list": string[];
	/** The list once one is taken back. */
	"browser.local.remove": string[];
	"computer.cookies.push": CookieSite[];
	"computer.cookies.offers": CookieOffer[];
	"computer.cookies.sites": CookieOfferSites;
	"computer.cookies.answer": null;
	"computer.cookies.remove": null;
	/** Names, kinds and what each is for; never a value. */
	"secrets.capture.answer": null;
	"secrets.list": SharedSecret[];
	"secrets.use.set": SharedSecret;
	"secrets.use.answer": null;
	"secrets.set": SharedSecret;
	"secrets.used_with.set": SharedSecret;
	/** The services a key can be used with, and the prefixes that suggest each. */
	"secrets.services": SecretService[];
	"secrets.login.set": SharedSecret;
	"secrets.delete": null;
	/** Where the making of a teammate's passkey stands. */
	"secrets.passkey.register": PasskeyRegistration;
	"secrets.passkey.registration": PasskeyRegistration;
	"secrets.passkey.answer": PasskeyRegistration;
	"secrets.passkey.cancel": null;
	"desk.looking": null;
	welcome: Welcome;
};

/** Every command the window may send, with what it sends and what it gets back. */
export type Commands = {
	[N in CommandName]: { params: Params<N>; result: Results[N] };
};

/**
 * What arrives on a subscription. `snapshot` lands exactly once, before any
 * event; `event` carries one item, which supersedes an earlier item with the
 * same id, because every stream is folded by id. `ephemeral` is a frame that
 * was never written down — a streaming delta — and `removed` is a tombstone.
 */
export type Handlers<Item, Ephemeral = never> = {
	/**
	 * The whole of what is watched: a list, or for a view sent whole (`{"inbox": id}`) the one object, as it came.
	 * `more` is true when the desk left a thread's older lines out to keep the snapshot within its budget; a desk
	 * before that budget never says so.
	 */
	snapshot(items: Item[], more?: boolean): void;
	event(item: Item): void;
	ephemeral?(frame: Ephemeral): void;
	removed?(id: string): void;
	/** The desk would not open it, and why; it is asked for again when the connection next opens. */
	refused?(reason: string): void;
};

// ---------------------------------------------------------------------------
// The door the shell opened for us
// ---------------------------------------------------------------------------

declare global {
	interface Window {
		__hotlineDesk?: {
			platform: string;
			origin: string;
			token: string;
			version?: string;
			dataDir?: string;
			computerImage?: string;
		};
	}
}

/**
 * `outdated` is a core that did not take this window's `threads2` declaration:
 * it would answer the window's subscriptions with shapes it cannot read, so the
 * socket is not opened for them.
 */
export type Connection = "connecting" | "open" | "closed" | "outdated";

/** What a desk's hello says it is: a headless `hotline serve`, or a person's desktop app. */
export type RemoteKind = "server" | "desktop";

type Pending = { resolve(value: unknown): void; reject(error: Error): void };

type RosterCatalogs = Pick<RosterEntry["session"], "models" | "slashCommands">;

type Live = {
	rosterCatalogs: Map<string, RosterCatalogs> | undefined;
	target: Target;
	handlers: Handlers<unknown, unknown>;
};

/** Only catalogs are patches; every other field still replaces the old row. */
function restoreRosterCatalogs(sub: Live, item: unknown): unknown {
	if (!sub.rosterCatalogs) return item;
	const row = item as RosterEntry;
	const previous = sub.rosterCatalogs.get(row.persona.id);
	const catalogs = {
		models: row.session.models ?? previous?.models ?? [],
		slashCommands: row.session.slashCommands ?? previous?.slashCommands ?? [],
	};
	sub.rosterCatalogs.set(row.persona.id, catalogs);
	return { ...row, session: { ...row.session, ...catalogs } };
}

/** What this window reads beyond what every desk sends: see `client.hello` in docs/wire.md. */
const THREADS2 = "threads2";

/** A core from before `client.hello` refuses it as a command it cannot read (`wire/commands.rs`). */
const TOO_OLD = /unknown (variant|command) `?client\.hello/;

/** How long to wait before asking a core that said it is too old again: as long as a desk's slow redial (`remote/backoff.rs`). */
const OUTDATED_RETRY_MS = 5 * 60_000;

/** How long to wait before dialling again, growing with each failure. */
const BACKOFF_MS = [250, 500, 1_000, 2_000, 4_000, 8_000];

/** Where one desk answers: the local Door, or the shell's bridge to a remote desk. */
export type Endpoint = { origin: string; token: string };

/** One desk's connection. The window holds one per desk; see desks.ts. */
/**
 * A command the socket dropped under: it was sent, so the core may have run
 * it. Told apart by type, not by its words.
 */
export class Dropped extends Error {
	constructor() {
		super("The connection to Hotline dropped.");
		this.name = "Dropped";
	}
}

/**
 * A command the desk refused. `message` is its sentence; `code`, when the
 * desk gave one, says why, so a caller acts on the type and never matches
 * the words. `rule`: the desk refused it by one of its rules, and the
 * sentence is the message to show as it stands.
 */
export class Refused extends Error {
	constructor(
		message: string,
		readonly code?: RefusalCode,
	) {
		super(message);
		this.name = "Refused";
	}
}

export class Wire {
	private socket: WebSocket | null = null;
	private closed = false;
	private nextId = 1;
	private readonly pending = new Map<number, Pending>();
	private readonly live = new Map<number, Live>();
	private readonly watchers = new Set<(state: Connection) => void>();
	private failures = 0;
	private retry: ReturnType<typeof setTimeout> | null = null;
	private state: Connection = "closed";
	/** The core refused or ignored `threads2` on the socket that last dropped. */
	private outdated = false;
	/**
	 * What the desk said it runs (`agents`, `relay`; ADR 0006) in the hello a
	 * served desk sends its owner first on every session. The local Door sends
	 * none, and neither does an older server: null is "not said".
	 */
	private said: string[] | null = null;
	/** The version the same hello names, for its owner only: null where none was said (the local Door, an older server). */
	private told: string | null = null;
	/**
	 * What kind of desk the same hello said this is, for its owner only: a
	 * headless `server`, or a person's `desktop` app. Null until a hello says,
	 * and for the local Door. Kept across a redial: a desk does not change
	 * kind, and its words should not flicker while it reconnects.
	 */
	private kind: RemoteKind | null = null;
	/**
	 * What the desk's answer to this socket's `client.hello` said this seat
	 * may do (`browserDrive`, `browserVisitAnyway`). A seat is the socket's,
	 * so a new socket starts with nothing until its own hello is answered.
	 */
	private granted: readonly string[] = [];

	constructor(private readonly endpoint: Endpoint) {}

	/** Opens the socket, and keeps it open until `close`: for as long as the window lives, or the desk stays in it. */
	connect(): void {
		// A paired desk whose bridge has not started has no endpoint yet; the
		// shell's next list names one, and a fresh connection dials it.
		if (this.closed || this.socket || this.endpoint.origin === "") return;
		this.setState("connecting");
		const socket = new WebSocket(`${this.endpoint.origin}/ws?token=${encodeURIComponent(this.endpoint.token)}`);
		this.socket = socket;

		socket.onopen = () => {
			this.said = null;
			this.told = null;
			this.granted = [];
			// The window reads `threads2`: links and one delta for every kind
			// of thread. The core reads the declaration as each frame is made,
			// so it is made, and answered, before anything subscribes.
			const ready = () => {
				if (this.socket !== socket) return;
				// A socket counts as a connection once the desk has answered its hello. Opening is
				// not enough: the shell's bridge to a remote desk always opens, and a window that
				// started over at the first wait each time it did dialled a desk that was gone a few
				// times a second (owner, 2026-12-08).
				this.failures = 0;
				this.outdated = false;
				// A subscription belongs to the window, not to the socket that
				// happened to carry it: everything still on screen is asked for
				// again, and each one answers with a fresh snapshot. Asked for
				// before the state says open, so a watcher that subscribes on
				// hearing "open" is sent once, by subscribe, and not again here:
				// the desk refuses a second ask under an id it has open
				// (task-581).
				for (const [id, sub] of this.live) this.send({ id, sub: sub.target });
				this.setState("open");
			};
			// A core that answers the hello without `threads2`, or cannot read the
			// hello at all, cannot send what the window reads: the connection is
			// not opened to replay subscriptions it would answer with empty views,
			// and the window says it needs a newer core. Only a core's own answer
			// says that. A hello that failed for any other reason (the socket
			// dropped, the shell's bridge saying a remote desk is unreachable) is
			// a connection that did not come up, and is dialled again: read as
			// "outdated", it put "needs a newer Hotline" under the rail of a
			// window newer than everything it talked to (owner, 2026-12-08).
			const refused = (outdated: boolean) => {
				if (this.socket !== socket) return;
				this.outdated = outdated;
				socket.close();
			};
			this.command("client.hello", { capabilities: [THREADS2, "rosterOptions"] }).then(
				(hello) => {
					if (!hello?.capabilities?.includes(THREADS2)) {
						refused(true);
						return;
					}
					// Kept before the state says open, so whoever hears "open" reads them.
					if (this.socket === socket) this.granted = hello.capabilities;
					ready();
				},
				(error: unknown) => refused(error instanceof Error && TOO_OLD.test(error.message)),
			);
		};
		socket.onmessage = (message) => this.receive(message.data);
		socket.onclose = () => this.drop();
		socket.onerror = () => socket.close();
	}

	/** What the desk's hello on this socket said it runs, or null when it said nothing. */
	serves(): string[] | null {
		return this.said;
	}

	/** The Hotline version the desk's hello on this socket named, or null when it named none. */
	deskVersion(): string | null {
		return this.told;
	}

	/** What kind of desk the hello said this is, or null when no hello has said. */
	deskKind(): RemoteKind | null {
		return this.kind;
	}

	/**
	 * Whether the desk's hello on this socket lets this seat do `name`. It
	 * changes only as the connection does, so `onConnection` is when to ask
	 * again.
	 */
	can(name: string): boolean {
		return this.granted.includes(name);
	}

	onConnection(watcher: (state: Connection) => void): () => void {
		this.watchers.add(watcher);
		watcher(this.state);
		return () => this.watchers.delete(watcher);
	}

	command<Name extends CommandName>(
		cmd: Name,
		params: Commands[Name]["params"],
	): Promise<Commands[Name]["result"]> {
		return new Promise((resolve, reject) => {
			const id = this.nextId++;
			this.pending.set(id, { resolve: resolve as (value: unknown) => void, reject });
			if (!this.send({ id, cmd, params })) {
				this.pending.delete(id);
				reject(new Error("Hotline is not connected."));
			}
		});
	}

	/**
	 * Watches a target until the returned function is called. The snapshot is
	 * delivered again after a reconnect, so a handler must be able to replace
	 * what it holds rather than add to it.
	 *
	 * send() is a no-op while the socket is still connecting. Callers that
	 * subscribe from a mount effect (a restored teammate, a thread pane)
	 * must wait for `open` — see watchWhenOpen in tape.ts — because a
	 * subscribe that lands in `live` and is then cleaned up before onopen
	 * is never asked for again.
	 *
	 * It is sent only once the connection is open, that is once the core has
	 * taken the window's hello; before then it waits in `live` for the
	 * connection's opening to ask for it, so no socket is asked for one id
	 * twice.
	 */
	subscribe<Item, Ephemeral = never>(
		target: Target,
		handlers: Handlers<Item, Ephemeral>,
	): () => void {
		const id = this.nextId++;
		this.live.set(id, {
			target, handlers: handlers as Handlers<unknown, unknown>,
			rosterCatalogs: typeof target === "object" && "view" in target && target.view === "roster" ? new Map() : undefined,
		});
		if (this.state === "open") this.send({ id, sub: target });
		return () => {
			if (!this.live.delete(id)) return;
			this.send({ id: this.nextId++, unsub: id });
		};
	}

	/** For good: the desk left the window, or its endpoint changed. Nothing reconnects. */
	close(): void {
		this.closed = true;
		if (this.retry !== null) clearTimeout(this.retry);
		this.retry = null;
		this.live.clear();
		const socket = this.socket;
		this.socket = null;
		socket?.close();
		this.setState("closed");
	}

	// ---------------------------------------------------------------- private

	private setState(next: Connection): void {
		if (this.state === next) return;
		this.state = next;
		for (const watcher of this.watchers) watcher(next);
	}

	private send(frame: unknown): boolean {
		if (this.socket?.readyState !== WebSocket.OPEN) return false;
		this.socket.send(JSON.stringify(frame));
		return true;
	}

	private receive(data: unknown): void {
		if (typeof data !== "string") return;
		const frame = JSON.parse(data) as Record<string, unknown>;

		if (frame["type"] === "hello") {
			const serves = frame["serves"];
			this.said = Array.isArray(serves) ? serves.filter((one): one is string => typeof one === "string") : null;
			const version = frame["version"];
			this.told = typeof version === "string" && version !== "" ? version : null;
			const kind = frame["deskKind"];
			if (kind === "server" || kind === "desktop") this.kind = kind;
			return;
		}

		if (typeof frame["sub"] === "number") {
			const sub = this.live.get(frame["sub"]);
			if (!sub) return;
			if ("snapshot" in frame) {
				const items = frame["snapshot"];
				sub.rosterCatalogs?.clear();
				// A view sent whole (an inbox) is one object, not a list: it is handed on as it came.
				sub.handlers.snapshot(Array.isArray(items) ? items.map((item) => restoreRosterCatalogs(sub, item)) : (items as unknown[]), frame["more"] === true);
			} else if ("event" in frame) sub.handlers.event(restoreRosterCatalogs(sub, frame["event"]));
			else if ("ephemeral" in frame) sub.handlers.ephemeral?.(frame["ephemeral"]);
			else if ("removed" in frame) {
				sub.rosterCatalogs?.delete(frame["removed"] as string);
				sub.handlers.removed?.(frame["removed"] as string);
			}
			return;
		}

		if (typeof frame["id"] !== "number") return;
		const waiting = this.pending.get(frame["id"]);
		if (!waiting) {
			// A subscription's ack shares the command reply's shape and its id.
			// Nothing awaits the yes; the no would otherwise leave an empty
			// screen with no account of why.
			// The refused one stays in `live`, so the connection's next opening
			// asks for it again; until then its reader is told it is not live.
			const sub = this.live.get(frame["id"]);
			if (sub && frame["ok"] === false) {
				const reason = String(frame["error"] ?? "The desk refused it.");
				console.error(`Hotline refused to watch ${JSON.stringify(sub.target)}: ${reason}`);
				sub.handlers.refused?.(reason);
			}
			return;
		}
		this.pending.delete(frame["id"]);
		if (frame["ok"] === true) waiting.resolve(frame["result"] ?? null);
		else
			waiting.reject(
				new Refused(
					String(frame["error"] ?? "The core refused that."),
					typeof frame["code"] === "string" ? (frame["code"] as RefusalCode) : undefined,
				),
			);
	}

	/**
	 * The socket went away. Everything waiting on an answer is told so at
	 * once — a promise that never settles is a button that stays greyed out
	 * forever — and the dial starts again, more slowly each time.
	 */
	private drop(): void {
		this.socket = null;
		this.setState(this.outdated ? "outdated" : "closed");
		for (const waiting of this.pending.values()) {
			waiting.reject(new Dropped());
		}
		this.pending.clear();
		if (this.closed || this.retry !== null) return;
		// A core that said it is too old for this window stays so until it is updated: it is
		// asked again every few minutes, not every few seconds (security review L3).
		const wait = this.outdated ? OUTDATED_RETRY_MS : (BACKOFF_MS[Math.min(this.failures, BACKOFF_MS.length - 1)] ?? 8_000);
		this.failures++;
		this.retry = setTimeout(() => {
			this.retry = null;
			this.connect();
		}, wait);
	}
}

/**
 * The active desk's connection, for everything on screen: the conversation,
 * the teammate pane, settings. Each call reaches the desk that is active at
 * the moment of the call, and a subscription stays with the desk it was
 * made on (its unsubscribe is that desk's). Switching desks remounts what is
 * on screen (App keys it by desk), so nothing keeps talking to the old one.
 * Code that must reach a particular desk, whichever is active, uses
 * `wireFor(deskId)`.
 */
export const wire = {
	/** Connects to every desk the window holds. */
	connect(): void {
		for (const desk of allDesks()) wireFor(desk.id).connect();
	},
	onConnection(watcher: (state: Connection) => void): () => void {
		return activeWire()?.onConnection(watcher) ?? (watcher("closed"), () => {});
	},
	/** Whether the open desk's hello lets this seat do `name` (`Wire.can`); false with none open. */
	can(name: string): boolean {
		return activeWire()?.can(name) ?? false;
	},
	command<Name extends CommandName>(cmd: Name, params: Commands[Name]["params"]): Promise<Commands[Name]["result"]> {
		const one = activeWire();
		return one ? one.command(cmd, params) : Promise.reject(new Error("No desk is open in this window."));
	},
	subscribe<Item, Ephemeral = never>(target: Target, handlers: Handlers<Item, Ephemeral>): () => void {
		return activeWire()?.subscribe(target, handlers) ?? (() => {});
	},
};

function activeWire(): Wire | null {
	const id = activeDeskId();
	return id === null ? null : wireFor(id);
}
