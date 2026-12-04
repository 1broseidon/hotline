import { type ReactNode, memo, useMemo, useEffect, useRef, useState } from "react";
import { processLabel } from "../activity";
import { PageBack, PaneClose } from "../ui/PaneClose";
import type { ProcessOutput, SessionProcess } from "../generated/contract";
import { ChevronLeftIcon, ChevronRightIcon } from "../icons";
import { FollowWindow } from "./FollowWindow";
import { dmOf, useThread } from "../tape";
import { Band } from "../ui/Band";
import { wire } from "../wire";
import { runEnding, stepRuns } from "./Transcript";
import { workLine } from "../turnFacts";
import { TrailHead, TrailSteps, useHot } from "./transcript/Trail";
import { SpineHead, StateLine, type Status, waitsOnPerson } from "./thread/Spine";
import type { ThreadRef } from "./Transcript";
import type { Person } from "../avatars";
import { turnInbox } from "../inbox";
import { TurnInbox } from "./InboxPane";

/**
 * What the card shows: a turn's work, by its caption's id, or the turn
 * running now; or, with `processId`, a command the teammate left running.
 */
export type OpenWork = { personaId: string; blockId: string | null; processId?: string };

/** The same work: pressing what opened a card, with it open, closes it. */
export function sameWork(a: OpenWork, b: OpenWork): boolean {
	return a.blockId === b.blockId && a.processId === b.processId;
}

/** How often an open process card reads its output again; the core only answers when asked. */
const OUTPUT_EVERY_MS = 1000;

/**
 * A command left running, read while it runs: its whole command and the
 * latest of what it has written, read again each second, and the last read
 * kept once it ends. `id` is a job Hotline Agent left running, or the run of
 * a command a harness sent to the background.
 */
export function useProcessOutput(personaId: string, id: string, running: boolean): ProcessOutput | null {
	const [read, setRead] = useState<ProcessOutput | null>(null);
	useEffect(() => {
		if (!running) return;
		let cancelled = false;
		const readOutput = () => {
			void wire
				.command("process.output", { personaId, id })
				.then((next) => !cancelled && setRead(next))
				.catch(() => {});
		};
		readOutput();
		const tick = window.setInterval(readOutput, OUTPUT_EVERY_MS);
		return () => {
			cancelled = true;
			window.clearInterval(tick);
		};
	}, [personaId, id, running]);
	return read;
}

/**
 * A command the teammate left running, in the work card's place: the whole
 * command, the latest of what it has written, and Stop. Stop is the person's,
 * so the teammate is not woken by the end; the card says it ended when the
 * session stops listing the process, and keeps the last output it read.
 */
export function ProcessWork({
	personaId,
	processId,
	process,
	docked = true,
	onClose,
}: {
	personaId: string;
	processId: string;
	/** The process as the session lists it; none once it has ended. */
	process: SessionProcess | undefined;
	docked?: boolean;
	onClose(): void;
}) {
	const [refused, setRefused] = useState<string | null>(null);
	const read = useProcessOutput(personaId, processId, process !== undefined);
	const stop = () => {
		setRefused(null);
		void wire.command("process.stop", { personaId, id: processId }).catch((error: unknown) => setRefused(error instanceof Error ? error.message : String(error)));
	};
	const heading = process === undefined ? "Ended" : process.state === "stopping" ? "Stopping" : "Running";
	const title = process?.title ?? read?.command;
	const tail = read?.tail ?? "";

	return (
		<WorkCard
			label="Running process"
			heading={heading}
			{...(title !== undefined ? { detail: processLabel(title) } : {})}
			docked={docked}
			following={processId}
			count={tail.length}
			content={tail}
			actions={
				process !== undefined && (
					<button type="button" className="control btn btn-sm" disabled={process.state !== "running"} onClick={stop}>
						Stop
					</button>
				)
			}
			onClose={onClose}
		>
			{read !== null && <p className="selectable mx-2 mb-2 break-words font-mono text-xs text-ink-2">{read.command}</p>}
			{refused !== null && <p className="mx-2 mb-2 text-sm text-danger">{refused}</p>}
			{tail === "" ? (
				<p className="work-empty">{read === null ? "Reading its output." : "Nothing written yet."}</p>
			) : (
				<pre className="selectable mx-2 whitespace-pre-wrap break-words font-mono text-xs">{tail}</pre>
			)}
		</WorkCard>
	);
}

/** A path longer than this many lines shows its latest and folds the rest into one row that opens in place. */
const FOLD_AFTER = 8;

/** The turn just begun, as a place to step to before it has a run of its own. */
const NOW = { id: "" };

/**
 * A turn's work: the run a caption names, or the latest, and how it stands.
 * `resting` is a turn open only for the helpers it started: its own work is
 * over and it waits on them, so its path says Waiting, not Working or Done.
 */
