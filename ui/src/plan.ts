import type { PlanUsage, PlanWindow } from "./generated/contract";

/*
 * A login's plan limits as the desk last read them (out of band, or Claude
 * Code after a reply): a line per window, said the way the plan's own page
 * says it, how fast it is going, and whether any is near enough its limit
 * to turn the band's gauge amber.
 */

const NAMES: Record<string, string> = {
	five_hour: "5h",
	seven_day: "Weekly",
	monthly: "Monthly",
	seven_day_opus: "Opus",
	seven_day_sonnet: "Sonnet",
	// Claude Code's report of a model's own allowance, which the core files
	// under that model's window once the plan has one. Before then it is
	// named as Claude Code names it ("You've reached your Fable limit").
	seven_day_overage_included: "Fable",
	overage: "Extra",
	period: "Credits",
	// A limit a refusal said is reached with no word of which (Antigravity's "Usage Limit Reached").
	limit: "Limit",
};

/** A limit a harness said is reached without saying which of the plan's it is or how long it lasts (Antigravity's refusal). */
const REACHED = "limit";

/** Whether a window's reset has passed since it was read, so that what it says was used was the last period's. */
export function rolledOver(window: PlanWindow, now: number = Date.now()): boolean {
	return window.resetsAt !== undefined && window.resetsAt <= now;
}

/**
 * The reading as it stands now. A window whose reset has passed since it
 * was read keeps its line with no figure and no refusal until it is read
 * again: the account most likely still has it, and the use it was read at
 * was the last period's. The core keeps a reading the same way, but the
 * reset can pass between readings.
 */
export function planAsOf(plan: PlanUsage, now: number = Date.now()): PlanUsage {
	if (!plan.windows.some((window) => rolledOver(window, now))) return plan;
	return { ...plan, windows: plan.windows.map((window) => (rolledOver(window, now) ? unread(window) : window)) };
}

/** A window as it stands once it has reset and not been read since. */
function unread({ usedPercent: _, ...window }: PlanWindow): PlanWindow {
	return { ...window, status: "allowed" };
}

/** A login's main windows, a line each whenever read. */
const MAIN = new Set(["five_hour", "seven_day", "monthly"]);

/**
 * The windows worth a line: the 5-hour, the weekly and the monthly when
 * read, the weekly always when there is no monthly (a dash until it is first
 * read, as Claude Code reports one window at a time), a window the plan
 * names by its model (Fable's) whenever it is read, and any other only once
 * it nears its limit.
 */
export function shownWindows(plan: PlanUsage): PlanWindow[] {
	// A window the plan names by its model ("Weekly · Fable") has a line whenever it is read: how much of
	// that model is left is asked long before it is nearly gone (owner, 2026-12-01).
	const named = (window: PlanWindow) => window.label !== undefined && window.usedPercent !== undefined;
	const shown = plan.windows.filter((window) => MAIN.has(window.kind) || named(window) || window.status !== "allowed" || (window.usedPercent ?? 0) >= 80);
	// A plan read only through a refusal (Antigravity's) has no weekly window anyone will report, so no dash stands for one.
	const reachedOnly = plan.windows.length > 0 && plan.windows.every((window) => window.kind === REACHED);
	if (!reachedOnly && !shown.some((window) => window.kind === "seven_day" || window.kind === "monthly")) {
		const at = shown.findIndex((window) => window.kind !== "five_hour");
		shown.splice(at === -1 ? shown.length : at, 0, { kind: "seven_day", status: "allowed" });
	}
	return shown;
}

/** When it resets, as short as a line has room for: "9pm" today, "Fri" this week, "Nov 4" after. */
export function resetShort(resetsAt: number, now: number = Date.now()): string {
	const at = new Date(resetsAt);
	if (resetsAt <= now) return "now";
	if (new Date(now).toDateString() === at.toDateString()) {
		return at.toLocaleTimeString(undefined, { hour: "numeric", minute: at.getMinutes() === 0 ? undefined : "2-digit" }).replace(/\s/g, "").toLowerCase();
	}
	if (resetsAt - now < 6 * 86_400_000) return at.toLocaleDateString(undefined, { weekday: "short" });
	return at.toLocaleDateString(undefined, { month: "short", day: "numeric" });
}

