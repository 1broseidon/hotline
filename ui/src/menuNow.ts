import type { ScheduledJob, ScheduleEntry, TranscriptEvent } from "./generated/contract";
import { shortClock } from "./plan";
import type { SharedFile } from "./sharedFiles";
import { isReactionLine } from "./transcriptFolds";

/*
 * What the menu's live part says (layout D, owner's pick 2026-12-09): the
 * teammate's next run under NEXT and the last files it sent under RECENT,
 * each read from what the window already holds, and whether that part fits
 * over the pinned rows at the pane's foot.
 */

/** How many of the teammate's files RECENT lists. */
const MENU_RECENT = 3;

/**
 * The last files the teammate sent in the conversation, newest first, as
 * Files and links lists them (`sharedIn`), the person's own left out. It reads
 * back from the newest line and stops once it has enough, so a long
 * conversation costs no more than its last few files.
 */
export function recentFiles(events: readonly TranscriptEvent[], limit = MENU_RECENT): SharedFile[] {
	const found: SharedFile[] = [];
	for (let at = events.length - 1; at >= 0 && found.length < limit; at--) {
		const event = events[at]!;
		if (event.kind !== "agent" || event.id.startsWith("saying:") || isReactionLine(event)) continue;
		(event.attachments ?? []).forEach((file, index) => {
			if (found.length < limit) found.push({ eventId: event.id, index, ts: event.ts, from: "them", file });
		});
	}
	return found;
}

/**
 * The teammate's next run: its soonest job that will fire. One that ended,
 * fired its last, waits on a colleague's reply, or is paused (a job the
 * teammate made while its background work is off) is not next, as the
 * Schedules page and the conversation's key say them. The room's record says
 * who made a job; one the room does not hold runs only with background work.
 */
export function nextRun(entries: readonly ScheduleEntry[], jobs: readonly ScheduledJob[], backgroundWork: boolean): ScheduleEntry | null {
	let next: ScheduleEntry | null = null;
	for (const entry of entries) {
		const job = jobs.find((one) => one.id === entry.id);
		if (entry.endedAt !== undefined || job?.endedAt !== undefined || job?.finalFiring !== undefined) continue;
		if (entry.awaiting !== undefined || job?.awaiting !== undefined) continue;
		if (job?.operatorCreated !== true && !backgroundWork) continue;
		if (next === null || entry.nextAt < next.nextAt) next = entry;
	}
	return next;
}

/** When a run comes, in the plan's time words: "Today 3pm", "Tomorrow 9:30am", "Sat 9am", "Dec 14 9am"; "Now" once it is due. */
export function nextWhen(at: number, now: number = Date.now()): string {
	if (at <= now) return "Now";
	const when = new Date(at);
	const time = shortClock(when);
	const today = new Date(now);
	const days = Math.round((new Date(when.getFullYear(), when.getMonth(), when.getDate()).getTime() - new Date(today.getFullYear(), today.getMonth(), today.getDate()).getTime()) / 86_400_000);
	if (days === 0) return `Today ${time}`;
	if (days === 1) return `Tomorrow ${time}`;
	if (days < 7) return `${when.toLocaleDateString(undefined, { weekday: "short" })} ${time}`;
	return `${when.toLocaleDateString(undefined, { month: "short", day: "numeric" })} ${time}`;
}

/** The scroller's bottom fade over the live part, which no row can be read under (index.css, `.menu-scroll-over`). */
export const MENU_FADE = 18;
/** Under this much readable room for the live part, the rows pinned at the foot give up their pin. */
export const MENU_LEAST_ROOM = 180;

/**
 * How the menu sits in its pane: whether the live part overflows its
 * scrollport, and whether the pane scrolls whole, the rows pinned over Agent
 * (Search, Files and links, Settings) joining the column after RECENT
 * because pinning them would leave the live part under `MENU_LEAST_ROOM` of
 * readable room. `pinned` is what pinning them takes from the scrollport,
 * known from when they were pinned; `whole` is how it sits now, so the room
 * is the same sum either way and the pane never flips back and forth.
 */
export function paneFit({ scrollport, content, pinned, whole }: { scrollport: number; content: number; pinned: number; whole: boolean }): { overflow: boolean; whole: boolean } {
	const room = scrollport - MENU_FADE - (whole ? pinned : 0);
	return { overflow: content > scrollport + 1, whole: room < MENU_LEAST_ROOM };
}
