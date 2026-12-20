import { type RefObject, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import type { RunningSubagent, ScheduleEntry, ThreadSummary } from "../generated/contract";
import { asideTime, useAsides } from "../asides";
import { excerptText } from "../excerpt";
import { usePersonName } from "../room";
import { ChevronDownIcon, ChevronRightIcon } from "../icons";
import { type ListFilter, type ListItem, type Span, filterOf, filtered, grouped, listItems, markOf, rememberFilter, searched, spans, uncounted, watchFilters } from "../threadList";
import { MenuButton, onTablistKey } from "../ui/Menu";
import { Scroll } from "../ui/Scroll";
import { SegmentPill } from "../ui/Segmented";
import { wire, type RosterEntry } from "../wire";
import { NeedsYouRow } from "./NeedsYouRow";
import { SectionRule, SpineHead } from "./thread/Spine";
import type { ThreadRef } from "./Transcript";

/** What is always one press away over the list, in their order. */
const CHIPS: { filter: ListFilter; word: string }[] = [
	{ filter: "active", word: "Active" },
	{ filter: "all", word: "All" },
	{ filter: "needs", word: "Needs you" },
	{ filter: "live", word: "Live" },
];

/** The kinds, under one key so the chips stay one row at the pane's width. */
const KINDS: { filter: ListFilter; word: string }[] = [
	{ filter: "threads", word: "Threads" },
	{ filter: "subagents", word: "Helpers" },
	{ filter: "jobs", word: "Jobs" },
	{ filter: "calls", word: "Calls" },
	{ filter: "pairs", word: "Conversations" },
	{ filter: "teammates", word: "From teammates" },
];

const SPANS: { span: Span; word: string }[] = [
	{ span: "all", word: "All" },
	{ span: "live", word: "Live" },
	{ span: "ended", word: "Ended" },
];

/**
 * The teammate's Threads list (docs/design/threads-list.html, idea A): its
 * threads, jobs and notes as rows of one shape, narrowed by the chips over
 * it, in the groups Needs you, Live, New, Recent and Earlier. It opens on the
 * chip last pressed for the teammate, Active at first, where what is older
 * than a day, routine, or a note already read folds into one row that opens
 * in place. A kind's chip has a Live / Ended switch. Search reads every row,
 * the folded ones too. A row opens its thread in the pane; a note opens the
 * thread it came from. Shown with notes in it, the list marks the teammate's notes read for
 * the person (`aside.seen`), which is not the teammate hearing them; what was
 * unread when it opened reads as unread until it closes.
 */
export function ThreadList({
	entry,
	rows,
	jobs,
	runs,
	loaded,
	nameOf,
	opened,
	inboxWork,
	onOpen,
}: {
	entry: RosterEntry | null;
	/** The teammate's threads as listed, each running or not as the roster says. */
	rows: ThreadSummary[];
	jobs: ScheduleEntry[];
	/** The teammate's runs going now, as the roster says: what each did last. */
	runs: readonly RunningSubagent[];
	loaded: boolean;
	nameOf(personaId: string): string | undefined;
	/** The row a thread was last opened from. */
	opened: RefObject<string | null>;
	/** Work threads taking an inbox item started, by key: listed as work threads, not handoffs. */
	inboxWork?: ReadonlyMap<string, string> | undefined;
	onOpen(open: ThreadRef): void;
}) {
	const root = useRef<HTMLDivElement>(null);
	const personaId = entry?.persona.id;
	const asides = useAsides(personaId, entry);
	const personName = usePersonName();
	const filter = useSyncExternalStore(watchFilters, () => (personaId === undefined ? "active" : filterOf(personaId)));
	const now = useNow(jobs.some((job) => job.endedAt === undefined) ? 1_000 : 30_000);

	/* What was unread when the list opened, so marking it read does not move it. */
	const fresh = useRef(new Set<string>());
	for (const aside of asides ?? []) if (aside.seen === undefined) fresh.current.add(aside.id);
	const showsNotes = filter === "active" || filter === "all" || filter === "teammates";
	const anyUnseen = (asides ?? []).some((aside) => aside.seen === undefined);
	useEffect(() => {
		if (personaId !== undefined && showsNotes && anyUnseen) void wire.command("aside.seen", { personaId }).catch(() => undefined);
	}, [personaId, showsNotes, anyUnseen]);

	const items = useMemo(() => {
		const read = (asides ?? []).map((aside) => {
			if (!fresh.current.has(aside.id)) return aside;
			const { seen: _seen, ...unread } = aside;
			return unread;
		});
		return listItems({ rows, runs, jobs, asides: read, listedFor: personaId ?? "", nameOf, personName, now, inboxWork });
	}, [rows, runs, jobs, asides, personaId, nameOf, personName, now, inboxWork]);
	const [query, setQuery] = useState("");
	const [span, setSpan] = useState<Span>("all");
	/* Earlier and routine, opened in place; a chip pressed folds it again, and its switch starts at All. */
	const [unfolded, setUnfolded] = useState(false);
	const [shownFor, setShownFor] = useState(filter);
	if (shownFor !== filter) {
		setShownFor(filter);
		setUnfolded(false);
		setSpan("all");
	}
	// Searching from Active reads everything, the folded rows too; a narrower chip, what it shows.
	const searching = query.trim() !== "";
	const active = filter === "active" && !searching;
	const shown = searched(filtered(searching ? items : uncounted(items), filter === "active" ? "all" : filter, span), query);
	const groups = grouped(shown, now, active);
	const counts = { needs: filtered(items, "needs").length, live: filtered(items, "live").length };

	// Opening the list puts focus in it: back from a thread, on the row it was opened from, else on the chip pressed.
	const ready = loaded && asides !== undefined;
	const focused = useRef(false);
	useEffect(() => {
		if (focused.current || !ready) return;
		focused.current = true;
		// Back to a row that was folded away, the fold is open.
		if (groups.earlier.some((item) => item.id === opened.current)) setUnfolded(true);
		const dock = root.current?.closest(".dock");
		(dock?.querySelector<HTMLElement>("[data-restore]") ?? dock?.querySelector<HTMLElement>(".list-chips [aria-pressed=true]"))?.focus();
	}, [ready, groups.earlier, opened]);

	const row = (item: ListItem) =>
		item.waiting && item.thread !== undefined ? (
			<NeedsYouRow
				key={item.id}
				item={item}
				ownerName={(item.owner === undefined ? undefined : nameOf(item.owner)) ?? entry?.persona.name ?? ""}
				row={(line) => <Row item={item} line={line} now={now} opened={opened} onOpen={onOpen} />}
				onOpen={(open) => {
					opened.current = item.id;
					onOpen(open);
				}}
			/>
		) : (
			<Row key={item.id} item={item} now={now} opened={opened} onOpen={onOpen} />
		);

	if (entry === null) return <p className="px-4 py-3 text-sm text-ink-3">Pick a teammate to see their threads.</p>;
	return (
		<>
			<SpineHead className="spine-head-list">
				<div className="list-search">
					<input
						type="search"
						className="field"
						placeholder="Search threads and asides"
						aria-label="Search threads and asides"
						autoComplete="off"
						spellCheck={false}
						value={query}
						onChange={(change) => setQuery(change.target.value)}
						onKeyDown={(key) => {
							if (key.key === "Escape") setQuery("");
						}}
					/>
				</div>
				<fieldset className="list-chips chips" aria-label="Show">
					{CHIPS.map((chip) => {
						const count = chip.filter === "needs" ? counts.needs : chip.filter === "live" ? counts.live : undefined;
						return (
							<button
								key={chip.filter}
								type="button"
								className="control btn-quiet btn-sm"
								aria-pressed={filter === chip.filter}
								data-tone={chip.filter === "needs" && counts.needs > 0 ? "warn" : undefined}
								onClick={() => rememberFilter(entry.persona.id, chip.filter)}
							>
								{chip.word}
								{count !== undefined && count > 0 && <span className="list-count">{count}</span>}
							</button>
						);
					})}
					<MenuButton
						className="control btn-quiet btn-sm"
						label="Filter by kind"
						title="Filter by kind"
						align="start"
						pressed={KINDS.some((kind) => kind.filter === filter)}
						entries={KINDS.map((kind) => ({ kind: "item", id: kind.filter, text: kind.word, checked: filter === kind.filter, onSelect: () => rememberFilter(entry.persona.id, kind.filter) }))}
					>
						{KINDS.find((kind) => kind.filter === filter)?.word ?? "Kind"}
						<ChevronDownIcon />
					</MenuButton>
				</fieldset>
				{spans(filter) && (
					<div className="list-span">
						<div className="segmented" role="tablist" aria-label="Live or ended" onKeyDown={onTablistKey}>
							<SegmentPill />
							{SPANS.map((one) => (
								<button key={one.span} type="button" role="tab" className="segment" aria-selected={span === one.span} onClick={() => setSpan(one.span)}>
									{one.word}
								</button>
							))}
						</div>
					</div>
				)}
			</SpineHead>
			<Scroll>
				<div ref={root} className="spine-body">
					{!ready ? null : items.length === 0 ? (
						<p className="spine-empty">No threads with {entry.persona.name} yet</p>
					) : shown.length === 0 ? (
						<p className="spine-empty">{searching ? "No matches" : "Nothing here"}</p>
					) : (
						<>
							<Group title="Needs you" count={groups.needs.length} />
							{groups.needs.map(row)}
							<Group title="Live" count={groups.live.length} />
							{groups.live.map(row)}
							<Group title="New" items={groups.fresh} />
							{groups.fresh.map(row)}
							<Group title="Recent" items={groups.recent} />
							{groups.recent.map(row)}
							{active && groups.earlier.length > 0 ? (
								<>
									<button type="button" className="list-fold" aria-expanded={unfolded} onClick={() => setUnfolded((was) => !was)}>
										<span className="min-w-0 flex-1">
											Earlier and routine<span className="list-count"> · {groups.earlier.length}</span>
										</span>
										{unfolded ? <ChevronDownIcon /> : <ChevronRightIcon />}
									</button>
									{unfolded && groups.earlier.map(row)}
								</>
							) : (
								<>
									<Group title="Earlier" items={groups.earlier} />
									{groups.earlier.map(row)}
								</>
							)}
						</>
					)}
				</div>
			</Scroll>
		</>
	);
}

/**
 * A group's heading, when it has rows. It carries no count: how many wait
 * and how many run are on the chips above, and a number is said once.
 */
function Group({ title, count, items }: { title: string; count?: number; items?: ListItem[] }) {
	if ((count ?? items?.length ?? 0) === 0) return null;
	return <SectionRule level={3} className="list-group" title={title} />;
}

/** A row: the kind's mark, the title over its one line, and the time, with the beat while it runs. */
function Row({
	item,
	line = item.line,
	now,
	opened,
	onOpen,
}: {
	item: ListItem;
	/** The line in place of the item's own: a waiting card's question. */
	line?: string | undefined;
	now: number;
	opened: RefObject<string | null>;
	onOpen(open: ThreadRef): void;
}) {
	const mark = markOf(item.kind);
	const body = (
		<>
			<span className="list-mark" title={mark.word} aria-hidden="true">
				{mark.glyph}
			</span>
			<span className="min-w-0 flex-1">
				{/* The time on the title's line, so the line under it runs the row's width. */}
				<span className="list-title">
					<span className="list-title-text">{item.title}</span>
					{item.notes > 0 && (
						<span className="list-notes" title={`${item.notes} ${item.notes === 1 ? "aside" : "asides"}`}>
							✎ {item.notes}
						</span>
					)}
					<span className="list-when">
						{asideTime(item.at, now)}
						{item.live && <span aria-hidden="true" className="dock-dot beat" data-state="running" />}
					</span>
				</span>
				<span className="list-line">
					{line === undefined ? line : preview(line)}
					{item.kind === "note" && item.open !== undefined && " ›"}
				</span>
			</span>
		</>
	);
	const label = `${mark.word}: ${item.title}, ${line}`;
	const state = item.waiting ? "waiting" : item.live ? "live" : item.ended ? "ended" : undefined;
	const open = item.open;
	if (open === undefined) {
		return (
			<div className="list-row" data-thread={item.id} data-kind={item.kind} data-level={item.level}>
				{body}
			</div>
		);
	}
	return (
		<button
			type="button"
			className="list-row"
			data-thread={item.id}
			data-kind={item.kind}
			data-state={state}
			data-level={item.level}
			data-restore={opened.current === item.id || undefined}
			aria-label={label}
			onClick={() => {
				opened.current = item.id;
				onOpen(open);
			}}
		>
			{body}
		</button>
	);
}

/** A row's line as one sentence of plain words: its markdown resolved and list marks gone, even where they fell mid-line. */
const preview = (line: string): string =>
	excerptText(line)
		.replace(/(^|[:.;!?])\s*(?:[-*+•]|\d+[.)])\s+/g, (_, before: string) => (before === "" ? "" : `${before} `))
		.trim();

/** The clock the list's times and countdowns read, ticking every `every` ms. */
function useNow(every: number): number {
	const [now, setNow] = useState(() => Date.now());
	useEffect(() => {
		const tick = window.setInterval(() => setNow(Date.now()), every);
		return () => window.clearInterval(tick);
	}, [every]);
	return now;
}
