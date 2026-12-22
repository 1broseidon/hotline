import { type ReactNode, useEffect, useMemo, useState } from "react";
import type { ScheduleEntry, ThreadId, ThreadSummary, TranscriptEvent } from "../../generated/contract";
import { ChevronDownIcon, ChevronRightIcon } from "../../icons";
import { type JobRun, countdown, jobRuns, postingWords, scheduleWords, timeOfDay } from "../../jobRuns";
import { firstLine } from "../../room";
import { useThread } from "../../tape";
import { wire } from "../../wire";
import { threadFamily } from "../../threadKinds";
import { powersOf, withoutWords } from "../../dock";
import { ErrorCard } from "../ErrorCard";
import { Markdown } from "../Markdown";
import type { ThreadRef } from "../Transcript";
import { AskCard, waits } from "../transcript/AskCard";
import { TrailSteps, useHot } from "../transcript/Trail";
import { ThreadBand, PaneHead } from "./Pane";
import { ThreadComposer } from "./ThreadComposer";
import { Mark, type MarkKind, SectionRule, StateLine } from "./Spine";

/*
 * A job's pane (docs/design/thread-panes.html, tab Job): work the person
 * watches, on a schedule. Its head says what it is and how it stands, then
 * its schedule, when it runs next, counted down, and what it last posted;
 * then its Runs, newest first, each a line on the pane's spine that opens to
 * what it found, the cards it asked with and its steps, the one running open
 * and live, and one with a card still waiting open on it. The band has Stop while a run is running and End job while the job
 * lives, and Remove once it has ended, which takes it off the list. There is no Run now: the desk has no command that fires a job
 * early, and a key that does nothing is not drawn.
 */

/** The job open in the pane, as the desk keeps its thread and its schedule. */
export function JobPane({
	open,
	row,
	job,
	teammate,
	working,
	onChanged,
	onBack,
	said = null,
}: {
	open: ThreadRef;
	row: ThreadSummary | undefined;
	/** What the window's menu or rail was refused with, said here as the conversation would. */
	said?: string | null;
	/** The job, as the schedules view says; none once it is deleted. */
	job: ScheduleEntry | undefined;
	teammate: { id: string; name: string };
	/** A turn of the job's thread is running: see `turnRunning`. */
	working: boolean;
	onChanged(): void;
	onBack(): void;
}) {
	const id = open.thread;
	const { events, more, earlier, prompt, cancel, interrupt, close } = useThread(id);
	// A job ends on the schedules view before the list is read again.
	const ended = job?.endedAt !== undefined || row?.state === "closed";
	const [refused, setRefused] = useState<string | null>(null);
	const refuse = (error: unknown) => setRefused(error instanceof Error ? error.message : String(error));
	const act = (what: () => Promise<unknown>) => {
		setRefused(null);
		void what().then(onChanged, refuse);
	};
	return (
		<JobPage
			title={job?.name ?? row?.title ?? open.title ?? "Job"}
			teammate={teammate}
			thread={id}
			job={job}
			ended={ended}
			events={events}
			working={working && !ended}
			more={more}
			onEarlier={earlier}
			onStop={() => act(cancel)}
			onEnd={() => act(close)}
			onRemove={() => act(() => wire.command("schedule.cancel", { id: id.key }).then(onBack))}
			onBack={onBack}
			refused={refused ?? said}
			composer={!powersOf("job", ended ? "closed" : "live").say ? null : <ThreadComposer thread={id} name={teammate.name} working={working} prompt={prompt} interrupt={interrupt} onRefused={refuse} />}
		/>
	);
}

/** The job as drawn: the band, the head, its next run and last post, its runs, and the composer the caller hands in. */
export function JobPage({
	title,
	teammate,
	thread,
	job,
	ended,
	events,
	working,
	more = false,
	onEarlier,
	onStop,
	onEnd,
	onRemove,
	onBack,
	refused = null,
	composer = null,
	now: fixedNow,
}: {
	title: string;
	teammate: { id: string; name: string };
	/** The job's own thread, where its cards are answered. */
	thread: ThreadId;
	job: ScheduleEntry | undefined;
	ended: boolean;
	events: TranscriptEvent[];
	/** A run is running now. */
	working: boolean;
	/** Older lines are on the desk: the runs are counted from the first loaded, so they go unnumbered. */
	more?: boolean;
	onEarlier?(): Promise<void>;
	onStop(): void;
	onEnd(): void;
	/** Takes an ended job off the list; its thread goes with it. */
	onRemove?(): void;
	onBack(): void;
	refused?: string | null;
	composer?: ReactNode;
	/** The time to count down from, for a test; the clock otherwise. */
	now?: number;
}) {
	const ticking = useNow(!ended && fixedNow === undefined);
	const now = fixedNow ?? ticking;
	const runs = useMemo(() => jobRuns(events, working).reverse(), [events, working]);
	const schedule = job === undefined ? undefined : scheduleWords(job);
	const without = withoutWords(job?.without);
	// A last run that sent a colleague something waits for the reply with no run to come: the state line says on whom.
	const waitingOn = !ended && !working && job?.awaiting !== undefined ? job.awaiting.join(", ") : undefined;
	return (
		<section className="dock-page" aria-label={`Job of ${teammate.name}: ${title}`}>
			<ThreadBand title={title} kind={threadFamily("job")} state={ended ? "ended" : working ? "running" : "scheduled"} onBack={onBack}>
				{working && (
					<button type="button" className="control btn-quiet px-2 text-sm" title="Stop this run" onClick={onStop}>
						Stop
					</button>
				)}
				{!ended && (
					<button type="button" className="control btn-quiet px-2 text-sm" title="End this job" onClick={onEnd}>
						End job
					</button>
				)}
				{ended && job !== undefined && onRemove !== undefined && (
					<button type="button" className="control btn-quiet px-2 text-sm" title="Take it off the list" onClick={onRemove}>
						Remove
					</button>
				)}
			</ThreadBand>
			<PaneHead
				line={<StateLine word={ended ? "Ended" : working ? "Running now" : waitingOn !== undefined ? `Waiting on ${waitingOn}` : "Scheduled"} time={working && runs[0] !== undefined ? timeOfDay(runs[0].ts) : undefined} />}
				facts={[
					// When it runs and what it posts, in one fact: a fourth row would be one too many.
					["Schedule", job === undefined ? schedule : `${schedule} · ${postingWords(job)}`, "wraps"],
					["Next run", ended || job === undefined || waitingOn !== undefined ? "None" : job.pausedOnMove || job.dispatching !== undefined ? "Paused" : working ? "Running" : countdown(job.nextAt - now)],
					["Last posted", job?.lastPost === undefined ? "Nothing yet" : `${timeOfDay(job.lastPost.at)} · ${firstLine(job.lastPost.text)}`],
				]}
			/>
			{without !== "" && <p className="dock-note selectable">{without}</p>}
			<SectionRule title="Runs" count={runs.length} status={runs.some((run) => asking(run, now)) ? "blocked" : working ? "live" : ended ? "stopped" : undefined} />
			<div className="pane-stream">
				<ol className="job-runs spine-list" aria-label="Runs">
					{runs.map((run) => (
						<RunSection key={run.id} run={run} numbered={!more} asks={asking(run, now)} teammate={teammate} thread={thread} />
					))}
				</ol>
				{runs.length === 0 && <p className="dock-note px-0">No runs yet.</p>}
				{more && onEarlier !== undefined && (
					<button type="button" className="control btn btn-sm mt-2 self-center" onClick={() => void onEarlier()}>
						Earlier runs
					</button>
				)}
			</div>
			{refused !== null && (
				<p className="dock-note selectable" style={{ color: "var(--warn)" }}>
					{refused}
				</p>
			)}
			{!ended && composer}
		</section>
	);
}

