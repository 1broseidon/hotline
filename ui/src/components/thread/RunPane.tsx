import { useEffect, useMemo, useState } from "react";
import type { RunningSubagent, ThreadEnd, ThreadSummary, TranscriptEvent } from "../../generated/contract";
import { stopwatch } from "../../dock";
import { ArrowLeftIcon } from "../../icons";
import type { Block } from "../../scheduledRuns";
import type { Streaming } from "../../tape";
import { clockWords, threadFamily } from "../../threadKinds";
import { toBlocks, withStreaming } from "../../transcriptFolds";
import { Band } from "../../ui/Band";
import { PaneClose } from "../../ui/PaneClose";
import type { ThreadRef } from "../Transcript";
import { BandKind, PaneHead, ResultCard, TaskCard } from "./Pane";
import { WorkStream } from "./WorkStream";
import { SectionRule, SpineFoot, StateLine, type Status, waitsOnPerson } from "./Spine";

/** A run's state as the status mark on its Activity says it. */
const STATUS: Record<RunState, Status> = { Working: "live", Done: "stopped", Stopped: "stopped", Failed: "failed", Ended: "stopped" };

/*
 * A subagent's run, open in the right-hand pane (docs/design/thread-panes.html,
 * Subagent; desk-threads, George 2026-11-12: a run is activity, not a chat):
 * read, never spoken in, with no bubbles and no field. Its head says how it
 * stands, how many steps it has taken and for how long, then who sent it,
 * its model and when it started. Under the head, what its teammate asked of
 * it; then its Activity, its steps and words in the order they came,
 * following the newest; and, once it has reported, its last words as its
 * Result. The foot says whom it reports to, with Stop while it works when
 * the desk can stop it.
 */

/** How a run stands, as the band says it. */
export type RunState = "Working" | "Done" | "Stopped" | "Failed" | "Ended";

export function runStateOf(live: boolean, end: ThreadEnd | undefined): RunState {
	if (live) return "Working";
	if (end === "failed") return "Failed";
	if (end === "cancelled" || end === "stopped") return "Stopped";
	// Its harness never said how it ended (Antigravity's helpers): it ended, and that is all the band says.
	if (end === "idle") return "Ended";
	return "Done";
}

/** How many steps (tool calls) a run has taken: a step is written again as it ends, and counted once. */
export function stepCount(events: readonly TranscriptEvent[]): number {
	return new Set(events.flatMap((event) => (event.kind === "tool" ? [event.toolCallId] : []))).size;
}

type Link = Extract<TranscriptEvent, { kind: "link" }>;

/**
 * A run's stream as the pane reads it: the task it was handed (its first
 * line from the person's side), its steps and words in the order they came,
 * and, once it has reported, its last message, which is what it reported: the
 * last words it wrote, with the bubbles that message was laid out in.
 */
export function runStream(blocks: Block[], reported: boolean): { task: string | undefined; blocks: Block[]; result: string | undefined } {
	const at = blocks.findIndex((block) => block.kind === "event" && block.event.kind === "user");
	const first = blocks[at];
	const task = first?.kind === "event" && first.event.kind === "user" ? first.event.text : undefined;
	// Its own link heads the stream, and a turn's end says nothing here: the band says how it went.
	const shown = blocks.filter((block, index) => index !== at && !(block.kind === "event" && (block.event.kind === "link" || block.event.kind === "turn")));
	const last = shown[shown.length - 1];
	if (!reported || last?.kind !== "event" || last.event.kind !== "agent") return { task, blocks: shown, result: undefined };
	// A message laid out in several bubbles is written as several lines, the later ones "<id>-2", "<id>-3".
	const newest = last.event.id;
	let from = shown.length - 1;
	for (;;) {
		const before = shown[from - 1];
		if (before?.kind !== "event" || before.event.kind !== "agent" || !newest.startsWith(`${before.event.id}-`)) break;
		from -= 1;
	}
	const result = shown
		.slice(from)
		.map((block) => (block.kind === "event" && block.event.kind === "agent" ? block.event.text : ""))
		.join("\n\n")
		.trim();
	return result === "" ? { task, blocks: shown, result: undefined } : { task, blocks: shown.slice(0, from), result };
}

const clock = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" });

/** Now, each second while the run works, so its time counts up. */
function useSecond(running: boolean): number {
	const [now, setNow] = useState(() => Date.now());
	useEffect(() => {
		if (!running) return;
		const tick = window.setInterval(() => setNow(Date.now()), 1000);
		return () => window.clearInterval(tick);
	}, [running]);
	return now;
}

