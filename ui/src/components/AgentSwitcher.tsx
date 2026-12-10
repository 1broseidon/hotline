import type { Terminal } from "@xterm/xterm";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { ConfigChoice, HarnessSetup } from "../generated/contract";
import { type Agent, type AgentRow, agentPage, anyChecking, atTheDesk, canonicalAgent, FIRST_CLASS, HOTLINE, keepPlaces, linkHost, modelFor, osc8Link, otherGroups, type RowKey, SETS_UP_AT_DESK, SETUP_DOCS, signInTerminal, type Switching, wholeLink } from "../agents";
import { CheckIcon, ChevronDownIcon, CloseIcon } from "../icons";
import { openLink } from "../native";
import { refreshRoomRead, useRoomRead } from "../roomReads";
import { useRoomSettings } from "../room";
import { HotlineMark } from "../ui/HotlineMark";
import { onTablistKey } from "../ui/Menu";
import { harnessMark, Mark } from "../ui/Mark";
import { wire, type RosterEntry } from "../wire";
import { monoCell, monoFace, openPrivateTerminal } from "./AgentSignIn";
import { ModelPage, type ModelChoices, type Shown } from "./ModelPicker";
import { hotlineModel } from "./Pickers";

/**
 * The agents a teammate could run on, as the switcher shows them, and the
 * one switch it is part-way through or that last did not land.
 */
function useAgents({ entry, models, onSaid }: { entry: RosterEntry; models: ConfigChoice[]; onSaid(said: string | null): void }) {
	const { persona, session } = entry;
	const backends = useRoomRead("backends.list", "", true);
	const openedWith = useRef(backends);
	const { defaultModelId, lastModelId } = useRoomSettings();
	const agents: Agent[] = (backends ?? []).map((backend) => ({
		id: backend.id,
		name: backend.name,
		unavailable: backend.unavailable ?? undefined,
		signIn: backend.signIn ?? undefined,
		checking: backend.checking ?? undefined,
		// Hotline Agent runs the room's models; a harness, what it last offered here.
		models: backend.id === HOTLINE ? models : backend.id === persona.backendId && session.models.length > 0 ? session.models : (backend.models ?? []),
	}));
	// An agent's first look is under way: the list is read again until it
	// lands, and the row's "Checking" gives way to what the look found.
	const checking = anyChecking(agents);
	useEffect(() => {
		if (!checking) return;
		const again = setInterval(() => refreshRoomRead("backends.list"), CHECK_AGAIN_MS);
		return () => clearInterval(again);
	}, [checking]);
	// Before the agents are read, Hotline Agent and the teammate's own still stand.
	if (!agents.some((agent) => agent.id === HOTLINE)) agents.unshift({ id: HOTLINE, name: "Hotline Agent", models });
	if (!agents.some((agent) => agent.id === canonicalAgent(persona.backendId))) agents.push({ id: persona.backendId, name: persona.backendId, models: session.models });
	// The desk says where a switch stands (`session.agentSwitch`): on its way,
	// waiting for a turn, or why it did not land, the teammate back on the
	// agent it ran on. What was pressed stands until the desk has said.
	const told = session.agentSwitch;
	const desk: Switching | null =
		told === undefined
			? null
			: { backendId: told.backendId, waiting: told.waiting === true, failed: told.failure === undefined ? undefined : { kind: told.failure, said: told.said } };
	const [pressed, setPressed] = useState<Switching | null>(null);
	const busy = session.state === "thinking" || session.state === "starting";
	const toldKey = told === undefined ? null : `${told.backendId}|${told.waiting === true}|${told.failure ?? ""}`;
	useEffect(() => {
		if (toldKey !== null) setPressed(null);
	}, [toldKey]);
	// A switch that did not land for want of a sign-in has nothing more to
	// say once the agent is signed in on its row: until the desk says more.
	const [signedPast, setSignedPast] = useState<string | null>(null);
	// Agents signed in on their rows while the page is open, and whether by
	// an API key: each moves under Ready, a press away.
	const [signedHere, setSignedHere] = useState<ReadonlyMap<string, boolean>>(new Map());
	// Agents set up on their rows while the page is open: likewise.
	const [setUpHere, setSetUpHere] = useState<ReadonlySet<string>>(new Set());
	const deskSays = desk !== null && desk.failed !== undefined && signedPast === toldKey ? null : desk;
	const switchTo = (backendId: string, modelId: string | undefined) => {
		onSaid(null);
		setPressed({ backendId, waiting: busy });
		void wire.command("session.set_backend", { personaId: persona.id, backendId, ...(modelId !== undefined ? { modelId } : {}) }).then(
			() => setPressed((was) => (was?.backendId === backendId ? null : was)),
			// A desk that says nothing of switches still has its refusal said on the row.
			(error: Error) => setPressed({ backendId, waiting: false, failed: { kind: refusalKind(error.message), said: error.message } }),
		);
	};
	return {
		agents,
		inUse: persona.backendId,
		switching: pressed ?? deskSays,
		switchTo,
		/**
		 * Whether the desk's list has been read since the page opened (not the
		 * copy kept from the last time): rows keep their places from then.
		 */
		loaded: backends !== undefined && backends !== openedWith.current,
		signedHere,
		/** An agent signed in on its row: the row moves under Ready, a press away; the teammate stays. */
		signedIn: (backendId: string, withKey: boolean) => {
			setPressed((was) => (was?.backendId === backendId && was.failed !== undefined ? null : was));
			if (told?.backendId === backendId) setSignedPast(toldKey);
			setSignedHere((was) => new Map(was).set(backendId, withKey));
			refreshRoomRead("backends.list");
		},
		setUpHere,
		/** An agent set up on its row: the row says so where it stands, the teammate stays. */
		setUp: (backendId: string) => {
			setPressed((was) => (was?.backendId === backendId && was.failed !== undefined ? null : was));
			if (told?.backendId === backendId) setSignedPast(toldKey);
			setSetUpHere((was) => new Set(was).add(backendId));
			refreshRoomRead("backends.list");
		},
		/** The model a press on Hotline Agent's row runs: the room's default. */
		hotlineModel: hotlineModel(undefined, defaultModelId, lastModelId, models) || null,
	};
}

