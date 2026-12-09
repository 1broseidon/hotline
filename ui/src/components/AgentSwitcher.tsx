import type { Terminal } from "@xterm/xterm";
import { type ReactNode, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { ConfigChoice } from "../generated/contract";
import { type Agent, type AgentRow, agentPage, doorWords, HOTLINE, type LinePart, modelFor, otherGroups, type RowKey, SETUP_DOCS, shedSteps, type Switching } from "../agents";
import { CheckIcon, ChevronDownIcon, ChevronRightIcon, CloseIcon } from "../icons";
import { openLink } from "../native";
import { refreshRoomRead, useRoomRead } from "../roomReads";
import { useRoomSettings } from "../room";
import { HotlineMark } from "../ui/HotlineMark";
import { harnessMark, Mark } from "../ui/Mark";
import { Scroll } from "../ui/Scroll";
import { wire, type RosterEntry } from "../wire";
import { openPrivateTerminal } from "./AgentSignIn";
import { modelWords } from "./ModelPicker";
import { hotlineModel, useModelChoices } from "./Pickers";

/**
 * The agents a teammate could run on, as the switcher shows them, and the
 * one switch it is part-way through or that last did not land.
 */
function useAgents({ entry, models, onSaid }: { entry: RosterEntry; models: ConfigChoice[]; onSaid(said: string | null): void }) {
	const { persona, session } = entry;
	const backends = useRoomRead("backends.list", "", true);
	const { defaultModelId, lastModelId } = useRoomSettings();
	const { choices } = useModelChoices({ entry, models, onSaid });
	const agents: Agent[] = (backends ?? []).map((backend) => ({
		id: backend.id,
		name: backend.name,
		unavailable: backend.unavailable ?? undefined,
		signIn: backend.signIn ?? undefined,
		// Hotline Agent runs the room's models; a harness, what it last offered here.
		models: backend.id === HOTLINE ? models : backend.id === persona.backendId && session.models.length > 0 ? session.models : (backend.models ?? []),
	}));
	// Before the agents are read, Hotline Agent and the teammate's own still stand.
	if (!agents.some((agent) => agent.id === HOTLINE)) agents.unshift({ id: HOTLINE, name: "Hotline Agent", models });
	if (!agents.some((agent) => agent.id === persona.backendId)) agents.push({ id: persona.backendId, name: persona.backendId, models: session.models });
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
	const words = modelWords(choices);
	return {
		agents,
		inUse: persona.backendId,
		switching: pressed ?? deskSays,
		switchTo,
		/** An agent signed in on its row: its row moves to Ready, the teammate stays. */
		signedIn: (backendId: string) => {
			setPressed((was) => (was?.backendId === backendId && was.failed !== undefined ? null : was));
			if (told?.backendId === backendId) setSignedPast(toldKey);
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
	const switcher = useAgents({ entry, models, onSaid });
	// The agents' lists and sign-ins fill in later: read again as the page opens.
	useEffect(() => refreshRoomRead("backends.list"), []);
	const { ready, setup, others } = agentPage(switcher.agents, switcher.inUse, switcher.switching);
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
	const switcher = useAgents({ entry, models, onSaid });
	const [unfolded, setUnfolded] = useState(false);
	const { ready, setup, missing } = otherGroups(agentPage(switcher.agents, switcher.inUse, switcher.switching).others);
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
						{unfolded && missing.map(row)}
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

/** The quiet key's words. Set up opens the docs, outside the window. */
const KEY_WORDS: Record<RowKey, string> = { "sign-in": "Sign in", "set-up": "Set up", connect: "Connect", "try-again": "Try again" };

/**
 * One agent's row. The left column holds its mark and nothing else; the
 * right holds one thing: the tick and chevron for the agent in use, a quiet
 * key where something is needed first, nothing where a press switches.
 */
function AgentRowView({
	row,
	plain = false,
	switcher,
	onOpenAgent,
	onProviders,
}: {
	row: AgentRow;
	/** Behind the door: titles in the regular weight, a ready row one line. */
	plain?: boolean;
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
					{plain ? words(null) : words(under(model?.name ?? "Its own model"))}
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
		case "sign-in":
			return <SignInRow backendId={row.id} name={row.name} plain={plain} mark={mark} title={title} idle={under("Signed out")} onLanded={() => switcher.signedIn(row.id)} />;
		case "missing":
			return still(
				<>
					{mark}
					{words(under(state.reason))}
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
				return <SignInRow backendId={row.id} name={row.name} plain={plain} mark={mark} title={title} idle={said} onLanded={() => switcher.signedIn(row.id)} />;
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

/** Where a sign-in on an agent's row has got. */
type SignInFlow =
	| { k: "idle" }
	| { k: "starting" }
	| { k: "running"; id: string; method?: "agent" | "terminal" | undefined }
	| { k: "landed" }
	| { k: "failed"; said: string };

/**
 * Signs an agent in from its row (`backend.auth.*`, the desk's own seat),
 * with no teammate moved onto it. Its terminal output, when its login is a
 * terminal one, goes to `toTerminal` and nowhere else. Leaving the row (the
 * page or the pane closing) cancels a sign-in still under way.
 */
function useRowSignIn(backendId: string, onLanded: () => void, toTerminal: (output: string) => void) {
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
	const poll = (id: string) => {
		if (live.current.gone || live.current.id !== id) return;
		wire.command("backend.auth.poll", { backendId, id }).then(
			(status) => {
				if (live.current.gone || live.current.id !== id) return;
				if (status.output) told.current.toTerminal(status.output);
				if (status.state === "succeeded") {
					live.current.id = null;
					setFlow({ k: "landed" });
					told.current.onLanded();
				} else if (status.state === "failed") {
					failed(status.error ?? "Sign-in did not finish.");
				} else {
					setFlow({ k: "running", id, method: status.method });
					live.current.timer = setTimeout(() => poll(id), 200);
				}
			},
			(error: Error) => failed(error.message),
		);
	};
	const start = () => {
		end();
		setFlow({ k: "starting" });
		wire.command("backend.auth.start", { backendId }).then(
			({ id }) => {
				if (live.current.gone) {
					void wire.command("backend.auth.cancel", { backendId, id }).catch(() => {});
					return;
				}
				live.current.id = id;
				setFlow({ k: "running", id });
				poll(id);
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
 * login opens a private terminal under the row. Signed in, the row moves to
 * Ready; the teammate stays on the agent it is on.
 */
function SignInRow({ backendId, name, plain, mark, title, idle, onLanded }: { backendId: string; name: string; plain: boolean; mark: ReactNode; title: ReactNode; idle: ReactNode; onLanded(): void }) {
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
	const under =
		flow.k === "idle"
			? idle
			: flow.k === "failed"
				? line("Sign-in didn't finish", "danger", flow.said)
				: flow.k === "landed"
					? line("Signed in", "moving")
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
	) : flow.k === "landed" ? null : (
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
			{flow.k === "running" && flow.method === "terminal" && <RowTerminal name={name} terminal={terminal} onInput={signIn.input} />}
		</>
	);
}

/** The private terminal under a row, for a login that runs in one. Output held before it opened is written first. */
function RowTerminal({ name, terminal, onInput }: { name: string; terminal: { current: { term: Terminal | null; held: string[] } }; onInput(input: string): void }) {
	const host = useRef<HTMLDivElement>(null);
	const typed = useRef(onInput);
	typed.current = onInput;
	useEffect(() => {
		let gone = false;
		let opened: Terminal | null = null;
		if (host.current !== null)
			// Short enough to leave the list in view; it scrolls back 100 lines.
			void openPrivateTerminal(host.current, (input) => typed.current(input), 12).then(
				(term) => {
					if (gone) {
						term.dispose();
						return;
					}
					opened = term;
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
	}, [terminal]);
	return (
		<section className="agent-signin-terminal" aria-label={`${name} sign-in`}>
			{/* biome-ignore lint/a11y/noStaticElementInteractions: the terminal inside takes the keys; this only keeps the window's shortcuts from firing as they pass. */}
			<div ref={host} data-private-terminal onKeyDown={(event) => event.stopPropagation()} />
		</section>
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