/** Now, each second while `running`. */
function useNow(running: boolean): number {
	const [now, setNow] = useState(() => Date.now());
	useEffect(() => {
		if (!running) return;
		const tick = setInterval(() => setNow(Date.now()), 1000);
		return () => clearInterval(tick);
	}, [running]);
	return now;
}

/** A run's mark on the spine: posted is done, a run that posted nothing or was stopped is dim. */
const RUN_MARKS: Record<JobRun["state"], MarkKind> = { working: "live", posted: "done", done: "stopped", stopped: "stopped", failed: "failed" };

const STATE_WORDS: Record<JobRun["state"], string> = {
	working: "working",
	posted: "posted",
	done: "nothing posted",
	stopped: "stopped",
	failed: "failed",
};

/** Whether a card the run asked the person with still waits, though the run itself may have ended. */
function asking(run: JobRun, now: number): boolean {
	return run.asks.some((ask) => waits(ask, now));
}

/** What a run is called on its line: its number among the firings, or the person's line that opened it. */
function runName(run: JobRun, numbered: boolean): string {
	if (run.asked !== undefined) return `Message · ${firstLine(run.asked)}`;
	return numbered && run.number !== undefined ? `Run ${run.number}` : "Run";
}

/**
 * One run as a section: its line says which run, how it stands and when,
 * and opens to what it found, its cards and its steps. The run working now
 * opens on arrival and shows its steps as they come, and so does one with a
 * card waiting (`asks`), which says it needs you until it is answered.
 */
function RunSection({ run, numbered, asks, teammate, thread }: { run: JobRun; numbered: boolean; asks: boolean; teammate: { id: string; name: string }; thread: ThreadId }) {
	const live = run.state === "working";
	const [open, setOpen] = useState(live || asks);
	// A card that comes while it is folded opens it: the run says it needs you, and that is where.
	useEffect(() => {
		if (asks) setOpen(true);
	}, [asks]);
	const hot = useHot();
	const hasBody = run.found !== "" || run.steps.length > 0 || run.notices.length > 0 || run.asks.length > 0;
	return (
		<li className="job-run" data-state={run.state} data-open={open || undefined}>
			<button type="button" className="job-run-head" aria-expanded={hasBody ? open : undefined} disabled={!hasBody} onClick={() => setOpen((was) => !was)}>
				<Mark kind={asks ? "waiting" : RUN_MARKS[run.state]} blocked={asks} />
				<span className="min-w-0 truncate">
					{runName(run, numbered)} · {asks ? "needs you" : STATE_WORDS[run.state]}
				</span>
				<span className="job-run-when">{live ? "now" : timeOfDay(run.ts)}</span>
				{hasBody && (open ? <ChevronDownIcon className="spine-chevron" /> : <ChevronRightIcon className="spine-chevron" />)}
			</button>
			{open && hasBody && (
				<div className="job-run-body">
					{run.found !== "" && (
						<div className="job-run-found selectable">
							<Markdown text={run.found} />
						</div>
					)}
					{run.asks.map((ask) => (
						<AskCard key={ask.id} ask={ask} personaId={teammate.id} thread={thread} ownerName={teammate.name} />
					))}
					{run.notices.map((notice) =>
						// A failure reads as the conversation reads it: its title and plain words, the report behind Details.
						notice.failed ? (
							<ErrorCard key={notice.id} text={notice.text} />
						) : (
							<p key={notice.id} className="job-run-notice selectable">
								{notice.text}
							</p>
						),
					)}
					{run.steps.length > 0 && (
						<div className="spine-nested">
							<TrailSteps items={run.steps} settled={!live} hot={hot} />
						</div>
					)}
				</div>
			)}
		</li>
	);
}