/** A refusal of `session.set_backend`, by its words (wire/commands/models.rs), for a desk that does not say it. */
function refusalKind(said: string): string {
	if (said.includes(" is not ready: ")) return "not_ready";
	if (said.startsWith("There is no agent ")) return "no_agent";
	return "unknown";
}

/** The strip's last mark: every agent the desk lists past the first-class ones. */
const OTHERS = "others";

/** How an agent stands when it cannot be switched to yet: its mark is dimmed in the strip. */
const NOT_READY: ReadonlySet<string> = new Set(["sign-in", "missing", "no-account", "checking", "failed"]);

/** How an agent stands when the page lists its models: in use, ready, or being moved to. */
const LISTS_MODELS: ReadonlySet<string> = new Set(["in-use", "ready", "starting"]);

/** Stands for the model of a harness that lists none: a press switches with no model named. */
const OWN_MODEL = "";

/** The useAgents the page's parts are handed: a switch pressed here also says which model, so its row beats. */
type Switcher = ReturnType<typeof useAgents>;

/**
 * The menu's one Agent page (owner's pick, 2026-12-09): a strip of the
 * first-class agents' marks, and a last one for the rest, over the agent
 * looked at. It opens on the agent in use. Looking at another changes
 * nothing: a ready one lists its models, and one picked moves the teammate
 * there on it in one press; one that needs something says so, with the one
 * key that does it. A switch that lands leaves the page where it is, the
 * agent looked at now the one in use.
 */
