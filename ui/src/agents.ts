import type { ConfigChoice } from "./generated/contract";

/*
 * The agent switcher's rules (the menu's one Agent page, owner's pick,
 * 2026-12-09): which agents have a mark in the page's strip and in what
 * order, and how each stands. Words and order only; AgentSwitcher.tsx
 * draws them.
 */

/** Hotline Agent's backend id. Any other id is an ACP harness. */
export const HOTLINE = "hotline";

/**
 * The agents with a mark of their own in the Agent page's strip, in this
 * order; every other agent the desk knows is under its last mark, Other
 * agents. Change this list to change them.
 */
export const FIRST_CLASS: readonly string[] = [HOTLINE, "claude-acp", "codex-acp", "antigravity-acp", "grok-build"];

/** Where Set up sends the person: the docs page that says what each agent needs installed. */
export const SETUP_DOCS = "https://hotline.dev/docs/setup/teammates/";

/**
 * Ids that name another agent without being one of their own: `cursor` was
 * the Cursor CLI's id through 0.51 and is Grok Build's now (the desk's
 * `grok_build::ALIASES`). Read as that agent, never a row of their own.
 */
const ALIASES: Readonly<Record<string, string>> = { cursor: "grok-build" };

/** The agent an id stands for: an alias is the agent it names. */
export function canonicalAgent(id: string): string {
	return ALIASES[id] ?? id;
}

/**
 * The agents whose Set up the desk does itself (`harness.setup`, the desk's
 * own seat): Hotline installs its own copy of the agent's program. Set up
 * on any other opens the docs.
 */
export const SETS_UP_AT_DESK: ReadonlySet<string> = new Set(["antigravity-acp"]);

/** An agent the desk can run a teammate on, as `backends.list` says it. */
export type Agent = {
	id: string;
	name: string;
	/** Why it cannot start here: not installed, or out of the desk's sight. */
	unavailable?: string | undefined;
	/** It last asked to be signed in before it would open a session. */
	signIn?: boolean | undefined;
	/** Never looked at on this desk, and being looked at now: signed in or not is not known yet. */
	checking?: boolean | undefined;
	/** The models it last offered here; Hotline Agent's are the room's. */
	models: ConfigChoice[];
};

/**
 * Why a switch did not land, as the switcher says it under the agent's row:
 * a refusal before anything changed, or a start that failed. `kind` is the
 * core's failure kind (driver/failure.rs) or one of the refusals.
 */
export type SwitchFailure = {
	kind: string;
	/** The desk's own words, for the row's tooltip. */
	said?: string | undefined;
};

/**
 * A switch of agent the teammate is part-way through, or the last one that
 * did not land. `waiting`: it waits for the turn in progress to end.
 */
export type Switching = { backendId: string; waiting: boolean; failed?: SwitchFailure | undefined };

/** The key at the right of a row that needs something first. */
export type RowKey = "sign-in" | "set-up" | "connect" | "try-again";

/** How one agent stands. */
type RowState =
	/** The teammate runs on it: its effort and models, the one in use ticked. */
	| { kind: "in-use" }
	/** A model picked switches to it; signed in just now with an API key, it says so (`withKey`), since the key is billed. */
	| { kind: "ready"; withKey?: boolean }
	/** The teammate is moving to it: the model picked beats. */
	| { kind: "starting"; waiting: boolean }
	/** It wants its own sign-in first. */
	| { kind: "sign-in" }
	/** Its first look is under way: nothing to press until it says. */
	| { kind: "checking" }
	/** Signed in here just now, until the desk's list says what it offers: its models are picked once the list lands. `withKey`: by an API key, which bills the key. */
	| { kind: "signed-in"; withKey: boolean }
	/** Set up here while the page is open ("Installed", never the key's own words): so it says until the page opens again. */
	| { kind: "installed" }
	/** It is not installed, or the desk cannot see it. */
	| { kind: "missing"; reason: string }
	/** Hotline Agent with no account connected. */
	| { kind: "no-account" }
	/** A switch to it did not land: why, and what the key does. */
	| { kind: "failed"; words: string; key: RowKey | null; said?: string | undefined };

export type AgentRow = Agent & { state: RowState };

/** The words for a reason an agent cannot start here: the plain fact, or where to look. */
function missingWords(unavailable: string): string {
	return /^not installed\.?$/i.test(unavailable.trim()) ? "Not installed" : "Desk can't see it";
}

/**
 * Why a switch did not land, in the row's few words, and the one key that
 * helps: the failure titles of driver/failure.rs said short, and the
 * refusals of `session.set_backend`.
 */