function useTurnWork(personaId: string, blockId: string | null, name: string, live: boolean, resting: boolean) {
	const { events, streaming } = useThread(dmOf(personaId));
	const runs = useMemo(() => stepRuns(events, streaming), [events, streaming]);
	const latest = runs[runs.length - 1];
	// A turn that has just begun has no steps yet: the latest run is the last
	// turn's, ended, and the new turn is shown as starting, never as more of it.
	const begun = live && latest !== undefined && latest.open !== true;
	const run = blockId === null ? (begun ? undefined : latest) : runs.find((one) => one.id === blockId);
	const running = live && run !== undefined && run.open === true;
	const waiting = blockId === null && live && run === undefined;
	const ending = run === undefined ? "done" : runEnding(events, run.items);
	// A turn the person was not part of worked quietly: never "Done" beside "Working now".
	const state = running || waiting ? "Working" : resting && run?.open === true ? "Waiting" : ending === "stopped" ? "Stopped" : ending === "quiet-written" ? "Wrote quietly" : ending === "quiet" ? "Worked quietly" : "Done";
	const items = run?.items;
	const content = useMemo(() => ({ items, running, waiting, name }), [items, running, waiting, name]);
	// What it sorted and sent: a quiet turn that posted has these here and no line in the chat.
	const inbox = useMemo(() => (items === undefined ? [] : turnInbox(events, items.map((item) => item.id))), [events, items]);
	const empty = <p className="work-empty">{waiting ? `${name} is getting started.` : "This turn's steps are no longer on the tape."}</p>;
	// What the person asked that started it: the last line they said before its first step.
	const first = run?.items[0]?.ts;
	// A turn nobody asked for (it worked quietly, from its inbox) has none: a turn's end comes first.
	const ask = first === undefined ? undefined : events.findLast((event) => (event.kind === "user" || event.kind === "turn") && event.ts <= first);
	const blocked = first !== undefined && waitsOnPerson(events, first);
	return { runs, run, latest, running, state, content, empty, blocked, inbox, ask: ask?.kind === "user" && ask.scheduled === undefined ? ask.text : undefined };
}

/**
 * A turn's work as a page of the right-hand pane, flush and full height like
 * a thread: the room to read it, every step opening to say what it did. A
 * line asked for arrives open and in view; otherwise the page follows the
 * newest step. A helper or a command the turn started opens from its line
 * here, in the pane's place, with Back to this turn (`onOpenThread`), and so
 * does an item it sorted or sent, from its row under Teammates (`onOpenItem`).
 */