export function AgentPage({
	entry,
	models,
	choices,
	extra,
	notice,
	permissions,
	onBack,
	onSaid,
	onProviders,
}: {
	entry: RosterEntry;
	/** The room's models: Hotline Agent's. */
	models: ConfigChoice[];
	/** The agent in use's model, effort and the rest, and what changes each. */
	choices: ModelChoices;
	extra?: ReactNode;
	notice?: ReactNode;
	/** What the teammate may do on the agent in use. */
	permissions?: ReactNode;
	onBack(): void;
	onSaid(said: string | null): void;
	/** Settings › Providers, where Hotline Agent's accounts are connected. */
	onProviders(): void;
}) {
	const agents = useAgents({ entry, models, onSaid });
	// The model pressed to switch, so its row beats while the switch is on its way.
	const [picked, setPicked] = useState<{ backendId: string; modelId: string } | null>(null);
	const switcher: Switcher = {
		...agents,
		switchTo: (backendId, modelId) => {
			setPicked({ backendId: canonicalAgent(backendId), modelId: modelId ?? OWN_MODEL });
			agents.switchTo(backendId, modelId);
		},
	};
	const { first, others } = agentPage(switcher.agents, switcher.inUse, switcher.switching, switcher.signedHere, switcher.setUpHere);
	const tabOf = (id: string) => (FIRST_CLASS.includes(id) ? id : OTHERS);
	const runsOn = canonicalAgent(switcher.inUse);
	const tabs = [...first.map((row) => ({ id: row.id, name: row.name, dim: NOT_READY.has(row.state.kind) })), ...(others.length > 0 ? [{ id: OTHERS, name: "Other agents", dim: false }] : [])];
	// The mark pressed last; until one is, the agent in use, wherever it moves.
	const [looked, setLooked] = useState<string | null>(null);
	const shownTab = looked !== null && tabs.some((tab) => tab.id === looked) ? looked : tabOf(runsOn);
	// The dot is on the agent the teammate runs on, or is on its way to.
	const moving = switcher.switching !== null && switcher.switching.failed === undefined ? canonicalAgent(switcher.switching.backendId) : null;
	const row = first.find((one) => one.id === shownTab);
	const inUseOther = others.find((one) => one.state.kind === "in-use");

	let shown: Shown = { kind: "in-use" };
	let name = row?.name ?? switcher.agents.find((agent) => canonicalAgent(agent.id) === shownTab)?.name ?? "Agent";
	let line: ReactNode = null;
	if (shownTab === OTHERS) {
		if (inUseOther !== undefined) name = inUseOther.name;
		else {
			shown = { kind: "none" };
			name = "Other agents";
			line = <p className="state-line">Less tested · Pick one to switch</p>;
		}
	} else if (row !== undefined && (row.state.kind === "ready" || row.state.kind === "starting")) {
		const { state } = row;
		shown = {
			kind: "pick",
			backendId: row.id,
			name: row.name,
			// A harness that lists none still runs: on its own model.
			models: row.models.length > 0 ? row.models : [{ id: OWN_MODEL, name: "Its own model" }],
			beating: state.kind === "starting" && picked?.backendId === row.id ? picked.modelId : null,
			onPick: (modelId) => switcher.switchTo(row.id, modelId === OWN_MODEL ? undefined : modelId),
		};
		line =
			state.kind === "starting" ? (
				<p className="state-line" data-tone="moving" role="status">
					{state.waiting ? "After this turn" : "Starting"}
				</p>
			) : (
				<p className="state-line">{state.withKey === true ? "Signed in with API key" : "Ready · Pick a model to switch"}</p>
			);
	} else if (row !== undefined && row.state.kind !== "in-use") shown = { kind: "none" };

	// What an agent that needs something says, and its key: one each, kept
	// while another is looked at, so a sign-in under way goes on meanwhile.
	const needs = first.filter((one) => !LISTS_MODELS.has(one.state.kind));
	const head = (
		<>
			<AgentStrip tabs={tabs} shown={shownTab} dot={tabOf(moving ?? runsOn)} onLook={setLooked} />
			<h2 className="agent-name">{name}</h2>
			{line}
			{needs.map((one) => (
				<div key={one.id} className="agent-need" hidden={one.id !== shownTab}>
					<AgentNeed row={one} switcher={switcher} onProviders={onProviders} />
				</div>
			))}
		</>
	);
	return (
		<ModelPage
			{...choices}
			extra={extra}
			notice={notice}
			permissions={permissions}
			head={head}
			shown={shown}
			after={others.length > 0 ? <OtherAgents rows={others} labelled={inUseOther !== undefined} hidden={shownTab !== OTHERS} switcher={switcher} onProviders={onProviders} /> : undefined}
			onBack={onBack}
		/>
	);
}

/**
 * The page's strip: one mark per first-class agent and a last one for the
 * rest. The one looked at is filled and ringed; the agent in use carries
 * the dot; one that cannot be switched to yet is dimmed until looked at.
 * The arrows move along it.
 */
function AgentStrip({ tabs, shown, dot, onLook }: { tabs: { id: string; name: string; dim: boolean }[]; shown: string; dot: string; onLook(id: string): void }) {
	return (
		<div className="agent-strip" role="tablist" aria-label="Agents" onKeyDown={onTablistKey}>
			{tabs.map((tab) => {
				const selected = tab.id === shown;
				return (
					<button
						key={tab.id}
						type="button"
						role="tab"
						className="agent-tab"
						aria-selected={selected}
						aria-label={tab.id === dot ? `${tab.name}, in use` : tab.name}
						title={tab.name}
						tabIndex={selected ? 0 : -1}
						data-dim={(tab.dim && !selected) || undefined}
						onClick={() => onLook(tab.id)}
					>
						{tab.id === OTHERS ? (
							<span className="agent-tab-more" aria-hidden="true">
								···
							</span>
						) : tab.id === HOTLINE ? (
							<HotlineMark width={18} plain />
						) : (
							<Mark id={harnessMark(tab.id)} size={18} />
						)}
						{tab.id === dot && <span className="agent-tab-dot" aria-hidden="true" />}
					</button>
				);
			})}
		</div>
	);
}

/**
 * The agents past the first-class ones, said to be less tested: ready ones
 * a press away, those that want a sign-in under Needs setup, and, folded,
 * those not installed. Kept, hidden, while another mark is looked at, so a
 * sign-in on one of its rows goes on meanwhile. Under the agent in use when
 * it is one of them (`labelled`).
 */