export function RunPane({
	open,
	row,
	run,
	teammate,
	events,
	streaming,
	onStop,
	onBack,
	onClose,
}: {
	open: ThreadRef;
	/** What the list knows of it, once read. */
	row: ThreadSummary | undefined;
	/** Its roster row while it runs: its start, its model, whether it can be stopped. */
	run: RunningSubagent | undefined;
	/** The teammate whose run it is, and whom it reports to. */
	teammate: { id: string; name: string; avatarHash?: string | undefined };
	/** The run's stream, its own link at its head. */
	events: TranscriptEvent[];
	streaming: Streaming[];
	/** The person's Stop (`thread.cancel`). */
	onStop(): Promise<unknown>;
	onBack(): void;
	onClose(): void;
}) {
	const id = open.thread;
	const link = useMemo(() => events.findLast((event): event is Link => event.kind === "link"), [events]);
	const saved = link?.state ?? row?.state;
	const live = saved === undefined ? run !== undefined : saved !== "closed";
	const state = runStateOf(live, link?.end ?? row?.end);
	const blocks = useMemo(() => withStreaming(toBlocks(events, true), streaming), [events, streaming]);
	const { task, blocks: shown, result } = useMemo(() => runStream(blocks, state === "Done"), [blocks, state]);
	const steps = stepCount(events);
	const startedAt = run?.startedAt ?? row?.startedAt ?? link?.ts;
	const now = useSecond(live);
	const took = startedAt === undefined ? undefined : live ? now - startedAt : (link?.elapsedMs ?? (row === undefined ? undefined : row.updatedAt - startedAt));
	const endedAt = startedAt !== undefined && took !== undefined ? startedAt + took : row?.updatedAt;
	const title = run?.title ?? row?.title ?? link?.title ?? open.title ?? "Helper";
	const [refused, setRefused] = useState<string | null>(null);
	const [stopping, setStopping] = useState(false);
	const stop = () => {
		setRefused(null);
		setStopping(true);
		void onStop().catch((error: unknown) => {
			setStopping(false);
			setRefused(error instanceof Error ? error.message : String(error));
		});
	};
	const at = endedAt === undefined ? "" : ` at ${clock.format(new Date(endedAt))}`;
	const foot = live ? `Reports to ${teammate.name} when it finishes.` : state === "Done" ? `Reported to ${teammate.name}${at}.` : `${state}${at}.`;

	return (
		<section className="dock-page run-pane" aria-label={`Helper of ${teammate.name}: ${title}`}>
			<Band>
				<button type="button" className="control btn-icon pane-back" title="Back" aria-label="Back" onClick={onBack}>
					<ArrowLeftIcon />
				</button>
				<BandKind kind={threadFamily("run")} state={state} />
				<PaneClose onClose={onClose} />
			</Band>
			<PaneHead
				title={title}
				line={<StateLine word={state === "Working" ? "Working now" : state} detail={`${steps} ${steps === 1 ? "step" : "steps"}`} time={took === undefined ? undefined : stopwatch(took)} />}
				facts={[
					["Sent by", teammate.name],
					["Model", run?.model],
					["Started", startedAt !== undefined ? clockWords(startedAt) : undefined],
				]}
			/>
			{task !== undefined && <TaskCard eyebrow={`Asked by ${teammate.name}`} text={task} />}
			<SectionRule title="Activity" status={live && waitsOnPerson(events) ? "blocked" : STATUS[state]} />
			<WorkStream
				thread={id}
				blocks={shown}
				live={live}
				worker={{ id: teammate.id, name: teammate.name, hash: teammate.avatarHash }}
				// Its teammate may tell it more after the task; nothing else speaks in a run.
				said={(event) => (event.kind === "agent" ? { name: "Helper", mine: false, plain: true } : event.kind === "user" ? { name: teammate.name, mine: false, plain: true } : null)}
			>
				{result !== undefined && <ResultCard eyebrow="Result" aside={took === undefined ? undefined : stopwatch(took)} text={result} />}
				{shown.length === 0 && result === undefined && !live && <p className="work-empty">Nothing was written.</p>}
			</WorkStream>
			{refused !== null && <p className="dock-note selectable" style={{ color: "var(--warn)" }}>{refused}</p>}
			<SpineFoot
				action={
					live &&
					run?.stoppable === true && (
						<button type="button" className="control btn btn-sm" title="Stop this helper" disabled={stopping} onClick={stop}>
							Stop
						</button>
					)
				}
			>
				{foot}
			</SpineFoot>
		</section>
	);
}
