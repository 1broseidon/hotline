import type { InboxItem, TranscriptEvent } from "./generated/contract";
import type { Block } from "./scheduledRuns";

/*
 * The last step from a tape's blocks to the conversation's rows: what a row
 * that draws nothing still decided (a time over it, a chapter around it), a
 * turn the agent refused said as one line, and what started a chapter or a
 * turn that the person did not.
 */

/** Long enough that a time over a row means "this was picked up later". */
const STAMP_AFTER = 20 * 60_000;

export type RefusalBlock = Extract<Block, { kind: "refusal" }>;

/** When a block happened, as the time over its row says it. */
export function tsOf(block: Block): number {
	return block.kind === "event" ? block.event.ts : block.ts;
}

export function isChapter(block: Block): boolean {
	return block.kind === "event" && block.event.kind === "chapter";
}

/**
 * Whether a block puts anything on screen: the cases the transcript's row
 * draws as nothing (a turn that ended on its own, what folds into the line
 * under a reply, the markers links replaced) do not, and a time or a chapter
 * is never drawn for them alone.
 */
function drawn(block: Block): boolean {
	if (block.kind === "steps") return block.items.length > 0;
	if (block.kind !== "event") return true;
	const event = block.event;
	switch (event.kind) {
		case "turn":
			return event.stopReason !== "end_turn";
		case "outcome":
		case "inbox_sent":
		case "inbox_sorted":
		case "cookie_offer":
		case "side":
		case "subagent":
		case "call":
		case "computer_pull":
			return false;
		case "delivery":
			return event.cause.kind !== "answer";
		case "plan":
			return event.entries.length > 0;
		default:
			return true;
	}
}

/** A message's first sentence: its first line up to the first stop, without the stop. */
function firstSentence(text: string): string {
	const line = text.split("\n").map((one) => one.trim()).find((one) => one !== "") ?? "";
	const stop = line.search(/[.!?](\s|$)/);
	return (stop === -1 ? line : line.slice(0, stop)).trim();
}