/** A window as a line labels it: "5h", "Weekly", "Opus", a model's own by its name ("Fable"). */
export function windowName(window: PlanWindow): string {
	return NAMES[window.kind] ?? window.label?.split(" · ").pop() ?? unnamed(window.kind);
}

/**
 * A kind the desk has no name for, said from its key: the window's length
 * dropped, since the line's reset says it, and the rest as words, so
 * `seven_day_oauth_apps` is "Oauth apps".
 */
function unnamed(kind: string): string {
	const words = kind.replace(/^(five_hour|seven_day|monthly)_/, "").replace(/_/g, " ");
	return words.charAt(0).toUpperCase() + words.slice(1);
}

/** The most characters a line's name takes: every name the desk gives fits, "Monthly" and "Opus 5" among them. */
const NAME_MOST = 9;

/**
 * A name as a line has room for: whole when it fits, else cut after its
 * last whole word that does ("Overage…"), or mid-word when its first word
 * is longer than the room.
 */
export function shortName(name: string): string {
	if (name.length <= NAME_MOST) return name;
	const room = name.slice(0, NAME_MOST - 1);
	const space = room.lastIndexOf(" ");
	return `${space > 0 ? room.slice(0, space) : room}…`;
}

/** The name column's width in characters: the longest name on the card, as shortened, so every bar starts where the one above it does. */
export function nameColumn(names: string[]): number {
	return Math.max(2, ...names.map((name) => shortName(name).length));
}

/** How far into the window now is, 0 to 1, when the window says its length and reset. */
export function elapsedShare(window: PlanWindow, now: number = Date.now()): number | undefined {
	if (window.windowMinutes === undefined || window.resetsAt === undefined || window.windowMinutes <= 0) return undefined;
	const share = 1 - (window.resetsAt - now) / (window.windowMinutes * 60_000);
	return Math.min(1, Math.max(0, share));
}

/**
 * Where the bar's tick sits, as a percentage: how much would be used by now
 * if the window were spread evenly. Fill past it is going faster than the
 * window allows.
 */
export function paceTick(window: PlanWindow, now: number = Date.now()): number | undefined {
	const share = elapsedShare(window, now);
	return share === undefined ? undefined : share * 100;
}

/**
 * When the window runs out at the rate it has been used so far, or
 * undefined when that rate lasts past its reset. A window already used up
 * has run out now.
 */
export function runsOutAt(window: PlanWindow, now: number = Date.now()): number | undefined {
	const share = elapsedShare(window, now);
	const used = window.status === "limited" ? 100 : window.usedPercent;
	if (share === undefined || used === undefined || window.resetsAt === undefined || window.windowMinutes === undefined) return undefined;
	if (used >= 100) return now;
	if (used <= 0 || share <= 0) return undefined;
	const elapsed = share * window.windowMinutes * 60_000;
	const out = now + ((100 - used) / used) * elapsed;
	return out < window.resetsAt ? out : undefined;
}

/** "Runway: runs out ~Fri 3pm" or "Runway: lasts past the reset", when the window says enough to tell. */
export function runwayText(window: PlanWindow, now: number = Date.now()): string | undefined {
	if (elapsedShare(window, now) === undefined || (window.usedPercent === undefined && window.status !== "limited")) return undefined;
	const out = runsOutAt(window, now);
	if (out === undefined) return "Runway: lasts past the reset";
	if (out <= now) return "Runway: used up until the reset";
	return `Runway: runs out ~${aboutWhen(out, now)}`;
}

/** A time as near as a guess deserves: "3:15pm" today, "Fri 3pm" after. */
function aboutWhen(at: number, now: number): string {
	const sameDay = new Date(now).toDateString() === new Date(at).toDateString();
	const step = (sameDay ? 15 : 60) * 60_000;
	const rounded = new Date(Math.round(at / step) * step);
	const time = rounded.toLocaleTimeString(undefined, { hour: "numeric", minute: rounded.getMinutes() === 0 ? undefined : "2-digit" }).replace(/\s/g, "").toLowerCase();
	return sameDay ? time : `${rounded.toLocaleDateString(undefined, { weekday: "short" })} ${time}`;
}

