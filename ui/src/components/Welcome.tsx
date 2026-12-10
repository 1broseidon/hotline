import { type ReactNode, useCallback, useEffect, useRef, useState } from "react";
import { type AgentRow, agentPage, FIRST_CLASS, HOTLINE, keepPlaces, modelFor, otherGroups, SETUP_DOCS, type Agent } from "../agents";
import type { ConfigChoice, PersonaDraft, Provider, Welcome as WelcomeState } from "../generated/contract";
import { CheckIcon, ChevronDownIcon, ChevronRightIcon, PlusIcon } from "../icons";
import { FIRST_GOAL, GOALS } from "../goals";
import { openLink } from "../native";
import { suggestName } from "../names";
import { useRoomSettings } from "../room";
import { refreshRoomRead } from "../roomReads";
import { HotlineMark } from "../ui/HotlineMark";
import { Picker } from "../ui/Menu";
import { Refusal } from "../ui/Refusal";
import { wire, type Connection } from "../wire";
import { AgentMark, NeedKey, SignInRow, useDeskAgents } from "./AgentSwitcher";
import { ConnectProvider } from "./ConnectProvider";
import { FacePreview, newFaceSeed } from "./FacePreview";
import { createTeammate, DiceGlyph } from "./NewTeammate";
import { hotlineModel } from "./Pickers";
import { Row, Value } from "./settings/Rows";
import { ServicePicker, signInServices } from "./ServicePicker";

/**
 * Where the wizard is: the greeting, step 1 (the agents, with Hotline
 * Agent's accounts and the other agents as views pushed inside it), and
 * step 2, the first teammate.
 */
type View = "hello" | "agents" | "connect" | "others" | "teammate";

/** Agents signed in on their rows while the wizard is open, and whether by an API key. */
type SignedHere = ReadonlyMap<string, boolean>;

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
			{(view === "agents" || view === "connect" || view === "others") && (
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
				<TeammateStep models={models} canRunOn={state?.canRun === true ? state.defaultBackendId : null} signedHere={signedHere} refusal={said} onBack={() => setView("agents")} onCreated={onCreated} />
			)}
		</div>
	);
}