function OtherAgents({ rows, labelled, hidden, switcher, onProviders }: { rows: AgentRow[]; labelled: boolean; hidden: boolean; switcher: Switcher; onProviders(): void }) {
	const [unfolded, setUnfolded] = useState(false);
	const placed = useRef(new Map<string, "ready" | "setup" | "missing">());
	const groups = otherGroups(rows);
	const order = switcher.agents.map((agent) => agent.id);
	const { ready, setup, missing } = switcher.loaded ? keepPlaces(groups, placed.current, (id) => order.indexOf(id), switcher.signedHere.keys()) : groups;
	const row = (agent: AgentRow) => <AgentRowView key={agent.id} row={agent} switcher={switcher} onProviders={onProviders} />;
	return (
		<div className="agent-others" hidden={hidden}>
			{labelled && <h3 className="menu-label">Other agents</h3>}
			{/* The one in use is the page itself, over the list. */}
			{ready.filter((agent) => agent.state.kind !== "in-use").map(row)}
			{setup.length > 0 && (
				<>
					<h3 className="menu-label">Needs setup</h3>
					{setup.map(row)}
				</>
			)}
			{missing.length > 0 && (
				<>
					<hr className="menu-rule" />
					<button type="button" className="model-page-row agent-fold" aria-expanded={unfolded} onClick={() => setUnfolded((was) => !was)}>
						<span className="menu-row-icon" />
						<span className="model-page-name">Not installed</span>
						<span className="agent-fold-count">{missing.length}</span>
						<ChevronDownIcon className="model-page-chevron" />
					</button>
					{/* Under "Not installed" each row is its name alone: the fold already says why. */}
					{unfolded && missing.map((agent) => <AgentRowView key={agent.id} row={agent} folded switcher={switcher} onProviders={onProviders} />)}
				</>
			)}
		</div>
	);
}

/** An agent's own mark: Hotline Agent's is the app's, a harness's its maker's, else the blank. */
function AgentMark({ id }: { id: string }) {
	return <span className="agent-mark">{id === HOTLINE ? <HotlineMark width={16} plain /> : <Mark id={harnessMark(id)} size={16} />}</span>;
}

/** How often the list is read again while an agent's first look is under way. */
const CHECK_AGAIN_MS = 2_000;

/** The quiet key's words. Set up opens the docs, outside the window, but for an agent the desk sets up itself. */
const KEY_WORDS: Record<RowKey, string> = { "sign-in": "Sign in", "set-up": "Set up", connect: "Connect", "try-again": "Try again" };

/** What a key on an agent that needs something does: Set up opens the docs, Connect Providers, the rest switch again. */
function pressKey(which: RowKey, row: AgentRow, switcher: Switcher, onProviders: () => void) {
	if (which === "set-up") void openLink(SETUP_DOCS).catch(() => {});
	else if (which === "connect") onProviders();
	else switcher.switchTo(row.id, modelFor(row, switcher.hotlineModel)?.id);
}

/** A key on its own under the page's state line, flush left, or the quiet key at a row's right. */
function placeKey(stand: boolean, key: ReactNode) {
	return stand ? <div className="agent-need-key">{key}</div> : key;
}

/**
 * Where an agent stands, in words: the line under its name on a row, or
 * the page's state line under the agent looked at (`stand`). A line that
 * says what went wrong is in the danger tone, the desk's words its tooltip.
 */
function Line({ stand, text, tone, said, status = false }: { stand: boolean; text: string; tone?: "moving" | "danger" | undefined; said?: string | undefined; status?: boolean }) {
	const role = status ? "status" : undefined;
	if (stand)
		return (
			<p className="state-line" data-tone={tone} title={said} role={role}>
				{text}
			</p>
		);
	return (
		<span className="menu-row-under" data-tone={tone} title={said} role={role}>
			{tone === "danger" && <CloseIcon />}
			{tone === "danger" ? <span>{text}</span> : text}
		</span>
	);
}

/**
 * A first-class agent that needs something before the teammate can move
 * there, looked at: its state line, and the one key that does it, on its
 * own under the line. Signed in or set up here, it says so with no key.
 */
function AgentNeed({ row, switcher, onProviders }: { row: AgentRow; switcher: Switcher; onProviders(): void }) {
	const { state } = row;
	const atDesk = SETS_UP_AT_DESK.has(row.id);
	const key = (which: RowKey) =>
		placeKey(
			true,
			<button type="button" className="set-key agent-key" onClick={() => pressKey(which, row, switcher, onProviders)}>
				{KEY_WORDS[which]}
				{which === "set-up" && <span className="set-key-out">↗</span>}
			</button>,
		);
	const signedIn = (withKey: boolean) => switcher.signedIn(row.id, withKey);
	switch (state.kind) {
		case "sign-in":
			return <SignInRow stand backendId={row.id} name={row.name} idle={<Line stand text="Signed out" />} onLanded={signedIn} />;
		case "checking":
			return <Line stand text="Checking" />;
		case "signed-in":
			return <Line stand text={state.withKey ? "Signed in with API key" : "Signed in"} />;
		case "installed":
			return <Line stand text="Installed" />;
		case "missing":
			if (atDesk) return <SetUpRow stand backendId={row.id} idle={<Line stand text={state.reason} />} onDone={() => switcher.setUp(row.id)} />;
			return (
				<>
					<Line stand text={state.reason} />
					{key("set-up")}
				</>
			);
		case "no-account":
			return (
				<>
					<Line stand text="No account connected" />
					{key("connect")}
				</>
			);
		case "failed": {
			const said = <Line stand text={state.words} tone="danger" said={state.said} />;
			if (state.key === "sign-in") return <SignInRow stand backendId={row.id} name={row.name} idle={said} onLanded={signedIn} />;
			if (state.key === "set-up" && atDesk) return <SetUpRow stand backendId={row.id} idle={said} onDone={() => switcher.setUp(row.id)} />;
			return (
				<>
					{said}
					{state.key !== null && key(state.key)}
				</>
			);
		}
		default:
			return null;
	}
}

