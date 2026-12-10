import { type KeyboardEvent, type ReactNode, useCallback, useEffect, useId, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { type AgentRow, FIRST_CLASS, HOTLINE, keepPlaces, otherGroups, SETUP_DOCS } from "../agents";
import type { ConfigChoice, Provider, Welcome as WelcomeState } from "../generated/contract";
import { ChevronRightIcon, InfoIcon, KeyIcon, MoreIcon, PlusIcon } from "../icons";
import { openLink } from "../native";
import { useRoomSettings } from "../room";
import { refreshRoomRead } from "../roomReads";
import { HotlineMark } from "../ui/HotlineMark";
import { Refusal } from "../ui/Refusal";
import { Scroll } from "../ui/Scroll";
import { wire, type Connection } from "../wire";
import { ConnectProvider } from "./ConnectProvider";
import { HelloLook, helloLook } from "./HelloLooks";
import { KeyPicker, keyServices, ServiceMark, signInServices } from "./ServicePicker";
import { hotlineLine, isReady, Nav, ReadyMark, type SignedHere, TeammateForm, useHotlineModel, useWizardAgents, WizardMark, WizardRow } from "./TeammateForm";

/**
 * Where the wizard is: the greeting, step 1 (the agents, with Hotline
 * Agent's accounts as a view pushed inside it), and step 2, the first
 * teammate. The other agents are a sheet over step 1, not a view.
 */
type View = "hello" | "agents" | "connect" | "teammate";

/** How long a connected Hotline Agent waits for its models before step 1 comes back anyway. */
const RETURN_ANYWAY_MS = 4_000;

/**
 * The room before anyone is in it, as three quiet steps (owner's pick,
 * deck B, 2026-12-09): a greeting; getting one agent ready, on the Agent
 * page's own rows and sign-ins; then the first teammate. Each screen has one
 * job and one lit key.
 *
 * What is done is derived from what the room knows — `welcome`, the desk's
 * agents (`backends.list`), the room's models and the roster — never from a
 * stored flag: this screen exists exactly as long as no teammate has ever
 * been made in the room. `setUp` reads that off the room's own stream, where
 * a deleted teammate leaves its tombstone, so a room whose last teammate is
 * deleted opens on `EmptyRoom` below instead of walking setup again. Only
 * which step is in front is the window's own, so Back always works; a room
 * that can already run opens on the first teammate, the earlier steps a Back
 * away. The agents' rows sign in with the same machinery as the Agent page,
 * Hotline Agent connects with the same forms as Settings › Providers, and
 * the teammate is made the way the plus makes one, so nothing is learned
 * twice.
 *
 * On this computer's own desk the greeting also offers a server the person
 * runs (BRO-151), as the quieter of two ways in. `onConnectServer` opens
 * that pane; it is null on a server's own desk, which has nothing to choose
 * between.
 */
export function Welcome({
	models,
	onCreated,
	onConnectServer,
}: {
	models: ConfigChoice[];
	onCreated(personaId: string): void;
	onConnectServer: (() => void) | null;
}) {
	const [view, setView] = useState<View>("hello");
	const [state, setState] = useState<WelcomeState | null>(null);
	const [providers, setProviders] = useState<Provider[]>([]);
	const [signedHere, setSignedHere] = useState<SignedHere>(new Map());
	const [refusal, setRefusal] = useState<string | null>(null);
	const [connection, setConnection] = useState<Connection>("connecting");
	const { defaultBackendId } = useRoomSettings();
	useEffect(() => wire.onConnection(setConnection), []);

	const read = useCallback(() => {
		void wire
			.command("welcome", {})
			.then((next) => {
				setState(next);
				setRefusal(null);
			})
			.catch((error: Error) => setRefusal(error.message));
	}, []);

	/* Read once the socket is up, and again after a reconnect: the screen
	 * mounts with the window, before the wire has dialled. A default set
	 * on another seat, or in Settings, changes what is done. */
	// biome-ignore lint/correctness/useExhaustiveDependencies: defaultBackendId changes what is done, and the providers are asked for only while the list is empty: asking again on every read is noise.
	useEffect(() => {
		if (connection !== "open") return;
		read();
		if (providers.length > 0) return;
		void wire
			.command("providers.list", {})
			.then((list) => setProviders(list.slice().sort((a, b) => a.name.localeCompare(b.name))))
			.catch((error: Error) => setRefusal(error.message));
	}, [connection, read, defaultBackendId]);

	/* The first read decides where a returning person lands: a room that can
	 * already run has nothing left before the first teammate. Once only, and
	 * only from the greeting, so nothing moves under a press already made. */
	const placed = useRef(false);
	useEffect(() => {
		if (state === null || placed.current) return;
		placed.current = true;
		if (state.canRun) setView((was) => (was === "hello" ? "teammate" : was));
	}, [state]);

	const signedIn = useCallback((backendId: string, withKey: boolean) => {
		setSignedHere((was) => new Map(was).set(backendId, withKey));
		refreshRoomRead("backends.list");
	}, []);

	const said = refusal !== null && <Refusal message={refusal} />;

	return (
		<div className="welcome">
			{view === "hello" && (
				<>
					<Hello onStart={() => setView("agents")} />
					{onConnectServer !== null && (
						<p className="wz-aside">
							Team on a server?
							<button type="button" className="set-key" onClick={onConnectServer}>
								Connect
							</button>
						</p>
					)}
				</>
			)}
			{(view === "agents" || view === "connect") && (
				<AgentsStep
					view={view}
					models={models}
					providers={providers}
					connected={state?.providers ?? []}
					signedHere={signedHere}
					refusal={said}
					onView={setView}
					onSignedIn={signedIn}
					onRead={read}
				/>
			)}
			{view === "teammate" && (
				<TeammateStep
					models={models}
					canRunOn={state?.canRun === true ? state.defaultBackendId : null}
					signedHere={signedHere}
					refusal={said}
					onBack={() => setView("agents")}
					onSignedIn={signedIn}
					onCreated={onCreated}
				/>
			)}
		</div>
	);
}

function Hello({ onStart }: { onStart(): void }) {
	// TEMPORARY (feat/welcome-pizazz): `?hello=a|b|c` shows a candidate look; remove with HelloLooks.tsx.
	const look = helloLook();
	if (look !== null) return <HelloLook look={look} onStart={onStart} />;
	return <HelloAsIs onStart={onStart} />;
}

function HelloAsIs({ onStart }: { onStart(): void }) {
	const start = useRef<HTMLButtonElement>(null);
	useEffect(() => start.current?.focus({ preventScroll: true }), []);
	return (
		<div className="wz-stage wz-hello">
			<span className="wz-mark">
				<HotlineMark width={96} plain />
			</span>
			<h1 className="wz-title">Welcome to Hotline</h1>
			<p className="wz-lead">Your own assistant team</p>
			<button ref={start} type="button" className="control btn btn-primary wz-cta" onClick={onStart}>
				Start
			</button>
		</div>
	);
}

/** A step's head: where it is in the two, its one-line title (focused when the view comes up), and a lead. */
function Head({ step, title, lead, shown = true }: { step: string; title: string; lead?: string | undefined; shown?: boolean }) {
	const heading = useRef<HTMLHeadingElement>(null);
	useEffect(() => {
		if (shown) heading.current?.focus({ preventScroll: true });
	}, [shown]);
	return (
		<div className="wz-head">
			<span className="wz-step">{step}</span>
			<h2 ref={heading} tabIndex={-1} className="wz-heading">
				{title}
			</h2>
			{lead !== undefined && <p className="wz-lead">{lead}</p>}
		</div>
	);
}

/**
 * Step 1, in one of two looks, picked by what is ready when it comes on
 * screen. Nothing ready: Hotline Agent leads, as a card in the accent whose
 * pills each go straight to a service's sign-in (API key the rest), then the
 * person's own agents under one label. Something ready: the step says so in
 * its title and names what it found; the ready agents stand done under
 * Ready, and everything there is to press waits under Optional, Hotline
 * Agent as a row whose Add opens the same pills in place. A row signs in or
 * sets up where it stands, and no row moves while the step is open, so no
 * key shifts under the pointer; the look and the places are read afresh
 * when the step next opens.
 * Hotline Agent's sign-ins push a view of their own inside the step; the
 * list stays behind it, so a sign-in under way on a row goes on meanwhile.
 * Other agents opens a sheet over the step (`OthersSheet`). Continue is lit
 * once one agent is ready.
 */
function AgentsStep({
	view,
	models,
	providers,
	connected,
	signedHere,
	refusal,
	onView,
	onSignedIn,
	onRead,
}: {
	view: "agents" | "connect";
	models: ConfigChoice[];
	providers: Provider[];
	/** The services connected, by name (`welcome`). */
	connected: readonly string[];
	signedHere: SignedHere;
	refusal: ReactNode;
	onView(view: View): void;
	onSignedIn(backendId: string, withKey: boolean): void;
	onRead(): void;
}) {
	const { first, others, listed, loaded } = useWizardAgents(models, signedHere);
	const model = useHotlineModel(models);
	const [connecting, setConnecting] = useState<Provider | null>(null);
	// The connect view came from the card's API key: its list of key services is where Cancel returns.
	const [byKey, setByKey] = useState(false);
	const [returning, setReturning] = useState(false);
	const [othersOpen, setOthersOpen] = useState(false);
	const door = useRef<HTMLButtonElement>(null);
	/* The step stands centred in the window; Hotline Agent's pills opening
	 * would lift all of it by half their height. Opening, the step keeps the
	 * top it had, so only what is below the row moves, until it closes. */
	const stage = useRef<HTMLDivElement>(null);
	const [pinned, setPinned] = useState<number | null>(null);
	const hotline = first.find((row) => row.id === HOTLINE);
	const hotlineReady = hotline !== undefined && isReady(hotline);
	/* The step's look, what it found and Hotline Agent as they stood when
	 * the step came on screen, held while it stays there, as the rows'
	 * places are: nothing turns or moves under the pointer. Read afresh
	 * each time the step opens, and on the way back from the connect view. */
	const held = useRef<{ card: AgentRow; found: AgentRow[] } | null>(null);
	if (view !== "agents" || !listed) held.current = null;
	else if (held.current === null && hotline !== undefined) held.current = { card: hotline, found: first.filter(isReady) };
	const card = held.current?.card ?? hotline;
	const found = held.current?.found ?? first.filter(isReady);
	// Nothing was ready: Hotline Agent leads, in the accent.
	const lead = found.length === 0;
	const cardReady = card !== undefined && hotlineRuns(card);

	/* Connected, the view returns by itself once Hotline Agent has its
	 * models, so its card comes back ready rather than still asking; a list
	 * slow to come back returns it anyway. */
	useEffect(() => {
		if (!returning) return;
		const back = () => {
			setReturning(false);
			setConnecting(null);
			onView("agents");
		};
		if (hotlineReady) {
			back();
			return;
		}
		const anyway = setTimeout(back, RETURN_ANYWAY_MS);
		return () => clearTimeout(anyway);
	}, [returning, hotlineReady, onView]);

	const signInWith = (provider: Provider) => {
		setByKey(false);
		setConnecting(provider);
		onView("connect");
	};
	const withKey = () => {
		setByKey(true);
		setConnecting(null);
		onView("connect");
	};
	/* Back, the connect view's one way out: from a service, to where it was
	 * picked (the key list, or the card's pills); from the key list, to the
	 * step. A sign-in under way is cancelled as its form goes. */
	const back = () => {
		setReturning(false);
		setConnecting(null);
		if (connecting === null || !byKey) onView("agents");
	};

	const placed = useRef(new Map<string, "ready" | "setup">());
	const rank = (id: string) => FIRST_CLASS.indexOf(id);
	const grouped = otherGroups(first.filter((row) => row.id !== HOTLINE));
	const groups = { ready: grouped.ready, setup: [...grouped.setup, ...grouped.missing].sort((a, b) => rank(a.id) - rank(b.id)) };
	const { ready, setup } = loaded ? keepPlaces(groups, placed.current, rank) : groups;
	const own = [...ready, ...setup];
	// A best-effort agent counts once it is signed in on its row: until then the desk only knows it could fetch it.
	const anyReady = first.some(isReady) || others.some((one) => signedHere.has(one.id) && isReady(one));

	const row = (agent: AgentRow) => (
		<WizardRow key={agent.id} row={agent} lead={false} model={model} providers={providers} signedHere={signedHere} onSignedIn={onSignedIn} onConnect={() => {}} />
	);
	const ways = { providers, disabled: returning, onSignIn: signInWith, onKey: withKey };
	const othersDoor = others.length > 0 && (
		<button ref={door} type="button" className="menu-row" data-quiet="" aria-haspopup="dialog" onClick={() => setOthersOpen(true)}>
			<span className="menu-row-icon">
				<MoreIcon />
			</span>
			<span className="menu-row-words">
				<span className="menu-row-title">Other agents</span>
				<span className="menu-row-under">Best effort</span>
			</span>
			<ChevronRightIcon className="wz-chevron" />
		</button>
	);
	// Something ready: what is done, Hotline Agent first as the one built in (in its state now, in the place it had), then everything there is to press.
	const done = [...(hotline !== undefined && cardReady ? [hotline] : []), ...ready];
	const optional = card !== undefined && !cardReady;
	return (
		<>
			<div ref={stage} className="wz-stage" hidden={view !== "agents"} style={pinned === null ? undefined : { marginTop: pinned }}>
				<Head
					step="1 of 2"
					title={lead ? "Get an agent ready" : "You're ready to go"}
					lead={lead ? "One is enough to start" : foundLine(found)}
					shown={view === "agents"}
				/>
				{/* Drawn once the desk has said which agents it has, so the list never fills in under the pointer. */}
				<div className="wz-rows" aria-busy={!listed}>
					{listed &&
						(lead ? (
							<>
								{card !== undefined && <HotlineCard row={card} model={model} {...ways} />}
								{own.length > 0 && <h3 className="menu-label">Your own agents</h3>}
								{own.map(row)}
								{othersDoor !== false && (
									<>
										<hr className="menu-rule" />
										{othersDoor}
									</>
								)}
							</>
						) : (
							<>
								{done.length > 0 && <h3 className="menu-label">Ready</h3>}
								{done.map(row)}
								{(optional || setup.length > 0 || othersDoor !== false) && <h3 className="menu-label">Optional</h3>}
								{optional && <HotlineOption row={card} {...ways} onOpen={() => setPinned(stage.current?.offsetTop ?? null)} />}
								{setup.map(row)}
								{othersDoor}
							</>
						))}
				</div>
				{refusal}
				<Nav onBack={() => onView("hello")}>
					<button type="button" className="control btn btn-primary wz-cta" disabled={!anyReady} onClick={() => onView("teammate")}>
						Continue
					</button>
				</Nav>
			</div>
			{/* Mounted while the step is, open or not, so a sign-in started on one of its rows goes on after it closes. */}
			{listed && others.length > 0 && (
				<OthersSheet
					open={othersOpen}
					rows={others}
					loaded={loaded}
					model={model}
					providers={providers}
					signedHere={signedHere}
					onSignedIn={onSignedIn}
					onClose={() => {
						setOthersOpen(false);
						door.current?.focus({ preventScroll: true });
					}}
				/>
			)}
			{view === "connect" && (
				<div className="wz-stage">
					<Head step="1 of 2" title="Connect Hotline Agent" lead={connecting === null ? "Pick a provider" : connecting.name} />
					{connecting === null ? (
						<KeyPicker providers={providers} connected={connected} disabled={returning} onPick={setConnecting} />
					) : (
						<div className="set-pane wz-connect">
							<ConnectProvider
								key={connecting.id}
								flat
								provider={connecting}
								onConnected={() => {
									setReturning(true);
									onRead();
								}}
								onCancel={() => {
									// A sign-in the desk ended with nothing made: back where it was picked. One that completed just before is already recorded.
									setConnecting(null);
									onRead();
									if (!byKey) onView("agents");
								}}
								// One way out on one row for every state of the form: the wizard's Back, its key beside it, on the form's own edges.
								foot={(key, note) => (
									<Nav flush onBack={back}>
										{note !== undefined && <span className="wz-nav-note">{note}</span>}
										{key !== null && (
											<button type="submit" className="control btn btn-primary wz-cta" disabled={key.disabled}>
												{key.label}
											</button>
										)}
									</Nav>
								)}
							/>
						</div>
					)}
					{connecting === null && <Nav onBack={back} />}
				</div>
			)}
		</>
	);
}

/** Hotline Agent ready: anything that would run a teammate now, as its row says. */
function hotlineRuns(row: AgentRow): boolean {
	const { kind } = row.state;
	return kind === "ready" || kind === "signed-in" || kind === "in-use" || kind === "starting";
}

/** What Hotline Agent says under its name while it is not connected. */
const BUILT_IN = "Built in · uses your subscription";

/**
 * What the step found ready as it came on screen, said as its lead: one by
 * name, two by name while that stays short, else how many. Hotline Agent
 * alone is connected rather than found.
 */
function foundLine(found: AgentRow[]): string {
	const [one, two] = found;
	if (one !== undefined && two === undefined) return one.id === HOTLINE ? `${one.name} is connected` : `${one.name} found`;
	if (one !== undefined && two !== undefined && found.length === 2) {
		const both = `${one.name} and ${two.name} found`;
		if (both.split(" ").length <= 5) return both;
	}
	return `${found.length} agents found`;
}

/** The card's line: the model it runs once connected, else the row's own words, else that it is built in. */
function cardLine(row: AgentRow, model: ConfigChoice | null): string {
	if (hotlineRuns(row)) return hotlineLine(row, model) ?? BUILT_IN;
	const { state } = row;
	switch (state.kind) {
		case "checking":
			return "Checking";
		case "failed":
			return state.words;
		case "missing":
			return state.reason;
		default:
			return BUILT_IN;
	}
}

/**
 * Hotline Agent, the window's own agent, as a card leading step 1 while
 * nothing is ready. With no account it wears a faint wash of the accent
 * and offers the sign-ins as pills (`ConnectWays`); in any other state it
 * says what the row would, ticked once it runs. The card is not a key; only
 * its pills are.
 */
function HotlineCard({
	row,
	model,
	providers,
	disabled,
	onSignIn,
	onKey,
}: {
	row: AgentRow;
	model: ConfigChoice | null;
	providers: Provider[];
	disabled: boolean;
	onSignIn(provider: Provider): void;
	onKey(): void;
}) {
	const { state } = row;
	const runs = hotlineRuns(row);
	const asking = state.kind === "no-account" && hasWays(providers);
	const line = cardLine(row, model);
	return (
		<section className="wz-card" data-asking={asking || undefined} data-checking={state.kind === "checking" || undefined} aria-label={row.name}>
			<div className="wz-card-head">
				<span className="wz-card-mark">
					<HotlineMark width={22} plain />
				</span>
				<span className="menu-row-words">
					<span className="menu-row-title">{row.name}</span>
					<span className="menu-row-under">{line}</span>
				</span>
				{runs && <ReadyMark word="Connected" />}
			</div>
			{asking && <ConnectWays providers={providers} disabled={disabled} onSignIn={onSignIn} onKey={onKey} />}
		</section>
	);
}

/**
 * Hotline Agent offered, not pressed on, when something else is ready: an
 * ordinary row under Optional with a quiet Add. Add opens the card's pills
 * in place under the row, pushing only what is below, and turns to Close,
 * which folds them again. One key, as wide for both words, keeping the
 * focus: nothing moves under the pointer either way.
 */
function HotlineOption({
	row,
	providers,
	disabled,
	onSignIn,
	onKey,
	onOpen,
}: {
	row: AgentRow;
	providers: Provider[];
	disabled: boolean;
	onSignIn(provider: Provider): void;
	onKey(): void;
	/** Add was pressed: called in the same moment, before the pills are drawn. */
	onOpen(): void;
}) {
	const [open, setOpen] = useState(false);
	const waysId = useId();
	const offered = hasWays(providers);
	return (
		<div className="wz-option" data-open={open || undefined}>
			<div className="menu-row agent-row" data-plain="">
				<span className="menu-row-icon">
					<WizardMark row={row} />
				</span>
				<span className="menu-row-words">
					<span className="menu-row-title">{row.name}</span>
					<span className="menu-row-under">{BUILT_IN}</span>
				</span>
				{offered && (
					// The other word stands unseen behind this one (`data-other`), so the key is as wide as the wider of the two.
					<button
						type="button"
						className="set-key wz-fold"
						aria-expanded={open}
						aria-controls={open ? waysId : undefined}
						data-other={open ? "Add" : "Close"}
						disabled={disabled}
						onClick={() => {
							if (!open) onOpen();
							setOpen(!open);
						}}
					>
						<span>{open ? "Close" : "Add"}</span>
					</button>
				)}
			</div>
			{open && <ConnectWays id={waysId} providers={providers} disabled={disabled} onSignIn={onSignIn} onKey={onKey} />}
		</div>
	);
}

/** The desk offers Hotline Agent some way in: a service to sign in with, or one taking a key. */
function hasWays(providers: Provider[]): boolean {
	return signInServices(providers).length > 0 || keyServices(providers).length > 0;
}

/**
 * The ways to connect Hotline Agent, as pills under its name: each sign-in
 * goes straight to its service, API key to the list of the rest.
 */
function ConnectWays({
	id,
	providers,
	disabled,
	onSignIn,
	onKey,
}: {
	id?: string;
	providers: Provider[];
	disabled: boolean;
	onSignIn(provider: Provider): void;
	onKey(): void;
}) {
	const signIns = signInServices(providers);
	const keyed = keyServices(providers).length > 0;
	return (
		<div id={id} className="wz-card-ways">
			<p className="wz-card-label" aria-hidden="true">
				Connect with
			</p>
			{/* Each pill says the whole of it to a screen reader ("Connect with xAI"), so the label is for the eye. */}
			<div className="wz-pills">
				{signIns.map((provider) => (
					<button key={provider.id} type="button" className="wz-pill" disabled={disabled} aria-label={`Connect with ${provider.name}`} onClick={() => onSignIn(provider)}>
						<ServiceMark name={provider.name} />
						{provider.name}
					</button>
				))}
				{keyed && (
					<button type="button" className="wz-pill" data-quiet="" disabled={disabled} aria-label="Use an API key" onClick={onKey}>
						<span className="agent-mark">
							<KeyIcon />
						</span>
						API key
					</button>
				)}
			</div>
		</div>
	);
}

/** Where an other agent stands in the sheet: a row with its key, or a name in the grid. */
type OtherPlace = "setup" | "grid";

/**
 * Whether an other agent has something to do here: it wants a sign-in, or
 * was signed in on its row, which it goes on saying with its tick.
 */
function wantsSignIn(row: AgentRow, signedHere: SignedHere): boolean {
	const { state } = row;
	return signedHere.has(row.id) || state.kind === "sign-in" || (state.kind === "failed" && state.key === "sign-in");
}

function otherPlaces(rows: AgentRow[], signedHere: SignedHere): Record<OtherPlace, AgentRow[]> {
	return { setup: rows.filter((row) => wantsSignIn(row, signedHere)), grid: rows.filter((row) => !wantsSignIn(row, signedHere)) };
}

/** What the (i) beside an agent that runs the person's own install says when it is absent. */
const NOT_INSTALLED = "Not installed. Install it yourself.";

/** An agent's site as the arrow opens it: only an https address, whatever the desk sent. */
function siteOf(row: AgentRow): { href: string; host: string } | null {
	if (row.link === undefined) return null;
	try {
		const url = new URL(row.link);
		return url.protocol === "https:" && url.hostname !== "" && url.username === "" && url.password === "" ? { href: url.href, host: url.hostname } : null;
	} catch {
		return null;
	}
}

/** What Tab may land on inside the sheet. */
const STOPS = 'button:not(:disabled), [href], input:not(:disabled), [tabindex]:not([tabindex="-1"])';

/**
 * The agents past the first-class ones, in a sheet over step 1 (the
 * sign-in sheet's scrim, card and motion): less tested, so said to be best
 * effort. They are names to read, not keys to press: one grid of marks and
 * names, in the desk's order. Most are the registry's, which the desk
 * downloads when used; one that runs the person's own install and is absent
 * here says so in an (i) beside its name. The one thing to press in a cell
 * is its faint arrow, which opens the agent's site; the setup docs are one
 * quiet link at the foot. Only an agent that wants a sign-in, or was
 * signed in here, is a row with its key, above the grid; their places are
 * kept while the sheet is open. One key, Done; Escape and a press on the
 * scrim close it too. It stays mounted while closed, hidden, so a sign-in
 * under way on its row goes on.
 */
function OthersSheet({
	open,
	rows,
	loaded,
	model,
	providers,
	signedHere,
	onSignedIn,
	onClose,
}: {
	open: boolean;
	rows: AgentRow[];
	loaded: boolean;
	model: ConfigChoice | null;
	providers: Provider[];
	signedHere: SignedHere;
	onSignedIn(backendId: string, withKey: boolean): void;
	onClose(): void;
}) {
	const panel = useRef<HTMLDivElement>(null);
	const placed = useRef(new Map<string, OtherPlace>());
	// Places are remembered only while open: each opening lays them out afresh.
	if (!open) placed.current.clear();
	const order = rows.map((one) => one.id);
	const grouped = otherPlaces(rows, signedHere);
	const { setup, grid } = open && loaded ? keepPlaces(grouped, placed.current, (id) => order.indexOf(id)) : grouped;

	useEffect(() => {
		if (open) panel.current?.focus({ preventScroll: true });
	}, [open]);

	/* While names run on under the foot, a hairline over it and a short fade
	 * say so, as the plus's held Create does (TeammateForm StickyFoot). */
	const scroller = useRef<HTMLDivElement>(null);
	const [under, setUnder] = useState(false);
	useEffect(() => {
		const list = scroller.current;
		if (!open || list === null) return;
		const look = () => setUnder(list.scrollTop + list.clientHeight < list.scrollHeight - 1);
		look();
		list.addEventListener("scroll", look, { passive: true });
		const watch = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(look);
		watch?.observe(list);
		return () => {
			list.removeEventListener("scroll", look);
			watch?.disconnect();
		};
	}, [open]);

	/* Escape closes; Tab goes round inside. Keys from a sheet opened over this
	 * one (a terminal sign-in) pass through React's tree but are its own. */
	const keys = (event: KeyboardEvent<HTMLDivElement>) => {
		const sheet = event.currentTarget;
		if (!sheet.contains(event.target as Node)) return;
		if (event.key === "Escape") {
			event.stopPropagation();
			onClose();
			return;
		}
		if (event.key !== "Tab") return;
		const stops = [...sheet.querySelectorAll<HTMLElement>(STOPS)];
		const first = stops[0];
		const last = stops.at(-1);
		if (first === undefined || last === undefined) return;
		const at = document.activeElement;
		if (event.shiftKey && (at === first || at === sheet)) {
			event.preventDefault();
			last.focus();
		} else if (!event.shiftKey && at === last) {
			event.preventDefault();
			first.focus();
		}
	};

	const row = (agent: AgentRow) => (
		<WizardRow key={agent.id} row={agent} lead={false} model={model} providers={providers} signedHere={signedHere} onSignedIn={onSignedIn} onConnect={() => {}} />
	);
	const names = (list: AgentRow[]) => (
		<ul className="wz-others-grid">
			{list.map((agent) => {
				const site = siteOf(agent);
				const missing = agent.state.kind === "missing";
				return (
					<li key={agent.id} className="wz-other" data-missing={missing || undefined}>
						<WizardMark row={agent} />
						<span className="wz-other-name" title={agent.name}>
							{agent.name}
						</span>
						{missing && <InfoTip name={agent.name} about={NOT_INSTALLED} />}
						{site !== null && (
							<button type="button" className="wz-other-site" aria-label={`Open ${agent.name} site`} title={site.host} onClick={() => void openLink(site.href).catch(() => {})}>
								<span aria-hidden="true">↗</span>
							</button>
						)}
					</li>
				);
			})}
		</ul>
	);
	return createPortal(
		// biome-ignore lint/a11y/noStaticElementInteractions: a press on the scrim is the pointer's way out; the keyboard's is Escape or Done.
		<div className="wz-others-scrim" hidden={!open} onMouseDown={(event) => event.target === event.currentTarget && onClose()}>
			<div ref={panel} tabIndex={-1} className="wz-others" data-under={under || undefined} role="dialog" aria-modal={open} aria-label="Other agents" onKeyDown={keys}>
				<div className="wz-others-head">
					<h2 className="wz-others-title">Other agents</h2>
					<p className="wz-others-lead">Best effort · downloaded when used</p>
				</div>
				<Scroll className="wz-others-scroll" scrollerRef={scroller}>
					<div className="wz-rows wz-others-body">
						{setup.length > 0 && (
							<>
								<h3 className="menu-label">{setup.every((agent) => signedHere.has(agent.id)) ? "Ready" : "Needs setup"}</h3>
								{setup.map(row)}
								{grid.length > 0 && <h3 className="menu-label">Available</h3>}
							</>
						)}
						{grid.length > 0 && names(grid)}
					</div>
				</Scroll>
				<div className="wz-others-foot">
					<button type="button" className="control btn-quiet wz-others-docs" onClick={() => void openLink(SETUP_DOCS).catch(() => {})}>
						Setup docs<span className="set-key-out">↗</span>
					</button>
					<button type="button" className="control btn btn-primary wz-cta" onClick={onClose}>
						Done
					</button>
				</div>
			</div>
		</div>,
		document.body,
	);
}

/**
 * A small (i) beside a name whose one sentence shows in the window's own tip
 * (`.tip`) while the pointer or the keyboard is on it, beneath it, or above
 * when there is no room, and never past the sheet's sides. The sentence is the key's accessible description,
 * so it is read without the tip; a press shows it too, for a hand with no
 * pointer to rest.
 */
function InfoTip({ name, about }: { name: string; about: string }) {
	const id = useId();
	const key = useRef<HTMLButtonElement>(null);
	const tip = useRef<HTMLSpanElement>(null);
	const [at, setAt] = useState<{ top: number; left: number; above: boolean } | null>(null);
	const show = () => {
		const box = key.current?.getBoundingClientRect();
		if (box === undefined) return;
		const above = box.bottom + 40 > window.innerHeight;
		// Centred on the (i), but kept inside the sheet: an (i) in the right column would push it past the edge.
		const sheet = key.current?.closest(".wz-others")?.getBoundingClientRect() ?? { left: 0, right: window.innerWidth };
		const half = (tip.current?.offsetWidth ?? 0) / 2;
		const centre = box.left + box.width / 2;
		const left = Math.max(sheet.left + 8 + half, Math.min(centre, sheet.right - 8 - half));
		setAt({ top: above ? box.top - 6 : box.bottom + 6, left, above });
	};
	const hide = () => setAt(null);
	return (
		<>
			<button ref={key} type="button" className="wz-info" aria-label={`About ${name}`} aria-describedby={id} onPointerEnter={show} onPointerLeave={hide} onFocus={show} onBlur={hide} onClick={show}>
				<InfoIcon />
			</button>
			<span
				ref={tip}
				id={id}
				role="tooltip"
				className="tip wz-info-tip"
				data-shown={at !== null || undefined}
				data-above={at?.above || undefined}
				style={at === null ? undefined : { top: at.top, left: at.left }}
			>
				{about}
			</span>
		</>
	);
}

/**
 * One agent's row, in the Agent page's grammar: its mark alone on the left,
 * its name over one quiet line, and at the right one thing: a key, the tick
 * of a sign-in made here, or nothing. A sign-in is the Agent page's own
 * (`SignInRow`); Set up opens the docs, since Hotline installs no agent;
 * Hotline Agent's Connect opens its accounts.
 */
/**
 * Step 2: the first teammate, as the plus makes any teammate
 * (`TeammateForm`), in its first-teammate form: a name already suggested,
 * the goal any helper starts on, only ready agents, and Back beside Create.
 * The room's default agent follows the one picked, so later teammates land
 * on it too.
 */
function TeammateStep({
	models,
	canRunOn,
	signedHere,
	refusal,
	onBack,
	onSignedIn,
	onCreated,
}: {
	models: ConfigChoice[];
	canRunOn: string | null;
	signedHere: SignedHere;
	refusal: ReactNode;
	onBack(): void;
	onSignedIn(backendId: string, withKey: boolean): void;
	onCreated(personaId: string): void;
}) {
	return (
		<TeammateForm
			first
			models={models}
			head={<Head step="2 of 2" title="Meet your first teammate" />}
			canRunOn={canRunOn}
			signedHere={signedHere}
			onSignedIn={onSignedIn}
			said={refusal}
			onBack={onBack}
			onCreated={onCreated}
		/>
	);
}

/**
 * A room that has been set up and has no teammate left: the window keeps its
 * rail and tools, and the conversation's place offers the next one. Setup is
 * not asked again, because it is done; this is the welcome's look, smaller.
 */
export function EmptyRoom({ onNew }: { onNew(): void }) {
	return (
		<div className="welcome">
			<div className="welcome-stage">
				<div className="welcome-hero">
					<span className="welcome-mark">
						<HotlineMark width={72} plain />
					</span>
					<h2 className="welcome-heading">No teammates yet</h2>
					<p className="welcome-lead">Add one to start a conversation.</p>
				</div>
				<div className="welcome-actions">
					<button type="button" className="control btn btn-primary welcome-cta" onClick={onNew}>
						<PlusIcon /> New teammate
					</button>
				</div>
			</div>
		</div>
	);
}