function Hello({ onStart }: { onStart(): void }) {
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

function Nav({ onBack, flush = false, children }: { onBack(): void; flush?: boolean; children?: ReactNode }) {
	return (
		<div className="wz-nav" data-flush={flush || undefined}>
			<button type="button" className="control btn-quiet" onClick={onBack}>
				Back
			</button>
			{children}
		</div>
	);
}

/** The desk's agents, Hotline Agent standing before the list is read, as on the Agent page. */
function useWizardAgents(models: ConfigChoice[], signedHere: SignedHere) {
	const { agents, listed, loaded } = useDeskAgents(models);
	const all: Agent[] = agents.some((agent) => agent.id === HOTLINE) ? agents : [{ id: HOTLINE, name: "Hotline Agent", models }, ...agents];
	// No teammate yet, so none is in use and nothing is switching.
	const { first, others } = agentPage(all, "", null, signedHere);
	return { first, others, listed, loaded };
}

/** Whether a teammate could be made on it now: ready, or signed in on its row just now. */
function isReady(row: AgentRow): boolean {
	return row.state.kind === "ready" || row.state.kind === "signed-in";
}

/** The model a teammate on Hotline Agent runs: the room's default, else the first. */
function useHotlineModel(models: ConfigChoice[]): ConfigChoice | null {
	const { defaultModelId, lastModelId } = useRoomSettings();
	const id = hotlineModel(undefined, defaultModelId, lastModelId, models);
	return models.find((one) => one.id === id) ?? null;
}

/**
 * Step 1: the agents, as the Agent page's rows, the first-class ones under
 * Ready and Needs setup and the rest behind one row. A row signs in, sets
 * up or connects where it stands, and no row moves while the step is open,
 * so no key shifts under the pointer; the list regroups when the step next
 * opens. Hotline Agent's Connect and Other agents push a view of their own
 * inside the step; the list stays behind it, so a sign-in under way on a row
 * goes on meanwhile. Continue is lit once one agent is ready.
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
	view: "agents" | "connect" | "others";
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
	// Hotline Agent connected in its view: it goes where it now belongs when the list comes back.
	const [connectedHere, setConnectedHere] = useState(false);
	const [connecting, setConnecting] = useState<Provider | null>(null);
	const [returning, setReturning] = useState(false);
	const hotline = first.find((row) => row.id === HOTLINE);
	const hotlineReady = hotline !== undefined && isReady(hotline);

	/* Connected, the view returns by itself once Hotline Agent has its
	 * models, so it lands under Ready rather than passing through Needs
	 * setup; a list slow to come back returns it anyway. */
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

	const placed = useRef(new Map<string, "ready" | "setup">());
	const rank = (id: string) => FIRST_CLASS.indexOf(id);
	const grouped = otherGroups(first);
	const groups = { ready: grouped.ready, setup: [...grouped.setup, ...grouped.missing].sort((a, b) => rank(a.id) - rank(b.id)) };
	const { ready, setup } = loaded ? keepPlaces(groups, placed.current, rank, connectedHere ? [HOTLINE] : []) : groups;
	const anyReady = [...first, ...others].some(isReady);
	const othersReady = others.filter(isReady).length;

	const row = (agent: AgentRow) => (
		<WizardRow key={agent.id} row={agent} lead={!anyReady} model={model} providers={providers} signedHere={signedHere} onSignedIn={onSignedIn} onConnect={() => onView("connect")} />
	);
	return (
		<>
			<div className="wz-stage" hidden={view !== "agents"}>
				<Head step="1 of 2" title="Get an agent ready" lead={anyReady ? "One is enough to start" : "Hotline Agent is quickest"} shown={view === "agents"} />
				{/* Drawn once the desk has said which agents it has, so the list never fills in under the pointer. */}
				<div className="wz-rows" aria-busy={!listed}>
					{listed && (
						<>
							{ready.length > 0 && <h3 className="menu-label">Ready</h3>}
							{ready.map(row)}
							{setup.length > 0 && <h3 className="menu-label">Needs setup</h3>}
							{setup.map(row)}
							{others.length > 0 && (
								<>
									<hr className="menu-rule" />
									<button type="button" className="menu-row" data-quiet="" onClick={() => onView("others")}>
										<span className="menu-row-icon" />
										<span className="menu-row-words">
											<span className="menu-row-title">Other agents</span>
											<span className="menu-row-under">{othersReady > 0 ? `Best effort · ${othersReady} ready` : "Best effort"}</span>
										</span>
										<ChevronRightIcon className="wz-chevron" />
									</button>
								</>
							)}
						</>
					)}
				</div>
				{refusal}
				<Nav onBack={() => onView("hello")}>
					<button type="button" className="control btn btn-primary wz-cta" disabled={!anyReady} onClick={() => onView("teammate")}>
						Continue
					</button>
				</Nav>
			</div>
			{view === "others" && <OthersView rows={others} loaded={loaded} model={model} providers={providers} signedHere={signedHere} onSignedIn={onSignedIn} onBack={() => onView("agents")} />}
			{view === "connect" && (
				<div className="wz-stage">
					<Head step="1 of 2" title="Connect Hotline Agent" lead={connecting === null ? "Pick an account you have" : connecting.name} />
					{connecting === null ? (
						<ServicePicker providers={providers} connected={connected} disabled={returning} onPick={setConnecting} />
					) : (
						<div className="set-pane wz-connect">
							<ConnectProvider
								key={connecting.id}
								flat
								provider={connecting}
								onConnected={() => {
									setConnectedHere(true);
									setReturning(true);
									onRead();
								}}
								onCancel={() => {
									// A sign-in that completed just before Cancel is already recorded.
									setConnecting(null);
									onRead();
								}}
							/>
						</div>
					)}
					<Nav
						onBack={() => {
							setConnecting(null);
							setReturning(false);
							onView("agents");
						}}
					/>
				</div>
			)}
		</>
	);
}

/**
 * The agents past the first-class ones, on a view of their own inside step
 * 1: less tested, so said to be best effort. Ready ones, those that want a
 * sign-in, and, folded, those not installed; their places kept while the
 * view is open, as on the Agent page.
 */
