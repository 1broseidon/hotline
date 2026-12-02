import { Fragment, memo, type ReactNode, useContext, useEffect, useMemo, useRef, useState } from "react";
import type { Person } from "../../avatars";
import type { ToolOutput, ToolStatus } from "../../generated/contract";
import type { Step } from "../../scheduledRuns";
import { ChevronDownIcon, ChevronRightIcon } from "../../icons";
import { joinThoughts, outputText, stepTitle } from "../../stepText";
import { failedRuns, markOf, outcomesOf } from "../../outcomes";
import type { RunLink } from "../../scheduledRuns";
import { durationText, SITES_NAMED, sitesOf, sitesSaid, sourcesOf, turnTook } from "../../turnFacts";
import { Favicons } from "../Favicon";
import { inboxWords } from "../../inbox";
import { InboxRows, InboxSentRow, InboxSortedRow, pickedUp, TurnOrigin } from "./InboxLines";
import { Sources } from "./Sources";

/** The quiet disclosure under a reply that opens its turn's path. */
function StepsCaption({
	expanded,
	inPlaceOpen = expanded,
	title,
	onClick,
	label,
	sources,
	children,
}: {
	expanded: boolean;
	/** A path open in the pane still points to it, rather than down to rows in place. */
	inPlaceOpen?: boolean;
	title?: string;
	onClick: () => void;
	label: ReactNode;
	sources?: ReactNode;
	children?: ReactNode;
}) {
	return (
		<button type="button" className="steps-caption" title={title} aria-expanded={expanded} onClick={onClick}>
			{children}
			{/* The stack and the label wrap together; a stack still asking for icons leaves an empty span that CSS skips, dot and all. */}
			<span className="steps-caption-end">
				{sources !== undefined && <span className="steps-caption-sources">{sources}</span>}
				<span className="steps-caption-took">
					{label !== undefined && <span>{label}</span>}
					{inPlaceOpen ? <ChevronDownIcon /> : <ChevronRightIcon />}
				</span>
			</span>
		</button>
	);
}

/**
 * The line under a reply: what the turn left behind, in the teammate's own
 * words, each marked by how it went (failed first, in red), then the sites
 * of the web pages it read as a stack of their icons, then how long it took.
 * What it read and sent of its inbox is said there too ("Sent a message"):
 * the chat has no line of its own for it.
 * A helper or a command the turn started that failed is marked failed
 * there too, first of all: the conversation has no row of its own for one,
 * and a failure is what the person must not miss. The sources are not
 * outcomes, since nothing was left behind, so they carry no mark; they are
 * on the line because for an answer of fact they are its evidence, the one
 * part of the path someone who does not code looks for. A turn that left
 * nothing behind and read nothing says only its time. The parts run together
 * from the left as one short line of text, a dot between each, and the time
 * and the chevron come straight after the last of them, as on the phone: the
 * line is about the reply above it, so it sits where the reply does, and the
 * press hugs it as the conversation's other quiet lines do. It is always the
 * way in: pressed, it opens the path the turn took, in the pane beside a
 * conversation (`onOpenWork`) or in place in a thread or a run, where the
 * live rows show only if you pressed the mark; either way the path lists
 * the sources by name first. While the turn is still on it there is no line
 * at all — the mark is the line.
 * A turn the inbox woke (`origin`, the items that woke it) starts its line
 * with what it picked up, whose and its title, where it would say what it
 * read: the same words a chapter that inbox items started says under its
 * rule, so the same event reads one way. That part opens the item; the rest
 * opens the path, as ever. An item the inbox does not know leaves the line
 * as it was, what it read counted.
 */