export function failureWords(failure: SwitchFailure): { words: string; key: RowKey | null } {
	switch (failure.kind) {
		case "not_ready":
			return { words: "No longer installed", key: "set-up" };
		case "no_agent":
			return { words: "Not on this desk", key: null };
		case "startup":
			return { words: "Didn't start", key: "try-again" };
		case "agent_auth":
			// True of a first sign-in and of an expired one alike.
			return { words: "Needs sign-in", key: "sign-in" };
		case "no_provider":
			return { words: "No account connected", key: "connect" };
		case "account_gone":
			return { words: "Account no longer connected", key: "connect" };
		case "harness_outdated":
			return { words: "Needs a newer version", key: "set-up" };
		// It did not start and the record could not be put back: the teammate
		// is still on it, so the row says so and offers nothing to press.
		case "not_back":
			return { words: "Didn't start, still on it", key: null };
		default:
			return { words: "Couldn't switch", key: "try-again" };
	}
}

/**
 * Each agent's row: the one in use, one being moved to, one whose switch
 * did not land, one that needs setting up first, or one a press switches to.
 */
function rowState(agent: Agent, inUse: string, switching: Switching | null, signedHere: ReadonlyMap<string, boolean>, setUpHere: ReadonlySet<string>): RowState {
	if (switching !== null && switching.backendId === agent.id) {
		if (switching.failed !== undefined) {
			const { words, key } = failureWords(switching.failed);
			return { kind: "failed", words, key, said: switching.failed.said };
		}
		return { kind: "starting", waiting: switching.waiting };
	}
	// One agent is in use: the one being moved to, while a switch is on its way.
	if (agent.id === inUse && (switching === null || switching.failed !== undefined)) return { kind: "in-use" };
	if (agent.id === inUse) return { kind: "ready" };
	const withKey = signedHere.get(agent.id);
	// Signed in here: ready at once, its models picked as soon as the
	// desk's list says so too (owner, 2026-12-09).
	if (withKey !== undefined && agent.unavailable === undefined) return agent.signIn === true || agent.checking === true ? { kind: "signed-in", withKey } : { kind: "ready", withKey };
	if (setUpHere.has(agent.id)) return { kind: "installed" };
	if (agent.unavailable !== undefined) return { kind: "missing", reason: missingWords(agent.unavailable) };
	if (agent.id === HOTLINE && agent.models.length === 0) return { kind: "no-account" };
	// Not called ready before a look has said so: a signed-out agent would
	// otherwise offer models it cannot run until then.
	if (agent.checking === true) return { kind: "checking" };
	if (agent.signIn === true) return { kind: "sign-in" };
	return { kind: "ready" };
}

/**
 * A row that stands under Ready among the other agents: the one in use, one
 * a press moves to, one a switch just went to, or one still being checked,
 * which says so.
 */
function isReady(state: RowState): boolean {
	return state.kind === "in-use" || state.kind === "ready" || state.kind === "starting" || state.kind === "failed" || state.kind === "checking" || state.kind === "signed-in" || state.kind === "installed";
}

/**
 * The other agents' groups as the page first laid them out, kept while it stays open: a
 * row whose check or set-up lands changes in place and never jumps under
 * the pointer; the page regroups only when it opens again. A row in `moved`
 * (signed in on its row, which the person asked for and then left the page
 * to finish) goes where it now belongs. `placed` is the
 * open page's memory (filled here as rows first appear); `rank` keeps each
 * group in the page's own order.
 */
export function keepPlaces<G extends string, R extends { id: string }>(groups: Record<G, R[]>, placed: Map<string, G>, rank: (id: string) => number, moved: Iterable<string> = []): Record<G, R[]> {
	for (const id of moved) placed.delete(id);
	const names = Object.keys(groups) as G[];
	const kept = Object.fromEntries(names.map((name) => [name, [] as R[]])) as Record<G, R[]>;
	for (const name of names) {
		for (const row of groups[name]) {
			const at = placed.get(row.id) ?? name;
			placed.set(row.id, at);
			kept[at].push(row);
		}
	}
	for (const name of names) kept[name].sort((a, b) => rank(a.id) - rank(b.id));
	return kept;
}

/** Whether any agent's first look is still under way, so the list is read again until it lands. */
export function anyChecking(agents: Agent[]): boolean {
	return agents.some((agent) => agent.checking === true);
}

/**
 * The Agent page: the first-class agents in their fixed order, each a mark
 * in the strip, and the rest of the desk's agents under the last mark. One
 * the desk does not list (never read yet) still stands, as not ready to say
 * more.
 */