function OthersView({
	rows,
	loaded,
	model,
	providers,
	signedHere,
	onSignedIn,
	onBack,
}: {
	rows: AgentRow[];
	loaded: boolean;
	model: ConfigChoice | null;
	providers: Provider[];
	signedHere: SignedHere;
	onSignedIn(backendId: string, withKey: boolean): void;
	onBack(): void;
}) {
	const [unfolded, setUnfolded] = useState(false);
	const placed = useRef(new Map<string, "ready" | "setup" | "missing">());
	const order = rows.map((one) => one.id);
	const { ready, setup, missing } = loaded ? keepPlaces(otherGroups(rows), placed.current, (id) => order.indexOf(id)) : otherGroups(rows);
	const row = (agent: AgentRow, folded = false) => (
		<WizardRow key={agent.id} row={agent} folded={folded} lead={false} model={model} providers={providers} signedHere={signedHere} onSignedIn={onSignedIn} onConnect={() => {}} />
	);
	return (
		<div className="wz-stage">
			<Head step="1 of 2" title="Other agents" lead="Best effort, less tested" />
			<div className="wz-rows">
				{ready.length > 0 && <h3 className="menu-label">Ready</h3>}
				{ready.map((agent) => row(agent))}
				{setup.length > 0 && <h3 className="menu-label">Needs setup</h3>}
				{setup.map((agent) => row(agent))}
				{missing.length > 0 && (
					<>
						<hr className="menu-rule" />
						<button type="button" className="menu-row" data-quiet="" aria-expanded={unfolded} onClick={() => setUnfolded((was) => !was)}>
							<span className="menu-row-icon" />
							<span className="menu-row-words">
								<span className="menu-row-title">Not installed</span>
							</span>
							<span className="agent-fold-count">{missing.length}</span>
							{unfolded ? <ChevronDownIcon className="wz-chevron" /> : <ChevronRightIcon className="wz-chevron" />}
						</button>
						{unfolded && missing.map((agent) => row(agent, true))}
					</>
				)}
			</div>
			<Nav onBack={onBack} />
		</div>
	);
}

/**
 * One agent's row, in the Agent page's grammar: its mark alone on the left,
 * its name over one quiet line, and at the right one thing: a key, the tick
 * of a sign-in made here, or nothing. A sign-in is the Agent page's own
 * (`SignInRow`); Set up opens the docs, since Hotline installs no agent;
 * Hotline Agent's Connect opens its accounts.
 */
function WizardRow({
	row,
	folded = false,
	lead,
	model,
	providers,
	signedHere,
	onSignedIn,
	onConnect,
}: {
	row: AgentRow;
	/** Under the folded "Not installed": its name and its key; why is its tooltip. */
	folded?: boolean;
	/** Nothing is ready: Hotline Agent's Connect is the way forward, in the accent. */
	lead: boolean;
	model: ConfigChoice | null;
	providers: Provider[];
	signedHere: SignedHere;
	onSignedIn(backendId: string, withKey: boolean): void;
	onConnect(): void;
}) {
	const { state } = row;
	const mark = (
		<span className="menu-row-icon">
			<AgentMark id={row.id} />
		</span>
	);
	const title = <span className="menu-row-title">{row.name}</span>;
	const under = (text: string, tone?: "moving") => (
		<span className="menu-row-under" data-tone={tone}>
			{text}
		</span>
	);
	const still = (line: ReactNode, end: ReactNode, ready = false) => (
		<div className="menu-row agent-row" data-plain="" data-ready={ready || undefined} data-checking={state.kind === "checking" || undefined}>
			{mark}
			<span className="menu-row-words" title={folded && state.kind === "missing" ? state.reason : undefined}>
				{title}
				{!folded && line}
			</span>
			{end}
		</div>
	);
	const here = signedHere.get(row.id);
	const landed = (withKey: boolean) => onSignedIn(row.id, withKey);
	switch (state.kind) {
		case "ready":
		case "signed-in":
		case "in-use":
		case "starting": {
			// Signed in on its row: it says so in place, ticked, its key gone.
			if (here !== undefined)
				return still(
					under(here ? "Signed in with API key" : "Signed in", "moving"),
					<span className="agent-check" role="img" aria-label="Signed in">
						<CheckIcon />
					</span>,
					true,
				);
			const line = row.id === HOTLINE ? hotlineLine(row, model) : null;
			return still(line !== null ? under(line) : null, null, true);
		}
		case "checking":
			return still(under("Checking"), null);
		case "sign-in":
			return <SignInRow backendId={row.id} name={row.name} mark={mark} title={title} idle={under("Signed out")} onLanded={landed} />;
		case "missing":
			return still(under(state.reason), <NeedKey which="set-up" onPress={() => void openLink(SETUP_DOCS).catch(() => {})} />);
		case "no-account":
			return still(under(connectLine(providers)), <NeedKey which="connect" lead={lead} onPress={onConnect} />);
		case "failed":
			if (state.key === "sign-in") return <SignInRow backendId={row.id} name={row.name} mark={mark} title={title} idle={under(state.words)} onLanded={landed} />;
			return still(under(state.words), null);
	}
}

/** Hotline Agent ready: the model a teammate on it runs, and who serves it ("GPT-5.5 · ChatGPT"). */
function hotlineLine(row: AgentRow, model: ConfigChoice | null): string | null {
	const runs = model ?? modelFor(row, null);
	if (runs === null) return null;
	return runs.group !== undefined ? `${runs.name} · ${runs.group}` : runs.name;
}

/** Hotline Agent with no account: what Connect connects, from the desk's own list. */
function connectLine(providers: Provider[]): string {
	const names = signInServices(providers).map((one) => one.name);
	if (names.length === 0) return "No account connected";
	return names.length > 2 ? `${names.slice(0, 2).join(", ")}, and more` : names.join(", ");
}