/**
 * One of the other agents' rows. The left column holds its mark and
 * nothing else; the right holds one thing: the tick while the teammate
 * moves to it, a quiet key where something is needed first, nothing where
 * a press switches.
 */
function AgentRowView({
	row,
	folded = false,
	switcher,
	onProviders,
}: {
	row: AgentRow;
	/** Under the folded "Not installed": one line, its name and its key; why is its tooltip. */
	folded?: boolean;
	switcher: Switcher;
	onProviders(): void;
}) {
	const { state } = row;
	const key = (which: RowKey) => (
		<button type="button" className="set-key" onClick={() => pressKey(which, row, switcher, onProviders)}>
			{KEY_WORDS[which]}
			{which === "set-up" && <span className="set-key-out">↗</span>}
		</button>
	);
	// Set up that the desk does itself: on the row, as a sign-in is.
	const atDesk = SETS_UP_AT_DESK.has(row.id);
	const mark = (
		<span className="menu-row-icon">
			<AgentMark id={row.id} />
		</span>
	);
	const title = <span className="menu-row-title">{row.name}</span>;
	const words = (under: ReactNode) => (
		<span className="menu-row-words">
			{title}
			{under}
		</span>
	);
	const under = (text: string, tone?: "moving") => <Line stand={false} text={text} tone={tone} />;
	const still = (inner: ReactNode, inUse = false) => (
		<div className="menu-row agent-row" data-in-use={inUse || undefined} data-plain="">
			{inner}
		</div>
	);
	const signedIn = (withKey: boolean) => switcher.signedIn(row.id, withKey);
	switch (state.kind) {
		case "in-use":
			return still(
				<>
					{mark}
					{words(null)}
					<span className="agent-check">
						<CheckIcon />
					</span>
				</>,
				true,
			);
		case "ready":
			return (
				<button type="button" className="menu-row agent-row" data-plain="" onClick={() => switcher.switchTo(row.id, modelFor(row, switcher.hotlineModel)?.id)}>
					{mark}
					{words(state.withKey === true ? under("Signed in with API key") : null)}
				</button>
			);
		case "starting":
			return still(
				<>
					{mark}
					{words(under(state.waiting ? "After this turn" : "Starting", "moving"))}
					<span className="agent-check beat" role="status" aria-label={state.waiting ? `Moving to ${row.name} after this turn` : `Starting ${row.name}`}>
						<CheckIcon />
					</span>
				</>,
				true,
			);
		case "checking":
			return (
				<div className="menu-row agent-row" data-checking="" data-plain="" aria-disabled="true">
					{mark}
					{words(under("Checking"))}
				</div>
			);
		case "installed":
			return still(
				<>
					{mark}
					{words(under("Installed"))}
					<span className="agent-signed" role="img" aria-label="Installed">
						<CheckIcon />
					</span>
				</>,
			);
		case "signed-in":
			return still(
				<>
					{mark}
					{words(under(state.withKey ? "Signed in with API key" : "Signed in"))}
					<span className="agent-signed" role="img" aria-label="Signed in">
						<CheckIcon />
					</span>
				</>,
			);
		case "sign-in":
			return <SignInRow backendId={row.id} name={row.name} mark={mark} title={title} idle={under("Signed out")} onLanded={signedIn} />;
		case "missing":
			if (atDesk && !folded) return <SetUpRow backendId={row.id} mark={mark} title={title} idle={under(state.reason)} onDone={() => switcher.setUp(row.id)} />;
			return still(
				<>
					{mark}
					{folded ? (
						<span className="menu-row-words" title={state.reason}>
							{title}
						</span>
					) : (
						words(under(state.reason))
					)}
					{key("set-up")}
				</>,
			);
		case "no-account":
			return still(
				<>
					{mark}
					{words(under("No account connected"))}
					{key("connect")}
				</>,
			);
		case "failed": {
			const said = <Line stand={false} text={state.words} tone="danger" said={state.said} />;
			if (state.key === "sign-in") return <SignInRow backendId={row.id} name={row.name} mark={mark} title={title} idle={said} onLanded={signedIn} />;
			if (state.key === "set-up" && atDesk) return <SetUpRow backendId={row.id} mark={mark} title={title} idle={said} onDone={() => switcher.setUp(row.id)} />;
			return still(
				<>
					{mark}
					{words(said)}
					{state.key !== null && key(state.key)}
				</>,
			);
		}
	}
}

