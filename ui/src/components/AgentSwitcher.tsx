import type { Terminal } from "@xterm/xterm";
import { type ReactNode, useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { ConfigChoice, HarnessSetup } from "../generated/contract";
import { type Agent, type AgentRow, agentPage, anyChecking, atTheDesk, canonicalAgent, doorWords, FIRST_CLASS, HOTLINE, keepPlaces, type LinePart, linkHost, modelFor, osc8Link, otherGroups, type RowKey, SETS_UP_AT_DESK, SETUP_DOCS, shedSteps, signInTerminal, type Switching, wholeLink } from "../agents";
import { CheckIcon, ChevronDownIcon, ChevronRightIcon, CloseIcon } from "../icons";
import { openLink } from "../native";
import { refreshRoomRead, useRoomRead } from "../roomReads";
import { useRoomSettings } from "../room";
import { HotlineMark } from "../ui/HotlineMark";
import { harnessMark, Mark } from "../ui/Mark";
import { Scroll } from "../ui/Scroll";
import { wire, type RosterEntry } from "../wire";
import { monoCell, monoFace, openPrivateTerminal } from "./AgentSignIn";
import { modelWords } from "./ModelPicker";
import { hotlineModel, useModelChoices } from "./Pickers";

/**
 * The agents a teammate could run on, as the switcher shows them, and the
 * one switch it is part-way through or that last did not land.
 */
function useAgents({ entry, models, onSaid, onLanded }: { entry: RosterEntry; models: ConfigChoice[]; onSaid(said: string | null): void; onLanded(): void }) {
	const { persona, session } = entry;
	const backends = useRoomRead("backends.list", "", true);
	const openedWith = useRef(backends);
	const { defaultModelId, lastModelId } = useRoomSettings();
	const { choices } = useModelChoices({ entry, models, onSaid });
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
	// A switch pressed here that has landed opens the new agent's own page,
	// where its model is chosen and Back is the menu (owner, 2026-12-09): the
	// list has nothing more to say. One that did not land stays, with why.
	const asked = useRef<string | null>(null);
	const runsOn = canonicalAgent(persona.backendId);
	const failed = (pressed ?? deskSays)?.failed !== undefined;
	const settled = pressed === null && told === undefined;
	const landed = useRef(onLanded);
	landed.current = onLanded;
	useEffect(() => {
		if (asked.current === null) return;
		if (failed) asked.current = null;
		else if (settled && asked.current === runsOn) {
			asked.current = null;
			landed.current();
		}
	}, [runsOn, failed, settled]);
	const switchTo = (backendId: string, modelId: string | undefined) => {
		onSaid(null);
		asked.current = canonicalAgent(backendId);
		setPressed({ backendId, waiting: busy });
		void wire.command("session.set_backend", { personaId: persona.id, backendId, ...(modelId !== undefined ? { modelId } : {}) }).then(
			() => setPressed((was) => (was?.backendId === backendId ? null : was)),
			// A desk that says nothing of switches still has its refusal said on the row.
			(error: Error) => setPressed({ backendId, waiting: false, failed: { kind: refusalKind(error.message), said: error.message } }),
		);
	};
	const words = modelWords(choices);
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
		/** The line under the agent in use. */
		parts: words.parts,
		/** The model the Agent row names. */
		model: words.model,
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

/**
 * The Agent page of the conversation's menu (owner's pick, 2026-12-08):
 * the first-class agents in their fixed order, those ready over those that
 * need setting up, then a door to the rest. A ready row is pressed to move
 * the teammate there; the one in use carries the tick and opens its own
 * page; one that needs something has the one quiet key that does it.
 */
export function AgentsPage({
	entry,
	models,
	onSaid,
	onOpenAgent,
	onOthers,
	onProviders,
}: {
	entry: RosterEntry;
	models: ConfigChoice[];
	onSaid(said: string | null): void;
	/** The agent in use's own page. */
	onOpenAgent(): void;
	/** Other agents, a page under this one. */
	onOthers(): void;
	/** Settings › Providers, where Hotline Agent's accounts are connected. */
	onProviders(): void;
}) {
	const switcher = useAgents({ entry, models, onSaid, onLanded: onOpenAgent });
	// The agents' lists and sign-ins fill in later: read again as the page opens.
	useEffect(() => refreshRoomRead("backends.list"), []);
	// Rows keep the places the page opened with: a check or a set-up that
	// lands changes its row in place, and the page regroups when next opened.
	// One signed in on its row moves under Ready at once.
	const placed = useRef(new Map<string, "ready" | "setup">());
	const page = agentPage(switcher.agents, switcher.inUse, switcher.switching, switcher.signedHere, switcher.setUpHere);
	const { ready, setup } = switcher.loaded ? keepPlaces({ ready: page.ready, setup: page.setup }, placed.current, (id) => FIRST_CLASS.indexOf(id), switcher.signedHere.keys()) : page;
	const { others } = page;
	const row = (agent: AgentRow) => <AgentRowView key={agent.id} row={agent} switcher={switcher} onOpenAgent={onOpenAgent} onProviders={onProviders} />;
	return (
		<Scroll className="menu-scroll">
			<div className="menu-body agent-switcher">
				<h3 className="menu-label">Ready</h3>
				{ready.map(row)}
				{setup.length > 0 && (
					<>
						<h3 className="menu-label">Needs setup</h3>
						{setup.map(row)}
					</>
				)}
				{others.length > 0 && (
					<>
						<hr className="menu-rule" />
						<button type="button" className="menu-row" data-quiet="" onClick={onOthers}>
							<span className="menu-row-icon" />
							<span className="menu-row-words">
								<span className="menu-row-title">Other agents</span>
								<span className="menu-row-under">{doorWords(others)}</span>
							</span>
							<ChevronRightIcon className="model-page-chevron" />
						</button>
					</>
				)}
			</div>
		</Scroll>
	);
}

/**
 * Behind the door: the agents the desk lists past the first five, said to
 * be less tested; ready, needing a sign-in, and, folded, not installed.
 */
export function OtherAgentsPage({ entry, models, onSaid, onOpenAgent, onProviders }: { entry: RosterEntry; models: ConfigChoice[]; onSaid(said: string | null): void; onOpenAgent(): void; onProviders(): void }) {
	const switcher = useAgents({ entry, models, onSaid, onLanded: onOpenAgent });
	const [unfolded, setUnfolded] = useState(false);
	const placed = useRef(new Map<string, "ready" | "setup" | "missing">());
	const groups = otherGroups(agentPage(switcher.agents, switcher.inUse, switcher.switching, switcher.signedHere, switcher.setUpHere).others);
	const order = switcher.agents.map((agent) => agent.id);
	const { ready, setup, missing } = switcher.loaded ? keepPlaces(groups, placed.current, (id) => order.indexOf(id), switcher.signedHere.keys()) : groups;
	const row = (agent: AgentRow) => <AgentRowView key={agent.id} row={agent} plain switcher={switcher} onOpenAgent={onOpenAgent} onProviders={onProviders} />;
	return (
		<Scroll className="menu-scroll">
			<div className="menu-body agent-switcher">
				<p className="group-hint agent-door-hint">Less tested, may break</p>
				{ready.length > 0 && (
					<>
						<h3 className="menu-label">Ready</h3>
						{ready.map(row)}
					</>
				)}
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
						{unfolded && missing.map((agent) => <AgentRowView key={agent.id} row={agent} plain folded switcher={switcher} onOpenAgent={onOpenAgent} onProviders={onProviders} />)}
					</>
				)}
			</div>
		</Scroll>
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

/**
 * One agent's row. The left column holds its mark and nothing else; the
 * right holds one thing: the tick and chevron for the agent in use, a quiet
 * key where something is needed first, nothing where a press switches.
 */
function AgentRowView({
	row,
	plain = false,
	folded = false,
	switcher,
	onOpenAgent,
	onProviders,
}: {
	row: AgentRow;
	/** Behind the door: titles in the regular weight, a ready row one line. */
	plain?: boolean;
	/** Under the folded "Not installed": one line, its name and its key; why is its tooltip. */
	folded?: boolean;
	switcher: ReturnType<typeof useAgents>;
	onOpenAgent(): void;
	onProviders(): void;
}) {
	const { state } = row;
	const model = modelFor(row, switcher.hotlineModel);
	const press = (key: RowKey) => {
		if (key === "set-up") void openLink(SETUP_DOCS).catch(() => {});
		else if (key === "connect") onProviders();
		else switcher.switchTo(row.id, model?.id);
	};
	const key = (which: RowKey) => (
		<button type="button" className="set-key" onClick={() => press(which)}>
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
	const under = (text: string, tone?: "moving") => (
		<span className="menu-row-under" data-tone={tone}>
			{text}
		</span>
	);
	const still = (inner: ReactNode, inUse = false) => (
		<div className="menu-row agent-row" data-in-use={inUse || undefined} data-plain={plain || undefined}>
			{inner}
		</div>
	);
	switch (state.kind) {
		case "in-use":
			return (
				<button type="button" className="menu-row agent-row" data-in-use="" data-plain={plain || undefined} aria-current="true" aria-label={`${row.name}, in use`} onClick={onOpenAgent}>
					{mark}
					{words(<FitLine parts={switcher.parts} />)}
					<span className="agent-check">
						<CheckIcon />
					</span>
					<ChevronRightIcon className="model-page-chevron" />
				</button>
			);
		case "ready":
			return (
				<button type="button" className="menu-row agent-row" data-plain={plain || undefined} onClick={() => switcher.switchTo(row.id, model?.id)}>
					{mark}
					{state.withKey === true ? words(under("Signed in with API key")) : plain ? words(null) : words(under(model?.name ?? "Its own model"))}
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
				<div className="menu-row agent-row" data-checking="" data-plain={plain || undefined} aria-disabled="true">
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
			return <SignInRow backendId={row.id} name={row.name} plain={plain} mark={mark} title={title} idle={under("Signed out")} onLanded={(withKey) => switcher.signedIn(row.id, withKey)} />;
		case "missing":
			if (atDesk && !folded) return <SetUpRow backendId={row.id} plain={plain} mark={mark} title={title} idle={under(state.reason)} onDone={() => switcher.setUp(row.id)} />;
			return still(
				<>
					{mark}
					{folded ? <span className="menu-row-words" title={state.reason}>{title}</span> : words(under(state.reason))}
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
		case "failed":
			if (state.key === "sign-in") {
				const said = (
					<span className="menu-row-under" data-tone="danger" title={state.said}>
						<CloseIcon />
						<span>{state.words}</span>
					</span>
				);
				return <SignInRow backendId={row.id} name={row.name} plain={plain} mark={mark} title={title} idle={said} onLanded={(withKey) => switcher.signedIn(row.id, withKey)} />;
			}
			if (state.key === "set-up" && atDesk) {
				const said = (
					<span className="menu-row-under" data-tone="danger" title={state.said}>
						<CloseIcon />
						<span>{state.words}</span>
					</span>
				);
				return <SetUpRow backendId={row.id} plain={plain} mark={mark} title={title} idle={said} onDone={() => switcher.setUp(row.id)} />;
			}
			return still(
				<>
					{mark}
					{words(
						<span className="menu-row-under" data-tone="danger" title={state.said}>
							<CloseIcon />
							<span>{state.words}</span>
						</span>,
					)}
					{state.key !== null && key(state.key)}
				</>,
			);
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
 * An agent's row whose Set up the desk does itself: Set up installs
 * Hotline's own copy of its program, the line saying "Setting up" until it
 * settles; set up, the row says so where it stands (Ready once the page
 * opens again). A failure is said in the desk's few words, with Try again
 * where pressing again could help.
 */
function SetUpRow({ backendId, plain, mark, title, idle, onDone }: { backendId: string; plain: boolean; mark: ReactNode; title: ReactNode; idle: ReactNode; onDone(): void }) {
	const { flow, start } = useSetUp(backendId, onDone);
	const under =
		flow.k === "installing" ? (
			<span className="menu-row-under" data-tone="moving" role="status">
				Setting up
			</span>
		) : flow.k === "failed" && atTheDesk(flow.said) !== null ? (
			<span className="menu-row-under">{atTheDesk(flow.said)}</span>
		) : flow.k === "failed" ? (
			<span className="menu-row-under" data-tone="danger">
				<CloseIcon />
				<span>{flow.said}</span>
			</span>
		) : (
			idle
		);
	const key =
		flow.k === "installing" || (flow.k === "failed" && SETUP_FINAL.has(flow.said)) ? null : (
			<button type="button" className="set-key" onClick={start}>
				{flow.k === "failed" ? "Try again" : "Set up"}
			</button>
		);
	return (
		<div className="menu-row agent-row" data-plain={plain || undefined}>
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
 * An agent's row that wants a sign-in: Sign in runs the agent's own login
 * right here, the line saying where it has got, Cancel ending it. A terminal
 * login opens in a sheet over the window; the row stays as it is. Signed in,
 * the row says so where it stands (Ready once the page opens again); the
 * teammate stays on the agent it is on.
 */
function SignInRow({ backendId, name, plain, mark, title, idle, onLanded }: { backendId: string; name: string; plain: boolean; mark: ReactNode; title: ReactNode; idle: ReactNode; onLanded(withKey: boolean): void }) {
	const terminal = useRef<{ term: Terminal | null; held: string[] }>({ term: null, held: [] });
	const toTerminal = (output: string) => {
		const { term } = terminal.current;
		if (term === null) terminal.current.held.push(output);
		else term.write(output);
	};
	const signIn = useRowSignIn(backendId, onLanded, toTerminal);
	const { flow } = signIn;
	const line = (text: string, tone?: "moving" | "danger", said?: string) => (
		<span className="menu-row-under" data-tone={tone} title={said} role={tone === "danger" ? undefined : "status"}>
			{tone === "danger" && <CloseIcon />}
			{tone === "danger" ? <span>{text}</span> : text}
		</span>
	);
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
	const key = going ? (
		<button type="button" className="set-key" onClick={signIn.cancel} aria-label={`Cancel signing in to ${name}`}>
			Cancel
		</button>
	) : flow.k === "landed" || desk !== null ? null : (
		<button type="button" className="set-key" onClick={signIn.start}>
			{flow.k === "failed" ? "Try again" : "Sign in"}
		</button>
	);
	return (
		<>
			<div className="menu-row agent-row" data-plain={plain || undefined}>
				{mark}
				<span className="menu-row-words">
					{title}
					{under}
				</span>
				{key}
			</div>
			{flow.k === "running" && flow.method === "terminal" && <SignInSheet name={name} size={flow.size} terminal={terminal} onInput={signIn.input} onClose={signIn.cancel} />}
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

/**
 * A line that gives way whole parts at a time where it does not fit (agents.ts
 * `shedSteps`): Fast first, then the context size, and only then the model's
 * name is cut with an ellipsis. Measured again when its width changes.
 */
export function FitLine({ parts }: { parts: LinePart[] }) {
	const steps = shedSteps(parts);
	const key = steps.join("\n");
	const [fit, setFit] = useState({ key, step: 0 });
	const at = fit.key === key ? fit.step : 0;
	const line = useRef<HTMLSpanElement>(null);
	useLayoutEffect(() => {
		const span = line.current;
		if (span === null || at >= steps.length - 1) return;
		if (span.scrollWidth > span.clientWidth) setFit({ key, step: at + 1 });
	});
	useEffect(() => {
		const span = line.current;
		if (span === null || typeof ResizeObserver === "undefined") return;
		let width = span.clientWidth;
		const watch = new ResizeObserver(() => {
			if (span.clientWidth === width) return;
			width = span.clientWidth;
			setFit({ key, step: 0 });
		});
		watch.observe(span);
		return () => watch.disconnect();
	}, [key]);
	return (
		<span ref={line} className="menu-row-under" title={steps[0]}>
			{steps[at]}
		</span>
	);
}