export function WorkPage({
	personaId,
	blockId,
	stepId,
	name,
	live,
	resting,
	people,
	onOpenThread,
	onOpenItem,
	onBack,
}: {
	personaId: string;
	blockId: string | null;
	/** A line to open on arrival. */
	stepId?: string | undefined;
	name: string;
	live: boolean;
	/** The turn is open only for its helpers (`awaitingSubagents`). */
	resting: boolean;
	/** Every teammate by id, for the colleagues an inbox row names. */
	people: ReadonlyMap<string, Person> | undefined;
	/** Opens a helper or a command from its line, and the turn it was opened from, to come back to. */
	onOpenThread(thread: ThreadRef, blockId: string): void;
	/** Opens an item the turn sorted or sent, with Back to this path. */
	onOpenItem(itemId: string): void;
	/** Back to the menu the path is a page of. */
	onBack(): void;
}) {
	/* The turn shown: null follows the latest, rolling on to each new turn
	 * as it starts; an id holds that turn, and stepping back in time is what
	 * holds one. Opened on the latest turn's own caption, the pane follows. */
	const [held, setHeld] = useState<string | null>(blockId);
	const { runs, run, latest, running, state, content, empty, ask, blocked, inbox } = useTurnWork(personaId, held, name, live, resting);
	const settledOpen = useRef(false);
	useEffect(() => {
		if (settledOpen.current || latest === undefined) return;
		settledOpen.current = true;
		if (held !== null && held === latest.id) setHeld(null);
	}, [held, latest]);
	// The turn just begun, with no steps yet, is the newest of all and has no run.
	const fresh = held === null && run === undefined;
	const at = run === undefined ? (fresh ? runs.length : -1) : runs.indexOf(run);
	const earlier = at > 0 ? runs[at - 1] : undefined;
	const later = at >= 0 && at < runs.length - 1 ? runs[at + 1] : at === runs.length - 1 && live && run?.open !== true ? NOW : undefined;
	const step = (to: { id: string } | undefined) => {
		if (to !== undefined) setHeld(to === latest || to === NOW ? null : to.id);
	};
	// Only the turn it opened at opens a line on arrival.
	const openId = held === blockId ? stepId : undefined;
	const hot = useHot();
	const counts = run === undefined ? undefined : workLine(run.items, run.elapsed);
	// The page's one status mark, on Steps: blocked on the person before all else.
	const status: Status = blocked ? "blocked" : state === "Working" || state === "Waiting" ? "live" : counts !== undefined && counts.failed > 0 ? "failed" : "stopped";
	const actions = (runs.length > 1 || (fresh && runs.length > 0)) && (
		<>
			{held !== null && later !== undefined && (
				<button type="button" className="work-latest" onClick={() => setHeld(null)}>
					{live && <span aria-hidden="true" className="beat h-1.5 w-1.5 shrink-0 rounded-full bg-accent" />}
					{live ? "Working now" : "Latest"}
				</button>
			)}
			<button type="button" className="control btn-icon" title="Earlier turn" aria-label="Earlier turn" disabled={earlier === undefined} onClick={() => step(earlier)}>
				<ChevronLeftIcon />
			</button>
			<button type="button" className="control btn-icon" title="Later turn" aria-label="Later turn" disabled={later === undefined} onClick={() => step(later)}>
				<ChevronRightIcon />
			</button>
		</>
	);
	return (
		<section className="work-page" aria-label={`${name}'s work`}>
			<WorkBand heading={state} actions={actions} onBack={onBack} />
			{/* The turn's head: what was asked, how it stands, its shape and its sources stay put; the steps, which run long, scroll. */}
			{/* A run still going has no time of its own yet: the span of what has landed read "1ms" over a step four seconds in. */}
			<SpineHead className="work-spine-head" title={ask} state={counts !== undefined && <StateLine word={counts.steps} detail={counts.failed > 0 ? `${counts.failed} failed` : undefined} time={running ? undefined : counts.took} />}>
				{run !== undefined && <TrailHead key={run.id} items={run.items} settled={!running} hot={hot} />}
			</SpineHead>
			<FollowWindow following={run?.id} count={run?.items.length ?? 0} content={content} follow={openId === undefined}>
				{run === undefined ? (
					empty
				) : (
					<TrailSteps
						key={`${run.id}:${openId ?? ""}`}
						items={run.items}
						settled={!running}
						openId={openId}
						hot={hot}
						fold={FOLD_AFTER}
						status={status}
						onOpenThread={(thread) => onOpenThread(thread, run.id)}
						{...(inbox.length > 0 ? { inbox: <TurnInbox personaId={personaId} rows={inbox} people={people} onOpenItem={onOpenItem} /> } : {})}
					/>
				)}
			</FollowWindow>
		</section>
	);
}

/** The card itself: its band, and a window that follows the newest until you scroll back. */
function WorkCard({
	label,
	heading,
	detail,
	docked,
	following: followKey,
	count,
	content,
	actions,
	onClose,
	children,
}: {
	label: string;
	heading: string;
	detail?: string;
	docked: boolean;
	/** What the window is following: a new one starts at its newest. */
	following: string | undefined;
	count: number;
	/** Changes when the visible body changes, including a growing thought or tool output. */
	content: unknown;
	/** Keys in the band, before Close. */
	actions?: ReactNode;
	onClose(): void;
	children: ReactNode;
}) {
	return (
		<aside className={docked ? "work-float work-docked" : "work-float"} aria-label={label}>
			<WorkBand heading={heading} detail={detail} actions={actions} onClose={onClose} />
			<FollowWindow following={followKey} count={count} content={content}>
				{children}
			</FollowWindow>
		</aside>
	);
}

/** Body updates do not repaint the card's controls. */
const WorkBand = memo(function WorkBand({ heading, detail, actions, onClose, onBack }: {
	heading: string;
	detail?: string | undefined;
	actions: ReactNode;
	/** The card over the composer closes; the path, a page of the menu, goes back to it. */
	onClose?: (() => void) | undefined;
	onBack?: (() => void) | undefined;
}) {
	return (
		<Band>
			{onBack !== undefined && <PageBack onBack={onBack} />}
			{/* The heading is the run's state, so it reads in the instrument face, as states do.
			 * It is the band's own h2, so a press on it or the space after it drags the window.
			 * The label beside it gives way first; in a pane too narrow for both it and the
			 * turn keys the heading shortens, so the keys never run under the menu's key
			 * (owner, 2026-12-01). */}
			<h2 className="flex min-w-0 flex-1 items-center gap-2 pl-1 font-mono text-sm font-medium text-ink">
				<span className="truncate">{heading}</span>
			</h2>
			{detail !== undefined && <span className="instrument work-band-detail pr-1">{detail}</span>}
			{actions}
			{onClose !== undefined && <PaneClose onClose={onClose} />}
		</Band>
	);
});