/**
 * What the gauge's card says under a line, the line's name and use being on
 * it already: "Resets Mon 9am · Runway: lasts past the reset".
 */
export function windowNote(window: PlanWindow, now: number = Date.now()): string | undefined {
	if (window.resetsAt === undefined) return undefined;
	const reset = resetText(window.resetsAt, now);
	const runway = runwayText(window, now);
	return [`${reset[0]!.toUpperCase()}${reset.slice(1)}`, runway].filter((part) => part !== undefined).join(" · ");
}

/** The head's account line: "Max subscription", "subscription" when the plan did not say its name, or a plan only named, by its name. */
export function planAccount(plan: PlanUsage | undefined): string {
	if (plan === undefined) return "";
	// A plan the agent only names, with no windows read (Antigravity's "Google AI Pro"), by its name alone.
	if (plan.windows.length === 0) return plan.plan ?? "";
	return plan.plan === undefined ? "subscription" : `${plan.plan} subscription`;
}

/** How much of it is used, as a whole percentage, or how it stands when the agent gave no figure. */
export function windowUse(window: PlanWindow, now: number = Date.now()): string {
	if (window.status === "limited") return "limit reached";
	if (window.usedPercent === undefined && rolledOver(window, now)) return "reset";
	if (window.usedPercent !== undefined) return `${Math.round(window.usedPercent)}%`;
	return window.status === "warning" ? "near the limit" : "in use";
}

/** A time of day as the plan's lines say it: "9pm", "9:30am", the minutes only when there are some. */
export function shortClock(at: Date): string {
	return at.toLocaleTimeString(undefined, { hour: "numeric", minute: at.getMinutes() === 0 ? undefined : "2-digit" }).replace(/\s/g, "").toLowerCase();
}

/** "resets 9pm", "resets Fri 9pm", "resets Nov 4": as near as the reset is, the time as the line says it. */
export function resetText(resetsAt: number, now: number = Date.now()): string {
	const at = new Date(resetsAt);
	const time = shortClock(at);
	const days = (resetsAt - now) / 86_400_000;
	if (days < 0) return "reset";
	if (new Date(now).toDateString() === at.toDateString()) return `resets ${time}`;
	if (days < 6) return `resets ${at.toLocaleDateString(undefined, { weekday: "short" })} ${time}`;
	return `resets ${at.toLocaleDateString(undefined, { month: "short", day: "numeric" })}`;
}

/** Near the limit: one window warned, refused, or past 80% used. */
export function nearLimit(plan: PlanUsage | undefined): boolean {
	return plan?.windows.some((window) => window.status !== "allowed" || (window.usedPercent ?? 0) >= 80) ?? false;
}

/** How much of a window is used, 0 to 100, for a bar or a ring: a refused one is full. */
export function usedShare(window: PlanWindow): number {
	return Math.min(100, Math.max(0, window.status === "limited" ? 100 : (window.usedPercent ?? 0)));
}

/**
 * The band gauge's rings: the outer the weekly window (or, without one, the
 * longest the login has: monthly, else the longest by its length), the
 * inner the 5-hour. A login with one of them has one ring, the outer.
 */
export function gaugeWindows(plan: PlanUsage | undefined): PlanWindow[] {
	if (plan === undefined) return [];
	const five = plan.windows.find((window) => window.kind === "five_hour");
	const longer = plan.windows.filter((window) => window.kind !== "five_hour" && window.kind !== "overage" && window.kind !== "period");
	const longest = [...longer].filter((window) => window.windowMinutes !== undefined).sort((a, b) => (b.windowMinutes ?? 0) - (a.windowMinutes ?? 0))[0];
	const outer = longer.find((window) => window.kind === "seven_day") ?? longer.find((window) => window.kind === "monthly") ?? longest;
	// A limit a refusal said is reached, of no known length, is the one ring when there is nothing else.
	const reached = longer.find((window) => window.kind === REACHED);
	if (outer === undefined) return five !== undefined ? [five] : reached !== undefined ? [reached] : [];
	return five === undefined ? [outer] : [outer, five];
}