/** How often a set-up under way is asked where it stands. */
const SETUP_FOLLOW_MS = 500;

/** A set-up the desk refuses for good here: pressing again would say the same. */
const SETUP_FINAL = new Set(["Set up at the desk", "Not offered here", "Your own copy works"]);

/** Where a set-up on an agent's row has got. */
type SetUpFlow = { k: "idle" } | { k: "installing" } | { k: "failed"; said: string };

/**
 * Sets an agent's program up from its row (`harness.setup`, then
 * `harness.setup_status` until it settles; the desk's own seat only, any
 * other is told "Set up at the desk"). A set-up already under way when the
 * row appears is followed, not started again. The flow changes only when
 * where it stands changes, so the row does not flicker as it is followed.
 */
function useSetUp(backendId: string, onDone: () => void) {
	const [flow, setFlow] = useState<SetUpFlow>({ k: "idle" });
	const live = useRef<{ gone: boolean; timer?: ReturnType<typeof setTimeout> }>({ gone: false });
	const told = useRef(onDone);
	told.current = onDone;
	const failed = (said: string) => {
		if (!live.current.gone) setFlow((was) => (was.k === "failed" && was.said === said ? was : { k: "failed", said }));
	};
	const settle = (setup: HarnessSetup) => {
		if (live.current.gone) return;
		if (setup.state === "installing") {
			setFlow((was) => (was.k === "installing" ? was : { k: "installing" }));
			clearTimeout(live.current.timer);
			live.current.timer = setTimeout(follow, SETUP_FOLLOW_MS);
		} else if (setup.state === "installed" || setup.state === "own") {
			setFlow({ k: "idle" });
			told.current();
		} else {
			failed(setup.error ?? "Set up didn't finish");
		}
	};
	const follow = () => {
		if (live.current.gone) return;
		wire.command("harness.setup_status", { backendId }).then(settle, (error: Error) => failed(error.message));
	};
	const settleRef = useRef(settle);
	settleRef.current = settle;
	useEffect(() => {
		const state = live.current;
		state.gone = false;
		// One already under way (started before the page opened) is followed.
		wire.command("harness.setup_status", { backendId }).then(
			(setup) => {
				if (setup.state === "installing") settleRef.current(setup);
			},
			() => {},
		);
		return () => {
			state.gone = true;
			clearTimeout(state.timer);
		};
	}, [backendId]);
	const start = () => {
		setFlow({ k: "installing" });
		wire.command("harness.setup", { backendId }).then(settle, (error: Error) => failed(error.message));
	};
	return { flow, start };
}

/**
 * An agent whose Set up the desk does itself, on its row or looked at on
 * the page (`stand`): Set up installs Hotline's own copy of its program,
 * the line saying "Setting up" until it settles; set up, it says so where it
 * stands (Ready once the page opens again). A failure is said in the desk's
 * few words, with Try again where pressing again could help.
 */
function SetUpRow({ stand = false, backendId, mark, title, idle, onDone }: { stand?: boolean; backendId: string; mark?: ReactNode; title?: ReactNode; idle: ReactNode; onDone(): void }) {
	const { flow, start } = useSetUp(backendId, onDone);
	const desk = flow.k === "failed" ? atTheDesk(flow.said) : null;
	const under =
		flow.k === "installing" ? (
			<Line stand={stand} text="Setting up" tone="moving" status />
		) : desk !== null ? (
			<Line stand={stand} text={desk} />
		) : flow.k === "failed" ? (
			<Line stand={stand} text={flow.said} tone="danger" />
		) : (
			idle
		);
	const key =
		flow.k === "installing" || (flow.k === "failed" && SETUP_FINAL.has(flow.said)) ? null : (
			<button type="button" className={stand ? "set-key agent-key" : "set-key"} onClick={start}>
				{flow.k === "failed" ? "Try again" : "Set up"}
			</button>
		);
	if (stand)
		return (
			<>
				{under}
				{key !== null && placeKey(true, key)}
			</>
		);
	return (
		<div className="menu-row agent-row" data-plain="">
			{mark}
			<span className="menu-row-words">
				{title}
				{under}
			</span>
			{key}
		</div>
	);
}

/** The sheet's terminal, and the login's PTY: as measured when Sign in was pressed. */
type TerminalSize = { cols: number; rows: number; fontFamily: string };

