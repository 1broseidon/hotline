import { conversationKey } from "../drafts";
import { startCall } from "../voice/call";
import { type RefObject, useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { Attachment, ThreadId, ThreadSummary } from "../generated/contract";
import { carry } from "../serverFiles";
import { sends, useReturned, useSends } from "../sends";
import type { Refill } from "./Conversation";
import {
	conversationWith,
	openerOf,
	openerWords,
	pairWith,
	powersOf,
	rowTitle,
	threadOwnerId,
	turnRunning,
	withTurns,
} from "../dock";
import { type Person, usePeople } from "../avatars";
import { useAsides } from "../asides";
import { sideTitle } from "../links";
import { answerCard, sameThread, useThread } from "../tape";
import { nameIn, useJobs, useThreadRows } from "../threadRows";
import { glowOf } from "../bubbles";
import { deskWire } from "../desks";
import type { RosterEntry } from "../wire";
import { workingState } from "../activity";
import { Composer } from "./Composer";
import { Transcript, type ThreadRef } from "./Transcript";
import { LoopIn } from "./LoopIn";
import { PaneHead, ThreadBand, ThreadNamed } from "./thread/Pane";
import { SectionRule, StateLine, type Status, waitsOnPerson } from "./thread/Spine";
import { RunPane } from "./thread/RunPane";
import { HandoffPane } from "./thread/HandoffPane";
import { PairPane } from "./thread/PairPane";
import { CommandPane, runLink } from "./thread/CommandPane";
import { CallPane } from "./thread/CallPane";
import { JobPane } from "./thread/JobPane";
import { clockWords, threadFamily } from "../threadKinds";
import { useInboxWork } from "../inbox";

/**
 * A thread in the conversation's place (owner's answer 3, 2026-11-29): one
 * press on it anywhere (the menu's tree, its line in the conversation, a
 * link, All threads) puts it where the conversation was, and Back, the menu's
 * Conversation row or Escape brings the conversation back the same way. A
 * work thread, a handoff, a pair, a subagent's run, a command, a call and a
 * job are each read through their own pane, which says what the thread is
 * and how it stands, the brief it was handed and who handed it, then its
 * work as it happens. Its verbs stand under the menu's tree while the menu is
 * open (`ThreadPlace`), and in its band while it is not.
 */
export function ThreadPage({
	open,
	entry,
	roster,
	onOpen,
	onBack,
	onOpenInboxItem,
	said = null,
}: {
	open: ThreadRef;
	/** What the window's menu or rail was refused with: said here, as the conversation would say it. */
	said?: string | null;
	/** Whose conversation the thread stands in. */
	entry: RosterEntry;
	roster: RosterEntry[];
	/** Another thread, opened from this one, in its place. */
	onOpen(open: ThreadRef): void;
	/** The conversation back. */
	onBack(): void;
	/** Opens an inbox item on the menu's inbox page: one the thread sent, or the one it was taken from. */
	onOpenInboxItem(itemId: string): void;
}) {
	const teammate = { id: entry.persona.id, name: entry.persona.name, avatarHash: entry.persona.avatar?.hash };
	const { rows: listed, reload } = useThreadRows(entry);
	const listedFor = entry.persona.id;
	const rows = useMemo(() => withTurns(listed, roster, listedFor), [listed, roster, listedFor]);
	const jobs = useJobs(listedFor);
	/* A teammate on a linked desk is in no roster here; its pair's row names it ("Lou on grizzly"). */
	const nameOf = useCallback((personaId: string) => nameIn(roster, rows, personaId), [roster, rows]);
	const people = usePeople(roster);
	const row = rows.find((one) => sameThread(one.thread, open.thread));
	const owner = roster.find((one) => one.persona.id === threadOwnerId(row, listedFor));
	/* Work taking an inbox item started: a work thread in its pane, never a handoff. */
	const inboxWork = useInboxWork(listedFor);
	const working = turnRunning(owner, open.thread, row);
	const key = `${open.thread.kind}:${open.thread.key}`;
	const named = useMemo(() => ({ entry }), [entry]);

	return (
		<ThreadNamed.Provider value={named}>
		<div className="thread-place dock" data-glow={glowOf(entry.persona.bubble, entry.persona.id)}>
			{open.thread.kind === "call" ? (
				<CallPane key={key} open={open} row={row} teammate={teammate} working={working} onChanged={reload} onOpen={onOpen} onBack={onBack} said={said} />
			) : open.thread.kind === "job" ? (
				<JobPane key={key} open={open} row={row} job={jobs.find((one) => one.id === open.thread.key)} teammate={teammate} working={working} onChanged={reload} onBack={onBack} said={said} />
			) : (
				<ThreadView
					key={key}
					open={open}
					row={row}
					teammate={teammate}
					nameOf={nameOf}
					people={people}
					working={working}
					roster={roster}
					onChanged={reload}
					onOpen={onOpen}
					onOpenInboxItem={onOpenInboxItem}
					inboxItem={open.thread.kind === "side" ? inboxWork.get(open.thread.key) : undefined}
					onBack={onBack}
					said={said}
				/>
			)}
		</div>
		</ThreadNamed.Provider>
	);
}

/** Focus lands on the pane's first useful thing when a page of it opens. */
function useFocusOnOpen(root: RefObject<HTMLElement | null>, first: string | string[], ready = true) {
	const done = useRef(false);
	const selector = Array.isArray(first) ? first.join("|") : first;
	useEffect(() => {
		if (done.current || !ready) return;
		const dock = root.current?.closest(".thread-place");
		const target = selector.split("|").map((one) => dock?.querySelector<HTMLElement>(one)).find((one) => one != null);
		if (target === null || target === undefined) return;
		done.current = true;
		target.focus();
	}, [root, selector, ready]);
}

/* ------------------------------------------------------------ one thread */

/**
 * A thread, open in the pane, whatever its kind: under its band a head that
 * says what kind of thread it is and what the person is to it, then the same
 * conversation view the main chat is, and below it a composer only where it
 * can be spoken in. A work
 * thread is the same teammate in a second conversation, answerable, and a
 * parked one says so: saying something in it brings its agent back. Loop in…
 * brings a colleague in for one answer, and End thread ends it, and the
 * handoff into it when a teammate handed it over; once closed the page is the
 * thread, read-only, with a Continue where
 * the composer was. A pair and a subagent's run are read, not spoken
 * in: a run is told its task once and reports once. A call and a job have
 * panes of their own (thread/CallPane, thread/JobPane).
 */
function ThreadView({
	open,
	row,
	teammate,
	nameOf,
	people,
	working,
	roster,
	onChanged,
	onOpen,
	onOpenInboxItem,
	inboxItem,
	onBack,
	said,
}: {
	open: ThreadRef;
	/** What the window's menu or rail was refused with. */
	said: string | null;
	/** The team, for Loop in…'s colleagues. */
	roster: RosterEntry[];
	/** What the list knows of it: its state and its title. */
	row: ThreadSummary | undefined;
	teammate: { id: string; name: string; avatarHash?: string | undefined };
	nameOf(personaId: string): string | undefined;
	people: ReadonlyMap<string, Person>;
	/** A turn of this thread is running: see `turnRunning`. */
	working: boolean;
	/** The thread was archived or continued: the list reads itself again. */
	onChanged(): void;
	onOpen(open: ThreadRef): void;
	/** Opens an item in the pane, with Back here: one the thread sent, or the one it was taken from. */
	onOpenInboxItem(itemId: string): void;
	/** The inbox item taking which started it: the work thread's own pane, with the item's words over it, not a handoff's, and a way to the item. */
	inboxItem?: string | undefined;
	onBack(): void;
}) {
	const id = open.thread;
	const fromInbox = inboxItem !== undefined;
	const { events, streaming, more, earlier, prompt, cancel, interrupt, close, resume } = useThread(id);
	const state = row?.state ?? "live";
	// A teammate's handoff is the two teammates' work: the person speaks in it, and only its result ends it.
	// Work taking an inbox item started names its sender as opener, as a handoff did; it is drawn as a work thread.
	const sender = openerOf(row);
	const opener = fromInbox ? undefined : sender;
	// Opened from the pane of whoever handed it over, a handoff is still the receiver's: its lines and its bar name them.
	const ownerId = threadOwnerId(row, teammate.id);
	const self = ownerId === teammate.id ? teammate : { id: ownerId, name: nameOf(ownerId) ?? "a teammate", avatarHash: people.get(ownerId)?.hash };
	const powers = powersOf(id.kind, state, sender !== undefined);
	const closed = state === "closed";
	const parked = state === "parked";
	const turning = working && !closed;
	const other = id.kind === "pair" ? pairWith(id.key, self.id) : undefined;
	const withName = open.withName ?? (other === undefined ? undefined : nameOf(other)) ?? "a teammate";
	const title = row !== undefined ? rowTitle(row, self.id, nameOf) : id.kind === "side" ? sideTitle(open.title) : id.kind === "pair" ? conversationWith(withName) : (open.title ?? "Thread");
	const from = row === undefined ? "" : openerWords(row, teammate.id, nameOf);
	// What the thread is, under the band: a run is a command when its roster row says so, or once it has ended its own line, and the teammate left it running.
	const ownerEntry = roster.find((one) => one.persona.id === self.id);
	const listedRun = id.kind === "run" ? ownerEntry?.subagents?.find((run) => run.runId === id.key) : undefined;
	const runKind = id.kind === "run" ? (listedRun?.kind ?? runLink(events)?.runKind) : undefined;
	const kind = threadFamily(id.kind, opener?.name, runKind);
	// The link is the thread's own line in the conversation that holds it; here the thread is the page.
	// Taken from an inbox, the item's words that seeded it stand over the thread as its message, not as a line in it.
	const lines = useMemo(
		() => events.filter((event) => event.kind !== "link" && !(fromInbox && event.kind === "delivery" && event.cause.kind === "handoff")),
		[events, fromInbox],
	);
	const seeded = fromInbox ? events.find((event): event is Extract<typeof event, { kind: "delivery" }> => event.kind === "delivery" && event.cause.kind === "handoff") : undefined;
	// A pair draws the asides its two teammates left each other: each teammate's are read from what it was left.
	const leftSelf = useAsides(id.kind === "pair" ? self.id : undefined, ownerEntry ?? null);
	const leftOther = useAsides(id.kind === "pair" ? other : undefined, roster.find((one) => one.persona.id === other) ?? null);
	const pairAsides = useMemo(() => [...(leftSelf ?? []), ...(leftOther ?? [])], [leftSelf, leftOther]);
	const workingIds = id.kind === "pair" ? roster.flatMap((one) => (one.sides ?? []).filter((side) => side.working).map((side) => side.sideId)).join(" ") : "";
	const workingSides = useMemo(() => (workingIds === "" ? [] : workingIds.split(" ")), [workingIds]);
	const [refused, setRefused] = useState<string | null>(null);
	const root = useRef<HTMLElement>(null);
	// The composer is where this page is for; a closed one has Continue.
	useFocusOnOpen(root, "textarea, [data-autofocus]");

	// A pair is read where it is open: the other side's lines are then seen.
	const wire = deskWire();
	useEffect(() => {
		if (id.kind !== "pair") return;
		const eventIds = events.filter((event) => event.kind === "user" || event.kind === "agent").map((event) => event.id);
		if (eventIds.length > 0) void wire.command("peers.mark_read", { key: id.key, eventIds });
	}, [id.kind, id.key, events, wire]);

	const refuse = (error: unknown) => setRefused(error instanceof Error ? error.message : String(error));
	// A refused message goes back to this thread's field, even when the person has gone elsewhere before the refusal came.
	const conv = conversationKey(`${id.kind}:${id.key}`);
	const [refill, setRefill] = useState<Refill | null>(null);
	const threadSends = useSends(conv);
	useReturned(conv, (back) => setRefill({ text: back.text, attachments: back.attachments, nonce: back.nonce, merge: true }));
	const send = (text: string, attachments: Attachment[]) => {
		setRefused(null);
		sends.send(conv, { text, attachments }, () => carry(attachments, undefined, wire).then((carried) => prompt(text, carried)));
	};
	// End thread: closes it, and a handoff into it with it, as the person's decision.
	const end = () => {
		setRefused(null);
		void close().then(onChanged, refuse);
	};
	const resumeIt = () => {
		setRefused(null);
		void resume().then(onChanged, refuse);
	};
	// The page's one status mark, on the heading over its work: blocked on the person before all else.
	const status: Status | undefined =
		row?.end === "failed" ? "failed" : closed ? "stopped" : row?.waiting === true || waitsOnPerson(lines) ? "blocked" : turning ? "live" : undefined;
	// A work thread the person is in can be called, from its composer's call key, as the conversation is.
	const callable = id.kind === "side" && !closed && sender === undefined;
	// What a handoff asks the person, the oldest first: the one thing they say in it.
	const asked = opener === undefined ? undefined : lines.find((event): event is Extract<typeof event, { kind: "human_action" }> => event.kind === "human_action" && event.status === "pending");

	// A pair, a command and a subagent are watched, not spoken in: each is its own pane.
	if (id.kind === "pair") {
		const them = other ?? "";
		return (
			<PairPane
				threadKey={id.key}
				self={{ id: self.id, name: self.name, hash: self.avatarHash }}
				other={{ id: them, name: row?.withName ?? withName, hash: people.get(them)?.hash }}
				row={row}
				events={lines}
				asides={pairAsides}
				workingSides={workingSides}
				people={people}
				handoff={open.handoff}
				onBack={onBack}
			/>
		);
	}
	if (id.kind === "run" && runKind === "shell") {
		return <CommandPane personaId={self.id} runId={id.key} owner={self.name} cwd={ownerEntry?.persona.cwd} run={listedRun} events={events} onStop={cancel} onBack={onBack} />;
	}
	if (id.kind === "run") {
		return <RunPane open={open} row={row} run={listedRun} teammate={self} events={events} streaming={streaming} onStop={cancel} onBack={onBack} />;
	}

	return (
		<section ref={root} className="dock-page" aria-label={`Thread with ${self.name}: ${title}`}>
			<ThreadBand title={title} kind={kind} state={turning ? "working" : state} standing={turning ? "Working" : closed ? "Ended" : row?.waiting === true ? "Needs you" : parked ? "Parked" : "Open"} onBack={onBack}>
				{powers.resume && (
					<button type="button" className="control btn-quiet px-2 text-sm" data-autofocus title="Resume this thread" onClick={resumeIt}>
						Continue
					</button>
				)}
				{powers.loopIn && <LoopIn thread={id} owner={self.id} roster={roster} people={people} onRefused={refuse} />}
				{powers.close && (
					<button type="button" className="control btn-quiet px-2 text-sm" data-danger title="End this thread" onClick={end}>
						End thread
					</button>
				)}
				{powers.stop && turning && (
					<button type="button" className="control btn-quiet px-2 text-sm" title="Stop this turn" onClick={() => void cancel().catch(refuse)}>
						Stop
					</button>
				)}
			</ThreadBand>
			<PaneHead
				line={
					<StateLine
						word={turning ? "Working now" : closed ? "Ended" : parked ? "Parked" : row?.waiting === true ? "Needs you" : "Open"}
						time={row !== undefined ? clockWords(row.updatedAt) : undefined}
						you={!turning && !closed && row?.waiting === true}
					/>
				}
				facts={
					opener !== undefined
						? [
								["From", opener.name],
								["To", self.name],
								["Answers", row?.handoffEnded === true ? "the handoff has ended" : `go back to ${opener.name}`],
							]
						: [
								// Picked up from an inbox, its sender is named on the Message's rule: the thread is with its teammate.
								["With", from === "" || fromInbox ? self.name : from],
								["Started", row !== undefined ? clockWords(row.startedAt) : undefined],
							]
				}
			/>
			<div className="relative flex min-h-0 flex-1 flex-col">
				{/* A thread a teammate handed over opens on its brief and the work as it happens, in one press. */}
				{sender !== undefined ? (
					<HandoffPane
						thread={id}
						events={lines}
						streaming={streaming}
						live={turning}
						status={status}
						receiver={{ id: self.id, name: self.name, hash: self.avatarHash }}
						sender={sender}
						people={people}
						brief={seeded}
						onOpenBrief={inboxItem === undefined ? undefined : () => onOpenInboxItem(inboxItem)}
					/>
				) : (
					<>
						<SectionRule title="Conversation" status={status} />
						<Transcript
							key={`${id.kind}:${id.key}`}
							personaId={self.id}
							thread={id}
							name={self.name}
							avatarHash={self.avatarHash}
							people={people}
							events={lines}
							streaming={streaming}
							live={turning}
							focus={null}
							more={more}
							onEarlier={earlier}
							onOpenThread={onOpen}
							onOpenInboxItem={onOpenInboxItem}
						/>
					</>
				)}
			</div>
			{(refused ?? said ?? threadSends.notice) !== null && <p className="dock-note selectable" style={{ color: "var(--warn)" }}>{refused ?? said ?? threadSends.notice}</p>}
			{opener !== undefined && asked !== undefined ? (
				<AnswerField thread={id} name={self.name} actionId={asked.actionId} onRefused={refuse} />
			) : powers.say ? (
				<>
					{parked && (
						<p className="dock-note selectable">
							Parked: no agent is running. Saying something here picks it back up where it left off.
						</p>
					)}
					<Composer
						embedded
						personaId={`${id.kind}:${id.key}`}
						name={self.name}
						state={workingState(turning)}
						{...(refill !== null ? { refill } : {})}
						replyQuote={null}
						onSend={send}
						onCancel={() => void interrupt().catch(refuse)}
						{...(callable ? { onCall: () => void startCall(undefined, { personaId: self.id, name: self.name, thread: id }).catch(refuse) } : {})}
						onClearReply={() => undefined}
					/>
				</>
			) : (
				closed && row?.outcome !== undefined && row.outcome !== "" && <p className="dock-note selectable">{row.outcome}</p>
			)}
		</section>
	);
}

/** The one thing the person says in a handoff: the answer to what it asked them, written on its card. */
function AnswerField({ thread, name, actionId, onRefused }: { thread: ThreadId; name: string; actionId: string; onRefused(error: unknown): void }) {
	const [note, setNote] = useState("");
	const [sending, setSending] = useState(false);
	const send = () => {
		const said = note.trim();
		if (said === "" || sending) return;
		setSending(true);
		void answerCard(thread, { kind: "human", actionId, status: "done", note: said }).catch((error: unknown) => {
			setSending(false);
			onRefused(error);
		});
	};
	return (
		<div className="handoff-answer">
			<p className="text-xs text-ink-3">Your answer goes to {name} and carries the work on. You can keep talking here after.</p>
			<input
				className="field w-full"
				aria-label={`Answer ${name}`}
				placeholder={`Answer ${name}…`}
				autoComplete="off"
				disabled={sending}
				value={note}
				onChange={(change) => setNote(change.target.value)}
				onKeyDown={(key) => {
					if (key.key !== "Enter") return;
					key.preventDefault();
					send();
				}}
			/>
		</div>
	);
}