export function agentPage(
	agents: Agent[],
	inUse: string,
	switching: Switching | null,
	signedHere: ReadonlyMap<string, boolean> = new Map(),
	setUpHere: ReadonlySet<string> = new Set(),
): { first: AgentRow[]; others: AgentRow[] } {
	// An alias is the agent it names: one mark, the one in use when either is.
	const own = agents.filter((agent) => canonicalAgent(agent.id) === agent.id);
	const using = canonicalAgent(inUse);
	const moving = switching === null ? null : { ...switching, backendId: canonicalAgent(switching.backendId) };
	const at = new Map(own.map((agent) => [agent.id, agent]));
	const rows = (list: Agent[]) => list.map((agent) => ({ ...agent, state: rowState(agent, using, moving, signedHere, setUpHere) }));
	return {
		first: rows(FIRST_CLASS.flatMap((id) => at.get(id) ?? [])),
		others: rows(own.filter((agent) => !FIRST_CLASS.includes(agent.id))),
	};
}

/**
 * The other agents: the ones ready, the ones that want a sign-in, and,
 * folded, the ones not installed here.
 */
export function otherGroups(others: AgentRow[]): { ready: AgentRow[]; setup: AgentRow[]; missing: AgentRow[] } {
	return {
		ready: others.filter((row) => isReady(row.state)),
		setup: others.filter((row) => row.state.kind === "sign-in" || row.state.kind === "no-account"),
		missing: others.filter((row) => row.state.kind === "missing"),
	};
}

/**
 * The sign-in address to offer as "Open link" in the terminal sheet, read
 * from the terminal's rows (`text` trimmed at the right, `wrapped` when the
 * terminal itself carried the row on from the one before): the last https
 * address that is known whole. Rows the terminal wrapped are joined, so a
 * long address the agent printed on one line is found whole. One that runs
 * to the right edge of a row the agent ended itself, or is followed by a
 * row that carries on with no space, may have been broken by the agent's
 * own wrapping and is not offered: a cut address must never be opened.
 */
export function wholeLink(rows: { text: string; wrapped: boolean }[], cols: number): string | null {
	const lines: { text: string; lastWidth: number; next: string }[] = [];
	for (const row of rows) {
		const last = lines.at(-1);
		if (row.wrapped && last !== undefined) {
			last.text += row.text;
			last.lastWidth = row.text.length;
		} else {
			if (last !== undefined) last.next = row.text;
			lines.push({ text: row.text, lastWidth: row.text.length, next: "" });
		}
	}
	let found: string | null = null;
	for (const line of lines) {
		for (const match of line.text.matchAll(/https:\/\/[^\s"'<>`]+/g)) {
			const url = match[0].replace(/[.,;:!?)\]]+$/, "");
			const end = (match.index ?? 0) + url.length;
			const endsLine = end >= line.text.length;
			// The next row one unbroken run of address characters: perhaps the rest of it.
			const runsOn = /^\s*[\w\-.~:/?#[\]@!$&'()*+,;=%]+$/.test(line.next);
			if (endsLine && (line.lastWidth >= cols || runsOn)) continue;
			found = url;
		}
	}
	return found;
}

/**
 * What a seat other than the desk's own is told of a set-up or a sign-in
 * from a row (wire/seat.rs): where it is done, not something that went
 * wrong. Said calmly, as "Not installed" is, with no key.
 */
export function atTheDesk(said: string): string | null {
	const words = said.trim().replace(/\.$/, "");
	return words === "Set up at the desk" || words === "Sign in at the desk" ? words : null;
}

/**
 * The host the sheet's key names ("Open auth.openai.com"), so the person
 * sees where it goes: an OSC 8 link's address can differ from the text the
 * terminal shows. "link" when the address has no host to name.
 */
export function linkHost(link: string): string {
	try {
		return new URL(link).hostname || "link";
	} catch {
		return "link";
	}
}

/** The address an OSC 8 hyperlink names (`params;uri`), when it is https. */
export function osc8Link(data: string): string | null {
	const uri = data.slice(data.indexOf(";") + 1);
	return data.includes(";") && /^https:\/\/[^\s]+$/.test(uri) ? uri : null;
}

/** The model a press on a ready row runs: Hotline Agent's the room's default, a harness's the first it offers. */
export function modelFor(agent: Agent, hotlineModel: string | null): ConfigChoice | null {
	if (agent.id === HOTLINE) return agent.models.find((choice) => choice.id === hotlineModel) ?? agent.models[0] ?? null;
	return agent.models[0] ?? null;
}

/**
 * The terminal of the sheet a terminal sign-in opens in, for a window
 * `windowWidth` wide and a mono cell `cell` wide: the sheet is at most 640
 * and keeps 16 from each window edge; inside it, 20 a side of sheet and 10 a
 * side of the terminal's well. As many columns as fit, one spare, from 40 up
 * to 80, so a prompt, a code or an address is whole with no sideways scroll.
 * The desk gives the login's PTY the same size.
 */
export function signInTerminal(windowWidth: number, cell: number): { cols: number; rows: number } {
	const sheet = Math.min(640, windowWidth - 2 * 16);
	const inner = sheet - 2 * 20 - 2 * 10;
	return { cols: Math.max(40, Math.min(80, Math.floor(inner / cell) - 1)), rows: 24 };
}