/** The gauge's name for a screen reader: "Plan usage: 5h 9%, weekly 39%", the inner ring first. */
export function gaugeLabel(rings: PlanWindow[], now: number = Date.now()): string {
	const said = [...rings].reverse().map((window) => {
		const name = windowName(window);
		return `${MAIN.has(window.kind) ? name.toLowerCase() : name} ${windowUse(window, now)}`;
	});
	return `Plan usage: ${said.join(", ")}`;
}

/** A window shorter than a day (a 5-hour one): a pool's inner ring. */
function shortWindow(window: PlanWindow): boolean {
	if (window.windowMinutes !== undefined) return window.windowMinutes < 24 * 60;
	return window.kind === "five_hour" || window.kind.startsWith("five_hour_");
}

/** A pool of the plan: the windows metered together, the 5-hour one (inner ring) and the week or month (outer). */
export type PlanPool = {
	key: string;
	/** Said above its numbers only when the plan has more than one pool: "Gemini", "Claude/GPT", "Fable". */
	name: string | undefined;
	short: PlanWindow | undefined;
	long: PlanWindow | undefined;
};

/** A window's pool, from its kind: `five_hour`, `seven_day` and `monthly` are the plan's own; `five_hour_x` and `seven_day_x` are pool x's. */
function poolKey(window: PlanWindow): string {
	return window.kind.replace(/^(five_hour|seven_day|monthly)(_|$)/, "") || "";
}

/** A pool's name as the reading gives it: "Gemini 5h" is Gemini's, "Weekly · Fable" Fable's; else the window's own name ("Opus"). */
function poolName(window: PlanWindow): string | undefined {
	const said = window.label?.replace(/^(Weekly|Monthly) · /, "").replace(/ (5h|week|month)$/i, "");
	if (said !== undefined && said !== "") return said;
	return poolKey(window) === "" ? undefined : windowName(window);
}

/**
 * The plan as the menu's dials show it (owner's pick, 2026-12-09): a dial
 * per pool, from the reading alone, never per agent. Every 5-hour window at
 * any share; the week (or the month, or the longest window the login has);
 * a window the plan names (Fable's, another pool's) whenever it is read;
 * any other once it nears its limit. Each pool's 5-hour window is its
 * inner ring and its week or month its outer; the plan's own pool first,
 * then the others in the reading's order, each named when there are several.
 */
export function planPools(plan: PlanUsage | undefined): PlanPool[] {
	if (plan === undefined) return [];
	const main = gaugeWindows(plan);
	const named = (window: PlanWindow) => window.label !== undefined && window.usedPercent !== undefined;
	const shown = plan.windows.filter((window) => shortWindow(window) || main.includes(window) || named(window) || windowState(window) !== undefined);
	const pools: PlanPool[] = [];
	for (const window of shown) {
		const key = poolKey(window);
		let pool = pools.find((one) => one.key === key);
		if (pool === undefined) {
			pool = { key, name: undefined, short: undefined, long: undefined };
			pools.push(pool);
		}
		pool.name ??= poolName(window);
		if (shortWindow(window)) pool.short ??= window;
		else pool.long ??= window;
	}
	const first = main[0] === undefined ? undefined : poolKey(main[0]);
	const ordered = [...pools.filter((pool) => pool.key === first), ...pools.filter((pool) => pool.key !== first)];
	return ordered.map((pool) => ({ ...pool, name: ordered.length > 1 ? pool.name : undefined }));
}

/** A window's own short name beside its share: "5h", "Week", "Month", else its name ("Extra"). */
export function periodName(window: PlanWindow): string {
	if (shortWindow(window)) return "5h";
	if (window.kind === "seven_day" || window.kind.startsWith("seven_day_")) return "Week";
	if (window.kind === "monthly" || window.kind.startsWith("monthly_")) return "Month";
	return windowName(window);
}

/** Reached (refused), near (warned or past 80% used), or neither. */
export function windowState(window: PlanWindow): "reached" | "near" | undefined {
	if (window.status === "limited") return "reached";
	return window.status === "warning" || (window.usedPercent ?? 0) >= 80 ? "near" : undefined;
}