type SignInFlow =
	| { k: "idle" }
	| { k: "starting" }
	| { k: "running"; id: string; method?: "agent" | "terminal" | "api-key" | undefined; size: TerminalSize }
	| { k: "landed"; withKey: boolean }
	| { k: "failed"; said: string };

/**
 * Signs an agent in from its row (`backend.auth.*`, the desk's own seat),
 * with no teammate moved onto it. Its terminal output, when its login is a
 * terminal one, goes to `toTerminal` and nowhere else. Leaving the row (the
 * page or the pane closing) cancels a sign-in still under way.
 */
function useRowSignIn(backendId: string, onLanded: (withKey: boolean) => void, toTerminal: (output: string) => void) {
	const [flow, setFlow] = useState<SignInFlow>({ k: "idle" });
	const live = useRef<{ id: string | null; timer?: ReturnType<typeof setTimeout>; gone: boolean }>({ id: null, gone: false });
	const told = useRef({ onLanded, toTerminal });
	told.current = { onLanded, toTerminal };
	const end = () => {
		const { id } = live.current;
		clearTimeout(live.current.timer);
		live.current.id = null;
		if (id !== null) void wire.command("backend.auth.cancel", { backendId, id }).catch(() => {});
	};
	useEffect(() => {
		const state = live.current;
		// Here again: React mounts twice in development, and the first
		// leaving must not end every sign-in pressed after it.
		state.gone = false;
		return () => {
			state.gone = true;
			clearTimeout(state.timer);
			const { id } = state;
			state.id = null;
			if (id !== null) void wire.command("backend.auth.cancel", { backendId, id }).catch(() => {});
		};
	}, [backendId]);
	const failed = (said: string) => {
		end();
		if (!live.current.gone) setFlow({ k: "failed", said });
	};
	const poll = (id: string, size: TerminalSize) => {
		if (live.current.gone || live.current.id !== id) return;
		wire.command("backend.auth.poll", { backendId, id }).then(
			(status) => {
				if (live.current.gone || live.current.id !== id) return;
				if (status.output) told.current.toTerminal(status.output);
				if (status.state === "succeeded") {
					live.current.id = null;
					const withKey = status.method === "api-key";
					setFlow({ k: "landed", withKey });
					told.current.onLanded(withKey);
				} else if (status.state === "failed") {
					failed(status.error ?? "Sign-in did not finish.");
				} else {
					setFlow({ k: "running", id, method: status.method, size });
					live.current.timer = setTimeout(() => poll(id, size), 200);
				}
			},
			(error: Error) => failed(error.message),
		);
	};
	const start = () => {
		end();
		setFlow({ k: "starting" });
		// The size the sheet will show a terminal login at, which the desk gives its PTY.
		const fontFamily = monoFace();
		const size = { ...signInTerminal(window.innerWidth || 1280, monoCell(fontFamily)), fontFamily };
		wire.command("backend.auth.start", { backendId, cols: size.cols, rows: size.rows }).then(
			({ id }) => {
				if (live.current.gone) {
					void wire.command("backend.auth.cancel", { backendId, id }).catch(() => {});
					return;
				}
				live.current.id = id;
				setFlow({ k: "running", id, size });
				poll(id, size);
			},
			(error: Error) => failed(error.message),
		);
	};
	const cancel = () => {
		end();
		setFlow({ k: "idle" });
	};
	const input = (text: string) => {
		const { id } = live.current;
		if (id !== null) void wire.command("backend.auth.input", { backendId, id, input: text }).catch((error: Error) => failed(error.message));
	};
	return { flow, start, cancel, input };
}

/**
 * An agent that wants a sign-in, on its row or looked at on the page
 * (`stand`): Sign in runs the agent's own login right here, the line saying
 * where it has got, Cancel ending it. A terminal login opens in a sheet over
 * the window; the page stays as it is. Signed in, it says so where it
 * stands, its models a press away once the desk's list says so; the
 * teammate stays on the agent it is on.
 */