/** A short heading in Title Case ("Usage Limit Reached") reads as a sentence ("Usage limit reached"); anything else is left as written. */
function sentenceCase(words: string): string {
	const parts = words.split(/\s+/);
	if (parts.length < 2 || parts.length > 6 || !parts.every((part) => /^[A-Z][a-z'’]*$/.test(part))) return words;
	return [parts[0]!, ...parts.slice(1).map((part) => part.toLowerCase())].join(" ");
}

/**
 * Why a turn was refused, in the refusal's own words: its first sentence,
 * and the whole message only when it says more than that.
 */
export function refusalWords(text: string): { reason: string | undefined; detail: string | undefined } {
	const whole = text.trim();
	const first = firstSentence(whole);
	if (first === "") return { reason: undefined, detail: undefined };
	const more = whole.replace(/\s+/g, " ").replace(/[.!?]$/, "") !== first;
	return { reason: sentenceCase(first), detail: more ? whole : undefined };
}

/**
 * Each turn the agent refused (`stopReason: refusal`) as one line that says
 * why: the words it wrote as its message in that turn, which a quiet turn
 * keeps among its steps, are the reason, and those steps, when they hold
 * nothing but its words, are folded into the line rather than drawn as a
 * path of their own. Refusals one after another with the same reason, with
 * nothing drawn between them, are one line that counts them, at the first.
 */
export function foldRefusals(blocks: Block[]): Block[] {
	const out: Block[] = [];
	for (const block of blocks) {
		if (!(block.kind === "event" && block.event.kind === "turn" && block.event.stopReason === "refusal")) {
			out.push(block);
			continue;
		}
		const turn = block.event;
		let said: string | undefined;
		const before = out[out.length - 1];
		if (before?.kind === "steps" && before.open !== true) {
			const words = before.items.filter((item) => item.kind === "thought" && item.said === true && item.text.trim() !== "");
			const last = words[words.length - 1];
			said = last?.kind === "thought" ? last.text : undefined;
			// Only steps that hold nothing but the reply's own words fold into the line: a private thought, or an older tape's unflagged reply, stays.
			if (before.items.every((item) => item.kind === "thought" && item.said === true)) out.pop();
		}
		const { reason, detail } = said === undefined ? { reason: undefined, detail: undefined } : refusalWords(said);
		let at = out.length - 1;
		while (at >= 0 && !drawn(out[at]!)) at--;
		const prior = out[at];
		// The same first sentence can open different refusals: only the same words fold into one line,
		// numbers aside, so a limit's countdown ("resets in 1 hour") still folds.
		if (prior?.kind === "refusal" && prior.reason === reason && sameWords(prior.detail, detail)) {
			out[at] = { ...prior, last: turn.ts, count: prior.count + 1, ...(detail !== undefined ? { detail } : {}) };
			continue;
		}
		out.push({ kind: "refusal", id: turn.id, ts: turn.ts, last: turn.ts, count: 1, ...(reason !== undefined ? { reason } : {}), ...(detail !== undefined ? { detail } : {}) });
	}
	return out;
}

const sameWords = (a: string | undefined, b: string | undefined): boolean => (a ?? "").replace(/\d+/g, "#") === (b ?? "").replace(/\d+/g, "#");

/** The rows to draw, and which of them have a time over them, by block id. */
export type Laid = { blocks: Block[]; stamped: ReadonlySet<string> };

/**
 * The blocks that draw something, each with a time over it when it comes
 * long enough after the row before it, and never right under a chapter.
 * A block that draws nothing has no row, so it never holds a time over
 * nothing, and two times are never one over the other. A chapter with
 * nothing drawn in it, and nothing to say what started it (`origins`, by
 * the chapter's id), is not drawn, unless it is the latest: the chapter
 * the conversation is in now.
 */
export function layRows(blocks: Block[], origins: ReadonlyMap<string, unknown> = new Map()): Laid {
	const latest = blocks.findLastIndex(isChapter);
	const kept: Block[] = [];
	const stamped = new Set<string>();
	let previous: Block | undefined;
	for (let at = 0; at < blocks.length; at++) {
		const block = blocks[at]!;
		if (isChapter(block)) {
			const id = block.kind === "event" ? block.event.id : "";
			if (at !== latest && !origins.has(id) && !holdsAnything(blocks, at)) continue;
			kept.push(block);
			previous = block;
			continue;
		}
		if (!drawn(block)) continue;
		if (previous === undefined || (!isChapter(previous) && tsOf(block) - tsOf(previous) > STAMP_AFTER)) stamped.add(block.kind === "event" ? block.event.id : block.id);
		kept.push(block);
		previous = block;
	}
	return { blocks: kept, stamped };
}

/** Whether anything is drawn between a chapter and the next one, or the end. */
function holdsAnything(blocks: Block[], chapter: number): boolean {
	for (let at = chapter + 1; at < blocks.length; at++) {
		const block = blocks[at]!;
		if (isChapter(block)) return false;
		if (drawn(block)) return true;
	}
	return false;
}

/**
 * What started each chapter the person did not: the inbox items that woke
 * its first turn, by the chapter's id, from what the window already has.
 * The desk says so outright on what such a turn raised or posted
 * (`fromItem`); a turn that only read and answered says nothing, and then
 * the items are those its inbox offered after the line before the chapter
 * and by the turn's end (`offered`: when a turn first opened with an item's
 * title, at the turn's start). A chapter whose first turn the person, a
 * schedule or a colleague's delivery started has none: that line is drawn
 * under the chapter already. An item the inbox does not know is left out.
 */
export function chapterOrigins(events: readonly TranscriptEvent[], items: ReadonlyMap<string, InboxItem>, personaId: string): Map<string, string[]> {
	const origins = new Map<string, string[]>();
	if (items.size === 0) return origins;
	for (let at = 0; at < events.length; at++) {
		const chapter = events[at]!;
		if (chapter.kind !== "chapter") continue;
		const span: TranscriptEvent[] = [];
		let end: Extract<TranscriptEvent, { kind: "turn" }> | undefined;
		for (let next = at + 1; next < events.length; next++) {
			const event = events[next]!;
			if (event.kind === "chapter") break;
			span.push(event);
			if (event.kind === "turn") {
				end = event;
				break;
			}
		}
		if (span.some((event) => event.kind === "user" || event.kind === "delivery")) continue;
		if (end !== undefined && end.quiet !== true) continue;
		const woke = wokenBy(span, at > 0 ? events[at - 1]!.ts : chapter.ts - 60_000, end?.ts ?? Number.POSITIVE_INFINITY, items, personaId);
		if (woke.length > 0) origins.set(chapter.id, woke);
	}
	return origins;
}

/**
 * The items that woke a quiet turn, out of its lines (`span`): the one the
 * desk names on what the turn raised or posted, else those its inbox offered
 * after the line before it (`after`) and by its end (`by`). Only items the
 * inbox knows.
 */
function wokenBy(span: readonly TranscriptEvent[], after: number, by: number, items: ReadonlyMap<string, InboxItem>, personaId: string): string[] {
	const said = span.find((event) => "fromItem" in event && typeof event.fromItem === "string" && items.has(event.fromItem));
	if (said !== undefined && "fromItem" in said && said.fromItem !== undefined) return [said.fromItem];
	return [...items.values()]
		.filter((item) => item.to === personaId && item.offered !== undefined && item.offered > after && item.offered <= by)
		.sort((a, b) => a.offered! - b.offered!)
		.map((item) => item.id);
}

/** The inbox items that woke a quiet turn, and the chapter the turn opened when it opened one. */
export type TurnOrigin = { items: string[]; chapter?: string };

/**
 * What woke each quiet turn the inbox started, by the id of the line that
 * ends the turn: the same items whether or not a chapter began with it, so
 * the window says it one way. The tape marks the turn quiet (the person
 * never spoke into it) but not what woke it, so the items are read as
 * `chapterOrigins` reads them, between the end of the turn before and this
 * one's end; a turn that opened a chapter takes that chapter's own. A turn
 * the person, a schedule or a colleague's delivery started has none, nor
 * has one whose start is not loaded: a line before it, on the page above,
 * may be the person's.
 */
export function turnOrigins(
	events: readonly TranscriptEvent[],
	items: ReadonlyMap<string, InboxItem>,
	personaId: string,
	chapters: ReadonlyMap<string, string[]> = chapterOrigins(events, items, personaId),
): Map<string, TurnOrigin> {
	const origins = new Map<string, TurnOrigin>();
	if (items.size === 0) return origins;
	let from = 0;
	for (let at = 0; at < events.length; at++) {
		const end = events[at]!;
		if (end.kind !== "turn") continue;
		const start = from;
		from = at + 1;
		if (end.quiet !== true) continue;
		const span = events.slice(start, at);
		if (span.some((event) => event.kind === "user" || event.kind === "delivery")) continue;
		const chapter = span.findLast((event) => event.kind === "chapter");
		if (chapter !== undefined) {
			const opened = chapters.get(chapter.id);
			if (opened !== undefined) origins.set(end.id, { items: opened, chapter: chapter.id });
			continue;
		}
		if (start === 0) continue;
		const woke = wokenBy(span, events[start - 1]!.ts, end.ts, items, personaId);
		if (woke.length > 0) origins.set(end.id, { items: woke });
	}
	return origins;
}

/**
 * The same, by the run of steps each turn's line is drawn from: the run the
 * turn's end closes, which stands right before it in the blocks. A run still
 * open has none: a turn not over puts nothing in the chat.
 */
export function stepsOrigins(blocks: readonly Block[], byTurn: ReadonlyMap<string, TurnOrigin>): Map<string, TurnOrigin> {
	const origins = new Map<string, TurnOrigin>();
	if (byTurn.size === 0) return origins;
	for (let at = 0; at + 1 < blocks.length; at++) {
		const steps = blocks[at]!;
		const next = blocks[at + 1]!;
		if (steps.kind !== "steps" || steps.open === true || next.kind !== "event" || next.event.kind !== "turn") continue;
		const origin = byTurn.get(next.event.id);
		if (origin !== undefined) origins.set(steps.id, origin);
	}
	return origins;
}