export const Steps = memo(function Steps({
	id,
	items,
	elapsed,
	live,
	shown,
	people,
	origin: woke,
	onOpenWork,
	open: paneOpen,
}: {
	id: string;
	items: Step[];
	elapsed?: number;
	live: boolean;
	shown: boolean;
	people?: ReadonlyMap<string, Person> | undefined;
	/** The inbox items that woke the turn, when the inbox started it (tapeRows.ts, `turnOrigins`). */
	origin?: readonly string[] | undefined;
	onOpenWork?(blockId: string): void;
	open?: boolean;
}) {
	const [toggled, setToggled] = useState(false);
	const inPane = onOpenWork !== undefined;
	const open = inPane ? false : live ? shown : toggled;
	const { items: known } = useContext(InboxRows);
	const origin = useMemo(() => (woke === undefined ? undefined : pickedUp(woke, known, people)), [woke, known, people]);
	const outcomes = useMemo(() => outcomesOf(items), [items]);
	const failed = useMemo(() => failedWords(failedRuns(items)), [items]);
	const sites = useMemo(() => sitesOf(items), [items]);
	const took = useMemo(() => turnTook(items, elapsed), [items, elapsed]);
	const inbox = useMemo(() => inboxWords(items, origin === undefined), [items, origin]);
	const expanded = inPane ? paneOpen === true : open;
	if (items.length === 0) return null;

	const caption = !live && (
		<StepsCaption
			title={expanded ? "Hide the path" : "Show the path"}
			expanded={expanded}
			inPlaceOpen={open}
			onClick={() => (inPane ? onOpenWork(id) : setToggled(!open))}
			// With no time and nothing else to say, the line names what it opens rather than standing as a bare chevron.
			label={took !== null && took > 0 ? durationText(took) : failed.length > 0 || outcomes.length > 0 || inbox !== undefined || sites.length > 0 ? undefined : "Steps"}
			sources={sites.length > 0 ? <Favicons sites={sites} most={SITES_NAMED} size={16} said={sitesSaid(sites)} /> : undefined}
		>
			{failed.map((words) => (
				<span key={words} className="outcome" data-mark="failed">
					{words}
				</span>
			))}
			{outcomes.map((outcome) => (
				<span key={outcome.id} className="outcome" data-mark={markOf(outcome)}>
					{outcome.message}
				</span>
			))}
			{inbox !== undefined && <span data-kind="inbox-words">{inbox}</span>}
		</StepsCaption>
	);
	return (
		<div className="my-2">
			{caption !== false && origin !== undefined ? (
				<div className="steps-line">
					<TurnOrigin origin={origin} />
					{caption}
				</div>
			) : (
				caption
			)}
			{open && (
				<div className="steps ml-[11px]">
					<InPlaceSources items={items} />
					<StepRows items={items} people={people} />
				</div>
			)}
		</div>
	);
});

/** The path opened in place lists the pages read by name at its top, as the pane's does. */
function InPlaceSources({ items }: { items: Step[] }) {
	const sources = useMemo(() => sourcesOf(items), [items]);
	return sources.length > 0 ? <Sources sources={sources} /> : null;
}

/**
 * What failed among the helpers and commands a turn started, as the line
 * under the reply says it: "Helper failed: Fetch the READMEs", or "3 helpers
 * failed" for more than one, and each command by its own name.
 */
export function failedWords(runs: RunLink[]): string[] {
	const helpers = runs.filter((run) => run.runKind !== "shell");
	const commands = runs.filter((run) => run.runKind === "shell");
	const said = commands.map((run) => `Command failed: ${run.title}`);
	if (helpers.length === 1) said.unshift(`Helper failed: ${helpers[0]!.title}`);
	if (helpers.length > 1) said.unshift(`${helpers.length} helpers failed`);
	return said;
}

/**
 * Each step as a row, its detail behind a press: a run of thoughts as one
 * "Thinking" row, since harnesses send thinking in pieces that break
 * mid-sentence, and a tool with its output. What the teammate said it was on
 * heads the rows after it, and what it left behind is marked where it said it.
 * What it wrote in a quiet turn, which reached nobody, is no thinking: it is
 * shown whole where it wrote it.
 */
export function StepRows({
	items,
	settled = false,
	openId,
	people,
}: {
	items: Step[];
	/** The turn is over: nothing in it is still running. */
	settled?: boolean;
	/** The row to open on arrival, brought into view: the one pressed in the peek. */
	openId?: string | undefined;
	people?: ReadonlyMap<string, Person> | undefined;
}) {
	const rows: ({ kind: "thinking"; id: string; pieces: string[] } | { kind: "said"; id: string; text: string } | Exclude<Step, { kind: "thought" }>)[] = [];
	for (const item of items) {
		const last = rows[rows.length - 1];
		if (item.kind === "thought" && item.said === true) rows.push({ kind: "said", id: item.id, text: item.text });
		else if (item.kind === "thought") {
			if (last?.kind === "thinking") last.pieces.push(item.text);
			else rows.push({ kind: "thinking", id: item.id, pieces: [item.text] });
		} else rows.push(item);
	}
	return rows.map((row, at) =>
		row.kind === "thinking" ? (
			<Thought key={row.id} id={row.id} text={joinThoughts(row.pieces)} live={!settled && at === rows.length - 1} startOpen={row.id === openId} />
		) : row.kind === "said" ? (
			<p key={row.id} className="step-outcome" data-said="" data-step-id={row.id}>
				{row.text}
			</p>
		) : row.kind === "activity" ? (
			row.message !== undefined && (
				<p key={row.id} className="step-heading" data-step-id={row.id}>
					{row.message}
				</p>
			)
		) : row.kind === "link" ? (
			// Only a teammate's own tape holds a helper's line, and that path is
			// read in the pane (Trail), never in place.
			null
		) : row.kind === "outcome" ? (
			<p key={row.id} className="step-outcome outcome" data-step-id={row.id} data-mark={markOf(row)}>
				{row.message}
			</p>
		) : row.kind === "inbox_sent" ? (
			<InboxSentRow key={row.id} title={row.title} sent={[row]} people={people} quiet />
		) : row.kind === "inbox_sorted" ? (
			<Fragment key={row.id}>
				{row.entries.map((entry, entryAt) => (
					<InboxSortedRow key={`${row.id}:${entryAt}`} entry={entry} people={people} />
				))}
			</Fragment>
		) : (
			<Tool
				key={row.id}
				id={row.id}
				title={row.title}
				// A harness that never closed a call leaves it running on the tape after the turn ended.
				status={settled && (row.status === "in_progress" || row.status === "pending") ? "completed" : row.status}
				output={row.output}
				startOpen={row.id === openId}
			/>
		),
	);
}