function SignInRow({
	stand = false,
	backendId,
	name,
	mark,
	title,
	idle,
	onLanded,
}: {
	stand?: boolean;
	backendId: string;
	name: string;
	mark?: ReactNode;
	title?: ReactNode;
	idle: ReactNode;
	onLanded(withKey: boolean): void;
}) {
	const terminal = useRef<{ term: Terminal | null; held: string[] }>({ term: null, held: [] });
	const toTerminal = (output: string) => {
		const { term } = terminal.current;
		if (term === null) terminal.current.held.push(output);
		else term.write(output);
	};
	const signIn = useRowSignIn(backendId, onLanded, toTerminal);
	const { flow } = signIn;
	const line = (text: string, tone?: "moving" | "danger", said?: string) => <Line stand={stand} text={text} tone={tone} said={said} status={tone !== "danger"} />;
	const desk = flow.k === "failed" ? atTheDesk(flow.said) : null;
	const under =
		flow.k === "idle"
			? idle
			: desk !== null
				? line(desk)
				: flow.k === "failed"
					? line("Sign-in didn't finish", "danger", flow.said)
				: flow.k === "landed"
					? line(flow.withKey ? "Signed in with API key" : "Signed in", "moving")
					: flow.k === "running" && flow.method === "agent"
						? line("Finish in your browser", "moving")
						: flow.k === "running" && flow.method === "terminal"
							? line("Finish in the terminal", "moving")
							: line("Signing in", "moving");
	const going = flow.k === "starting" || flow.k === "running";
	const keyClass = stand ? "set-key agent-key" : "set-key";
	const key = going ? (
		<button type="button" className={keyClass} onClick={signIn.cancel} aria-label={`Cancel signing in to ${name}`}>
			Cancel
		</button>
	) : flow.k === "landed" || desk !== null ? null : (
		<button type="button" className={keyClass} onClick={signIn.start}>
			{flow.k === "failed" ? "Try again" : "Sign in"}
		</button>
	);
	const sheet = flow.k === "running" && flow.method === "terminal" && <SignInSheet name={name} size={flow.size} terminal={terminal} onInput={signIn.input} onClose={signIn.cancel} />;
	if (stand)
		return (
			<>
				{under}
				{key !== null && placeKey(true, key)}
				{sheet}
			</>
		);
	return (
		<>
			<div className="menu-row agent-row" data-plain="">
				{mark}
				<span className="menu-row-words">
					{title}
					{under}
				</span>
				{key}
			</div>
			{sheet}
		</>
	);
}

/**
 * A terminal login, in a sheet over the window: the pane is too narrow for
 * one. Titled with the agent, its terminal sized when Sign in was pressed
 * (the login's PTY is the same size), output held before it opened written
 * first. Closing it is Cancel, as leaving every sign-in here is (the card's
 * terminal, a provider's login): the close key, or Escape outside the
 * terminal. A press beside it does not close it, since coming back from the
 * browser with a click must not end the login.
 */
function SignInSheet({ name, size, terminal, onInput, onClose }: { name: string; size: TerminalSize; terminal: { current: { term: Terminal | null; held: string[] } }; onInput(input: string): void; onClose(): void }) {
	const host = useRef<HTMLDivElement>(null);
	const typed = useRef(onInput);
	typed.current = onInput;
	// The sign-in address, once the terminal shows one whole (agents.ts
	// `wholeLink`), or names one as a link of its own (OSC 8).
	const [link, setLink] = useState<string | null>(null);
	useEffect(() => {
		let gone = false;
		let opened: Terminal | null = null;
		if (host.current !== null)
			void openPrivateTerminal(host.current, (input) => typed.current(input), size).then(
				(term) => {
					if (gone) {
						term.dispose();
						return;
					}
					opened = term;
					let named: string | null = null;
					term.parser.registerOscHandler(8, (data) => {
						named = osc8Link(data) ?? named;
						return false;
					});
					term.onWriteParsed(() => {
						const buffer = term.buffer.active;
						const rows = [];
						for (let at = 0; at < buffer.length; at++) {
							const row = buffer.getLine(at);
							if (row !== undefined) rows.push({ text: row.translateToString(true), wrapped: row.isWrapped });
						}
						setLink(named ?? wholeLink(rows, term.cols));
					});
					for (const output of terminal.current.held.splice(0)) term.write(output);
					terminal.current.term = term;
					term.focus();
				},
				() => {},
			);
		return () => {
			gone = true;
			terminal.current.term = null;
			opened?.dispose();
		};
	}, [terminal, size]);
	return createPortal(
		<div className="signin-sheet-scrim">
			<div
				className="signin-sheet"
				role="dialog"
				aria-modal="true"
				aria-label={`Sign in to ${name}`}
				onKeyDown={(event) => {
					if (event.key !== "Escape") return;
					event.stopPropagation();
					onClose();
				}}
			>
				<div className="signin-sheet-head">
					<h2 className="signin-sheet-title">Sign in to {name}</h2>
					<button type="button" className="control btn-icon" title="Close" aria-label="Close" onClick={onClose}>
						<CloseIcon />
					</button>
				</div>
				<div className="signin-sheet-well">
					{/* biome-ignore lint/a11y/noStaticElementInteractions: the terminal inside takes the keys; this only keeps the window's shortcuts from firing as they pass. */}
					<div ref={host} data-private-terminal onKeyDown={(event) => event.stopPropagation()} />
				</div>
				<div className="signin-sheet-foot">
					<p className="signin-sheet-note">Stays out of the conversation</p>
					{link !== null && (
						<button type="button" className="set-key signin-sheet-open" title={link} onClick={() => void openLink(link).catch(() => {})}>
							<span>Open {linkHost(link)}</span>
						</button>
					)}
				</div>
			</div>
		</div>,
		document.body,
	);
}