/**
 * Step 2: the first teammate. Its face large, a name already suggested
 * with the dice to roll another, and what it runs on and helps with as two
 * quiet rows: the first ready agent at its own model (Hotline Agent at the
 * room's default) and the goal any helper starts on. Create makes it the
 * way the plus does; the room's default agent follows the one picked, as
 * the wizard always did, so later teammates land on it too.
 */
function TeammateStep({
	models,
	canRunOn,
	signedHere,
	refusal: said,
	onBack,
	onCreated,
}: {
	models: ConfigChoice[];
	/** The agent `welcome` says the room can already run on, before the desk's list is read. */
	canRunOn: string | null;
	signedHere: SignedHere;
	refusal: ReactNode;
	onBack(): void;
	onCreated(personaId: string): void;
}) {
	const { defaultBackendId } = useRoomSettings();
	const { first, others } = useWizardAgents(models, signedHere);
	const model = useHotlineModel(models);
	const ready = [...first, ...others].filter(isReady);
	const [name, setName] = useState(() => suggestName(""));
	const [seed] = useState(newFaceSeed);
	const [picked, setPicked] = useState<string | null>(null);
	const [goal, setGoal] = useState(FIRST_GOAL);
	const [busy, setBusy] = useState(false);
	const [refusal, setRefusal] = useState<string | null>(null);
	const agent = ready.find((one) => one.id === picked) ?? ready.find((one) => one.id === defaultBackendId) ?? ready[0];
	const backendId = agent?.id ?? canRunOn;
	const runsOn = (one: AgentRow) => (one.id === HOTLINE && model !== null ? `${one.name} · ${model.name}` : one.name);

	const create = async () => {
		const trimmed = name.trim();
		if (trimmed === "" || backendId === null || busy) return;
		setBusy(true);
		setRefusal(null);
		// The room's default follows, so the next teammate lands here too. The
		// draft names the agent either way, so a refusal here stops nothing.
		if (backendId !== defaultBackendId) await wire.command("settings.update", { patch: { defaultBackendId: backendId } }).catch(() => {});
		const draft: PersonaDraft = { name: trimmed, goal, backendId, faceSeed: seed };
		if (backendId === HOTLINE && model !== null) draft.modelId = model.id;
		try {
			await createTeammate(draft, true, onCreated);
		} catch (error) {
			setRefusal(error instanceof Error ? error.message : String(error));
			setBusy(false);
		}
	};

	return (
		<form
			className="wz-stage"
			onSubmit={(event) => {
				event.preventDefault();
				void create();
			}}
		>
			<Head step="2 of 2" title="Meet your first teammate" />
			<div className="wz-face">
				{/* The face it will wear, drawn by the desk from the seed the draft sends; the dice rolls only the name. */}
				<FacePreview seed={seed} name={name.trim() || "?"} size={120} />
			</div>
			<div className="wz-fields">
				<div>
					<label className="label" htmlFor="wz-name">
						Name
					</label>
					<div className="wz-name relative">
						<input id="wz-name" className="field" value={name} autoComplete="off" spellCheck={false} onChange={(event) => setName(event.target.value)} />
						<button type="button" className="nt-dice" title="Suggest a name" aria-label="Suggest a name" onClick={() => setName((was) => suggestName(was))}>
							<DiceGlyph />
						</button>
					</div>
				</div>
				<div className="set-pane">
					<Row title="Runs on">
						{/* A choice only where there is one: with one agent ready, it is said. */}
						{ready.length > 1 && agent !== undefined ? (
							<Picker updown value={agent.id} choices={ready.map((one) => ({ id: one.id, name: runsOn(one) }))} placeholder="Agent" label="Runs on" onChange={setPicked} />
						) : (
							<Value>{agent !== undefined ? runsOn(agent) : "No agent ready"}</Value>
						)}
					</Row>
					<Row title="Helps with">
						<Picker updown value={GOALS.find((one) => one.goal === goal)?.label ?? ""} choices={GOALS.map((one) => ({ id: one.label, name: one.label }))} placeholder="Anything" label="Helps with" onChange={(label) => setGoal(GOALS.find((one) => one.label === label)?.goal ?? FIRST_GOAL)} />
					</Row>
				</div>
			</div>
			{refusal !== null ? <Refusal message={refusal} /> : said}
			<Nav flush onBack={onBack}>
				<button type="submit" className="control btn btn-primary wz-cta" disabled={busy || name.trim() === "" || backendId === null}>
					Create
				</button>
			</Nav>
		</form>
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
