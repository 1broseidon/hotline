/**
 * What the call's strip shows at a width (Call.tsx CallBar, index.css
 * `.call-strip`). Its line holds, left to right: the state's words (a name
 * before them on a call to someone else), then Working and the clock, the
 * voice, and on the right whoever waits on the person, Cut in and the
 * call's keys. When the line is too narrow for all of it, it sheds in one
 * order: the voice, then Working, then the clock, then the gaps tighten,
 * and last a waiting name shortens ("needs you" stays whole). The state's
 * words, its mark, Cut in and the keys never go.
 *
 * Decided from the line's width and what it would show, never by measuring
 * what overflowed: the widths come from the words (`measure`) and the
 * strip's fixed sizes below, so a width gives one answer and nothing
 * flickers as the line is drawn.
 */

/** Room between the line's parts, and between them once tightened. */
export const STRIP_GAP = 10;
export const STRIP_GAP_TIGHT = 8;
/** A dot between two of the status's words, with its room each side. */
export const STRIP_PART = 7 + 3 + 7;
/** The voice's bars. */
export const STRIP_VOICE = 64;
/** A round key, and the room between two. */
const STRIP_KEY = 32;
const STRIP_KEY_GAP = 6;

export type StripParts = {
	/** The words that never go: a name and its dot, and the state's words (or the trouble's). */
	lead: number;
	/** Working's words, while the teammate works; null while it is not said. */
	working: number | null;
	/** The clock's widest, while it runs; null while there is none. */
	clock: number | null;
	/** Whether the voice's bars would show. */
	voice: boolean;
	/** Each waiting teammate's pill, at its whole width. */
	needs: number[];
	/** Cut in's pill, while cutting in is possible; null otherwise. */
	cut: number | null;
	/** The keys' group. */
	keys: number;
};

export type StripPlan = {
	voice: boolean;
	working: boolean;
	clock: boolean;
	/** The gaps tightened to STRIP_GAP_TIGHT. */
	tight: boolean;
	/** Still too narrow: a waiting name gives way. */
	squeeze: boolean;
};

/** How wide the line is with these parts shown, at this gap. */
export function stripWidth(parts: StripParts, shown: Pick<StripPlan, "voice" | "working" | "clock">, gap: number): number {
	const status = parts.lead + (shown.working && parts.working !== null ? STRIP_PART + parts.working : 0) + (shown.clock && parts.clock !== null ? STRIP_PART + parts.clock : 0);
	const items = [status, ...(shown.voice && parts.voice ? [STRIP_VOICE] : []), ...parts.needs, ...(parts.cut !== null ? [parts.cut] : []), parts.keys];
	return items.reduce((sum, item) => sum + item, 0) + gap * (items.length - 1);
}

/** What the line shows in `width` (its content box), shedding in the strip's one order. */
export function stripPlan(width: number, parts: StripParts): StripPlan {
	const steps: StripPlan[] = [
		{ voice: true, working: true, clock: true, tight: false, squeeze: false },
		{ voice: false, working: true, clock: true, tight: false, squeeze: false },
		{ voice: false, working: false, clock: true, tight: false, squeeze: false },
		{ voice: false, working: false, clock: false, tight: false, squeeze: false },
		{ voice: false, working: false, clock: false, tight: true, squeeze: false },
	];
	for (const step of steps) if (stripWidth(parts, step, step.tight ? STRIP_GAP_TIGHT : STRIP_GAP) <= width) return shown(step, parts);
	return shown({ voice: false, working: false, clock: false, tight: true, squeeze: true }, parts);
}

/** A plan says only what there is to show. */
function shown(plan: StripPlan, parts: StripParts): StripPlan {
	return { ...plan, voice: plan.voice && parts.voice, working: plan.working && parts.working !== null, clock: plan.clock && parts.clock !== null };
}

/** The keys' group: `count` round keys, and any wider keys beside them (Use desk model). */
export function keysWidth(count: number, extra: number[] = []): number {
	const all = [...Array.from({ length: count }, () => STRIP_KEY), ...extra];
	return all.reduce((sum, item) => sum + item, 0) + STRIP_KEY_GAP * Math.max(0, all.length - 1);
}