/** A row asked to open on arrival is brought into view once, where its pane can show it. */
function useArrival(startOpen: boolean) {
	const row = useRef<HTMLDivElement>(null);
	useEffect(() => {
		if (startOpen) row.current?.scrollIntoView({ block: "nearest" });
	}, [startOpen]);
	return row;
}

/** What the agent was thinking: "Thinking" until pressed, the whole thought after. */
function Thought({
	id,
	text,
	live,
	startOpen,
}: {
	id: string;
	text: string;
	/** Still arriving. */
	live: boolean;
	startOpen: boolean;
}) {
	const [open, setOpen] = useState(startOpen);
	const row = useArrival(startOpen);
	return (
		<div ref={row} data-step-id={id}>
			<button type="button" className="step" aria-expanded={open} onClick={() => setOpen((was) => !was)}>
				<span aria-hidden="true" className={`step-mark ${live ? "beat" : ""}`} style={{ boxShadow: "inset 0 0 0 1.5px var(--ink-4)" }} />
				<span className="step-title text-ink-3">Thinking</span>
				{open ? <ChevronDownIcon className="shrink-0 text-ink-3" /> : <ChevronRightIcon className="shrink-0 text-ink-3" />}
			</button>
			{open && <div className="step-out font-sans not-italic">{text}</div>}
		</div>
	);
}

const STATUS_INK: Record<ToolStatus, string> = {
	pending: "var(--ink-4)",
	in_progress: "var(--accent)",
	completed: "var(--ink-4)",
	failed: "var(--danger)",
};

/** A tool call: what it was, how it went, and its output behind a press. */
function Tool({
	id,
	title,
	status,
	output,
	startOpen,
}: {
	id: string;
	title: string;
	status: ToolStatus;
	output: ToolOutput[] | undefined;
	startOpen: boolean;
}) {
	// Some harnesses record an empty text output; that is nothing to open.
	const hasOutput = output !== undefined && output.some((one) => one.type === "diff" || one.text.trim() !== "");
	const [open, setOpen] = useState(startOpen && hasOutput);
	const row = useArrival(startOpen);
	return (
		<div ref={row} data-step-id={id}>
			<button
				type="button"
				className="step"
				aria-expanded={hasOutput ? open : undefined}
				disabled={!hasOutput}
				onClick={() => setOpen((was) => !was)}
			>
				<span
					aria-hidden="true"
					className={`step-mark ${status === "in_progress" ? "beat" : ""}`}
					style={{ background: STATUS_INK[status] }}
				/>
				<span className="step-title" title={title}>
					{stepTitle(title)}
				</span>
				{status === "failed" && <span className="shrink-0 text-danger">failed</span>}
				{status === "in_progress" && <span className="shrink-0 text-ink-3">running</span>}
				{hasOutput && (open ? <ChevronDownIcon className="shrink-0 text-ink-3" /> : <ChevronRightIcon className="shrink-0 text-ink-3" />)}
			</button>
			{open && hasOutput && <StepOutput output={output} />}
		</div>
	);
}

/** A tool's output, cleaned once per output rather than on every streamed word. */
export const StepOutput = memo(function StepOutput({ output }: { output: ToolOutput[] }) {
	const parts = useMemo(
		() => output.map((one) => ({ edit: one.type === "diff", text: outputText(one) })).filter((part) => part.text !== ""),
		[output],
	);
	return (
		<div className="step-out">
			{parts.map((part, at) => (
				<div key={at} className="step-out-part">
					{part.edit ? <EditLines text={part.text} /> : part.text}
				</div>
			))}
		</div>
	);
});

/** An edit: its path, then its lines tinted by whether they went or came, a run of one kind as one block. */
function EditLines({ text }: { text: string }) {
	const [path, ...lines] = text.split("\n");
	const runs: { kind: string; lines: string[] }[] = [];
	for (const line of lines) {
		const kind = line.startsWith("+ ") ? "step-edit-add" : line.startsWith("- ") ? "step-edit-del" : "step-edit-same";
		const last = runs[runs.length - 1];
		if (last?.kind === kind) last.lines.push(line);
		else runs.push({ kind, lines: [line] });
	}
	return (
		<>
			<div className="step-edit-path">{path}</div>
			{runs.map((run, at) => (
				<div key={at} className={run.kind}>
					{run.lines.join("\n")}
				</div>
			))}
		</>
	);
}
