import { type KeyboardEvent, type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import type { ChapterSummary, ConfigChoice, ScheduledJob, ThreadId, ThreadSearchHit } from "../generated/contract";
import { awaitingSubagents, isWorking } from "../activity";
import { asideTime } from "../asides";
import { usePeople } from "../avatars";
import { withTurns } from "../dock";
import { useInbox, useInboxWork } from "../inbox";
import { type MenuPage, useFocusReturn } from "../menu";
import { MENU_ID } from "./MenuPane";
import { refreshRoomRead, useRoomRead } from "../roomReads";
import { type SharedFile, type SharedLink, sharedIn } from "../sharedFiles";
import { sizeText } from "../sizes";
import { dmOf, useThread } from "../tape";
import { nameIn, useJobs, useThreadRows } from "../threadRows";
import { FileIcon } from "../icons";
import { openLink } from "../native";
import { Band } from "../ui/Band";
import { onTablistKey } from "../ui/Menu";
import { PageBack } from "../ui/PaneClose";
import { Scroll } from "../ui/Scroll";
import { wire, type RosterEntry } from "../wire";
import { Favicon } from "./Favicon";
import { InboxList } from "./InboxPane";
import { type FollowUp, InboxTopicPane } from "./InboxTopic";
import { AgentsPage, OtherAgentsPage } from "./AgentSwitcher";
import { ModelPage } from "./ModelPicker";
import { asksOnceLine, footingOf, pausedSenders, useSenderName } from "./teammate/Always";
import { useModelChoices } from "./Pickers";
import { Contents, DEBOUNCE_MS, eventOf, HitRow } from "./Search";
import { openWayOf, SentOpened } from "./SentFile";
import { SpineHead } from "./thread/Spine";
import { type SettingsReturn, Teammate } from "./Teammate";
import { SECTION_TITLES, SettingsPage } from "./teammate/Pages";
import { ThreadList } from "./ThreadList";
import type { ThreadRef } from "./Transcript";
import { WorkPage } from "./Work";

/**
 * A page of the conversation's menu, in the menu's place at its width, with
 * a screen's header and Back (owner's answers 4, 5 and 7, 2026-11-29): the
 * agents and the agent in use, the teammate's Settings, a turn's path and steps, All
 * threads, the teammate's inbox, Search in its conversation, and the
 * conversation's Files and links. A thread any of them opens takes the
 * conversation's place (`onOpenThread`), a line of the conversation is
 * shown in it the same way, and the page stays.
 */
export function MenuPageView({
	page,
	entry,
	roster,
	jobs,
	models,
	onPage,
	onBack,
	onSaid,
	onProviders,
	onOpenThread,
	onOpenTeammateThread,
	onFollowUp,
	onGoToCard,
	onAskLoop,
	onDeleted,
}: {
	page: MenuPage;
	entry: RosterEntry;
	roster: RosterEntry[];
	jobs: ScheduledJob[];
	models: ConfigChoice[];
	/** Opens another page, Back on it coming here. */
	onPage(next: MenuPage): void;
	/** Back: the page this one came from, or the menu. */
	onBack(): void;
	onSaid(said: string | null): void;
	onProviders(): void;
	/** A thread in the conversation's place. */
	onOpenThread(open: ThreadRef): void;
	/** Another teammate's thread, in the place of that teammate's conversation. */
	onOpenTeammateThread(personaId: string, open: ThreadRef): void;
	onFollowUp(followUp: FollowUp): void;
	onGoToCard(to: string): void;
	onAskLoop(text: string): void;
	onDeleted(): void;
}) {
	const { persona, session } = entry;
	const people = usePeople(roster);
	// Back lands on the menu's first row, the row a page opened from having gone with the menu's root.
	useFocusReturn(() => document.getElementById(MENU_ID)?.querySelector<HTMLElement>("button, [href], [tabindex]:not([tabindex='-1'])"));
	// The page shown before this one, for Settings' first page to put the focus back on the row it came back from.
	const shown = useRef<MenuPage | null>(null);
	const cameFrom = useRef<MenuPage | null>(null);
	if (shown.current !== page) {
		cameFrom.current = shown.current;
		shown.current = page;
	}
	switch (page.kind) {
		case "agents":
			return (
				<Frame key={page.others === true ? "others" : "agents"} title={page.others === true ? "Other agents" : "Agents"} label={page.others === true ? "Other agents" : `${persona.name}'s agents`} to={page.others === true ? "Agents" : "the agent"} onBack={onBack}>
					{page.others === true ? (
						<OtherAgentsPage entry={entry} models={models} onSaid={onSaid} onOpenAgent={() => onPage({ kind: "model" })} onProviders={onProviders} />
					) : (
						<AgentsPage entry={entry} models={models} onSaid={onSaid} onOpenAgent={() => onPage({ kind: "model" })} onOthers={() => onPage({ kind: "agents", others: true })} onProviders={onProviders} />
					)}
				</Frame>
			);
		case "model":
			return <ModelPageFor entry={entry} roster={roster} models={models} onBack={onBack} onAgents={() => onPage({ kind: "agents" })} onSaid={onSaid} onProviders={onProviders} />;
		case "settings":
			// A page under Settings goes back to its first page, which puts the focus back on the row that opened it.
			if (page.section !== undefined)
				return (
					<Frame key={page.section} title={SECTION_TITLES[page.section]} label={`${persona.name}'s ${SECTION_TITLES[page.section].toLowerCase()}`} to="Settings" settings onBack={onBack}>
						<SettingsPage
							key={`settings-${persona.id}`}
							section={page.section}
							persona={persona}
							session={session}
							jobs={jobs}
							roster={roster}
							onOpenInboxItem={(item) => onPage({ kind: "inbox", item, from: page })}
							onAskLoop={onAskLoop}
							onShowCollaboration={() => onPage({ kind: "settings", collaboration: true })}
						/>
					</Frame>
				);
			return (
				<Frame key="settings" title="Settings" label={`${persona.name}'s settings`} settings onBack={onBack}>
					<Teammate
						key={`settings-${persona.id}`}
						persona={persona}
						session={session}
						jobs={jobs}
						roster={roster}
						returnTo={settingsReturn(cameFrom.current)}
						showCollaboration={page.collaboration === true}
						onSection={(section) => onPage({ kind: "settings", section })}
						onOpenInbox={() => onPage({ kind: "inbox", from: { kind: "settings" } })}
						onDeleted={onDeleted}
					/>
				</Frame>
			);
		case "path":
			return (
				<section className="menu-page" aria-label="Work">
					<WorkPage
						key={`${page.blockId ?? "now"}:${page.stepId ?? ""}`}
						personaId={page.personaId}
						blockId={page.blockId}
						stepId={page.stepId}
						name={persona.name}
						live={isWorking(session)}
						resting={awaitingSubagents(session)}
						people={people}
						onOpenThread={onOpenThread}
						onOpenItem={(item) => onPage({ kind: "inbox", item, from: page })}
						onBack={onBack}
					/>
				</section>
			);
		case "threads":
			return (
				<Frame title="All threads" label={`${persona.name}'s threads`} onBack={onBack}>
					<AllThreads entry={entry} roster={roster} onOpen={onOpenThread} />
				</Frame>
			);
		case "search":
			return (
				<Frame title="Search" label={`Search ${persona.name}`} onBack={onBack}>
					<SearchPage page={page} entry={entry} onPage={onPage} onBack={onBack} onOpenThread={onOpenThread} />
				</Frame>
			);
		case "files":
			return (
				<Frame title="Files and links" label={`${persona.name}'s files and links`} onBack={onBack}>
					<FilesPage page={page} entry={entry} onPage={onPage} onOpenThread={onOpenThread} onSaid={onSaid} />
				</Frame>
			);
		case "inbox":
			return <InboxPage page={page} entry={entry} roster={roster} onPage={onPage} onBack={onBack} onOpenThread={onOpenThread} onOpenTeammateThread={onOpenTeammateThread} onFollowUp={onFollowUp} onGoToCard={onGoToCard} />;
	}
}

/**
 * A page's header: Back with the page's title, then the page. The menu's
 * key stands over its right end (MenuKey). Back goes to the menu, or to the
 * page this one is under (`to`). Settings and its pages are drawn in flat
 * rows (`settings`, index.css `.settings-page`), and a page under it takes
 * the focus on its Back as it opens, the row that opened it being gone.
 */
function Frame({ title, label, to, settings = false, onBack, children }: { title: string; label: string; to?: string; settings?: boolean; onBack(): void; children: ReactNode }) {
	const frame = useRef<HTMLElement>(null);
	// biome-ignore lint/correctness/useExhaustiveDependencies: only a page under another, as it opens.
	useEffect(() => {
		if (to === undefined) return;
		if (document.activeElement === null || document.activeElement === document.body) frame.current?.querySelector<HTMLElement>(".menu-back")?.focus({ preventScroll: true });
	}, []);
	return (
		<section ref={frame} className={settings ? "menu-page settings-page" : "menu-page"} aria-label={label}>
			<Band>
				<PageBack onBack={onBack} title={title} {...(to !== undefined ? { to } : {})} />
			</Band>
			{children}
		</section>
	);
}

/** The row on Settings' first page that the page before it was opened from: one of its pages, or its inbox. */
function settingsReturn(before: MenuPage | null): SettingsReturn | undefined {
	if (before?.kind === "settings") return before.section;
	if (before?.kind === "inbox" && before.from?.kind === "settings" && before.from.section === undefined) return "inbox";
	return undefined;
}

/** The Model page: what the band's pill held, read fresh as it opens. */
function ModelPageFor({
	entry,
	roster,
	models,
	onBack,
	onAgents,
	onSaid,
	onProviders,
}: {
	entry: RosterEntry;
	roster: RosterEntry[];
	models: ConfigChoice[];
	onBack(): void;
	onAgents(): void;
	onSaid(said: string | null): void;
	onProviders(): void;
}) {
	const { choices, extra } = useModelChoices({ entry, models, onSaid, onAddAccount: onProviders });
	const personaId = entry.persona.id;
	// Moved to another agent here, the senders whose Always does not cover it
	// are named once: they ask before handing it work there.
	const [openedOn] = useState(() => footingOf(entry.persona));
	const backends = useRoomRead("backends.list");
	const footing = footingOf(entry.persona);
	const nameOf = useSenderName(roster);
	const agent = entry.persona.backendId === "hotline" ? "Hotline Agent" : (backends?.find((one) => one.id === footing)?.name ?? footing);
	const asks =
		footing === openedOn
			? null
			: asksOnceLine(
					pausedSenders(entry.always).map(nameOf),
					`On ${agent}`,
					entry.persona.name,
				);
	// The agents' lists fill in later; the plan named beside the agent is read again when a few minutes old.
	useEffect(() => {
		refreshRoomRead("backends.list");
		void wire.command("plan.refresh", { personaId }).catch(() => {});
	}, [personaId]);
	return (
		<ModelPage
			{...choices}
			extra={extra}
			// Under the state line, where the page lands: at the list's foot it was sixteen models below the fold.
			notice={asks !== null && <p className="group-hint">{asks}</p>}
			onBack={onBack}
			onAgents={onAgents}
		/>
	);
}

/** Every thread of the teammate, its filters and search: what the menu's tree leaves out. */
function AllThreads({ entry, roster, onOpen }: { entry: RosterEntry; roster: RosterEntry[]; onOpen(open: ThreadRef): void }) {
	const { rows: listed, list } = useThreadRows(entry);
	const listedFor = entry.persona.id;
	const rows = useMemo(() => withTurns(listed, roster, listedFor), [listed, roster, listedFor]);
	const jobs = useJobs(listedFor);
	const inboxWork = useInboxWork(listedFor);
	/* The row a thread was opened from, so the list comes back to it. */
	const opened = useRef<string | null>(null);
	return (
		<ThreadList
			key={listedFor}
			entry={entry}
			rows={rows}
			jobs={jobs}
			runs={entry.subagents ?? []}
			loaded={list !== undefined}
			nameOf={(personaId) => nameIn(roster, rows, personaId)}
			opened={opened}
			inboxWork={inboxWork}
			onOpen={onOpen}
		/>
	);
}

/** The teammate's inbox, on a tab or searched, or the topic one item is in. */
function InboxPage({
	page,
	entry,
	roster,
	onPage,
	onBack,
	onOpenThread,
	onOpenTeammateThread,
	onFollowUp,
	onGoToCard,
}: {
	page: Extract<MenuPage, { kind: "inbox" }>;
	entry: RosterEntry;
	roster: RosterEntry[];
	onPage(next: MenuPage): void;
	onBack(): void;
	onOpenThread(open: ThreadRef): void;
	onOpenTeammateThread(personaId: string, open: ThreadRef): void;
	onFollowUp(followUp: FollowUp): void;
	onGoToCard(to: string): void;
}) {
	const personaId = entry.persona.id;
	const people = usePeople(roster);
	const view = useInbox(personaId);
	const { rows } = useThreadRows(entry);
	const workingIds = (entry.sides ?? []).filter((side) => side.working).map((side) => side.sideId).join(" ");
	const working = useMemo(() => new Set(workingIds === "" ? [] : workingIds.split(" ")), [workingIds]);
	/* The work thread an item started is its receiver's: in this conversation's place when it is this teammate's, else in its receiver's. */
	const openWork = (owner: string, thread: ThreadId, title: string) => {
		if (owner === personaId || rows.some((one) => one.thread.kind === thread.kind && one.thread.key === thread.key)) onOpenThread({ thread, title });
		else onOpenTeammateThread(owner, { thread, title });
	};
	if (page.item !== undefined)
		return (
			<section className="menu-page" aria-label="Message">
				<InboxTopicPane key={page.item} itemId={page.item} view={view} people={people} working={working} onBack={onBack} onOpenThread={openWork} onFollowUp={onFollowUp} onGoToCard={onGoToCard} />
			</section>
		);
	const list = { kind: "inbox" as const, ...(page.tab !== undefined ? { tab: page.tab } : {}), ...(page.query !== undefined ? { query: page.query } : {}), ...(page.from !== undefined ? { from: page.from } : {}) };
	return (
		<section className="menu-page" aria-label={`${entry.persona.name}'s inbox`}>
			<InboxList
				name={entry.persona.name}
				view={view}
				tab={page.tab ?? "open"}
				query={page.query ?? ""}
				people={people}
				working={working}
				onTab={(tab) => onPage({ ...list, tab })}
				onQuery={(query) => onPage({ ...list, query })}
				onOpenItem={(item) => onPage({ kind: "inbox", item, from: list })}
				onBack={onBack}
			/>
		</section>
	);
}

/** A line of the teammate's conversation, shown in it: the conversation in its place, at the line. */
const lineOf = (entry: RosterEntry, eventId: string): ThreadRef => ({ thread: dmOf(entry.persona.id), title: entry.persona.name, eventId });

/**
 * Search in this teammate's conversation (the phone's Search, the window's
 * own index): the field takes the caret as the page opens; what matches is
 * listed as the team's search lists it, in the order the index ranks it,
 * and a pick shows the line in the conversation. With nothing typed it
 * lists the conversation's chapters, when it has any. Arrows walk the list
 * and Enter takes one; Escape clears what is typed, then steps back to the
 * menu.
 */
function SearchPage({
	page,
	entry,
	onPage,
	onBack,
	onOpenThread,
}: {
	page: Extract<MenuPage, { kind: "search" }>;
	entry: RosterEntry;
	onPage(next: MenuPage): void;
	onBack(): void;
	onOpenThread(open: ThreadRef): void;
}) {
	const personaId = entry.persona.id;
	const query = page.query ?? "";
	const needle = query.trim();
	const [hits, setHits] = useState<ThreadSearchHit[] | null>(null);
	const [truncated, setTruncated] = useState(false);
	const [refused, setRefused] = useState<string | null>(null);
	const [chapters, setChapters] = useState<ChapterSummary[] | null>(null);
	const [active, setActive] = useState(-1);
	const field = useRef<HTMLInputElement>(null);
	// At once, not a frame later: the first key typed after the press lands in it.
	useEffect(() => field.current?.focus({ preventScroll: true }), []);
	useEffect(() => {
		let gone = false;
		wire.command("chapter.list", { personaId }).then(
			(listed) => {
				if (!gone) setChapters(listed);
			},
			() => {
				if (!gone) setChapters([]);
			},
		);
		return () => {
			gone = true;
		};
	}, [personaId]);
	useEffect(() => {
		setHits(null);
		setRefused(null);
		setTruncated(false);
		setActive(-1);
		if (needle === "") return;
		let gone = false;
		const timer = window.setTimeout(() => {
			wire.command("search.thread", { personaId, query: needle }).then(
				(found) => {
					if (gone) return;
					setHits(found.hits);
					setTruncated(found.truncated);
				},
				(error: unknown) => {
					if (!gone) setRefused(error instanceof Error ? error.message : "Search is unavailable right now. Please try again.");
				},
			);
		}, DEBOUNCE_MS);
		return () => {
			gone = true;
			window.clearTimeout(timer);
		};
	}, [personaId, needle]);
	const rows = needle === "" ? (chapters ?? []).map((chapter) => chapter.id) : (hits ?? []).map(eventOf);
	const pick = (eventId: string) => onOpenThread(lineOf(entry, eventId));
	const onKey = (event: KeyboardEvent<HTMLInputElement>) => {
		if (event.key === "Escape") {
			// Ours, not the window's: it does not hear Escape in a field.
			event.preventDefault();
			event.stopPropagation();
			if (query !== "") onPage({ kind: "search" });
			else onBack();
		} else if (event.key === "ArrowDown") {
			event.preventDefault();
			setActive((at) => Math.min(rows.length - 1, at + 1));
		} else if (event.key === "ArrowUp") {
			event.preventDefault();
			setActive((at) => Math.max(-1, at - 1));
		} else if (event.key === "Enter") {
			const eventId = rows[Math.max(0, active)];
			if (eventId === undefined) return;
			event.preventDefault();
			pick(eventId);
		}
	};
	return (
		<>
			<SpineHead className="spine-head-list">
				<div className="list-search">
					<input
						ref={field}
						type="search"
						className="field"
						placeholder={`Search ${entry.persona.name}`}
						aria-label={`Search ${entry.persona.name}`}
						autoComplete="off"
						spellCheck={false}
						value={query}
						onChange={(change) => onPage({ kind: "search", query: change.target.value })}
						onKeyDown={onKey}
					/>
				</div>
			</SpineHead>
			<Scroll>
				<div className="team-results-list menu-search-results">
					{needle === "" ? (
						chapters !== null && chapters.length > 0 ? (
							<>
								<p className="team-results-head">Chapters</p>
								<Contents chapters={chapters} active={active} onHover={setActive} onPick={pick} />
							</>
						) : (
							<p className="spine-empty">Searches the whole conversation</p>
						)
					) : refused !== null ? (
						<p role="alert" className="spine-empty">
							{refused}
						</p>
					) : hits === null ? (
						<p className="spine-empty">Searching…</p>
					) : hits.length === 0 ? (
						<p className="spine-empty">Nothing matches that yet</p>
					) : (
						hits.map((hit, at) => <HitRow key={`${hit.kind}:${eventOf(hit)}`} hit={hit} row={at} active={at === active} onHover={() => setActive(at)} onPick={() => pick(eventOf(hit))} />)
					)}
					{needle !== "" && truncated && <p className="spine-empty">More matched than are shown. Narrow the words.</p>}
				</div>
			</Scroll>
		</>
	);
}

/**
 * The files and links in this conversation, newest first, as the phone's
 * Files and links lists them (sharedIn): Files and Links, each with its
 * count. A file opens as its message opens it; one its message has no Open
 * for shows that message in the conversation. A link opens as a message's
 * link does. It goes as far back as the window has the conversation, and
 * Load earlier messages reads further.
 */
function FilesPage({
	page,
	entry,
	onPage,
	onOpenThread,
	onSaid,
}: {
	page: Extract<MenuPage, { kind: "files" }>;
	entry: RosterEntry;
	onPage(next: MenuPage): void;
	onOpenThread(open: ThreadRef): void;
	onSaid(said: string | null): void;
}) {
	const { persona } = entry;
	const { events, more, earlier } = useThread(dmOf(persona.id));
	const shared = useMemo(() => sharedIn(events), [events]);
	const tab = page.tab ?? (shared.files.length > 0 || shared.links.length === 0 ? "files" : "links");
	const [opened, setOpened] = useState<SharedFile | null>(null);
	const [reading, setReading] = useState(false);
	const now = Date.now();
	const readEarlier = () => {
		setReading(true);
		earlier().finally(() => setReading(false));
	};
	const list = tab === "files" ? shared.files : shared.links;
	return (
		<>
			<SpineHead className="spine-head-list">
				<div className="list-span">
					<div className="segmented" role="tablist" aria-label="Show" onKeyDown={onTablistKey}>
						{(["files", "links"] as const).map((one) => (
							<button key={one} type="button" role="tab" className="segment" aria-selected={tab === one} onClick={() => onPage({ kind: "files", tab: one })}>
								{one === "files" ? "Files" : "Links"}
								{shared[one].length > 0 && (
									<>
										&nbsp;<span className="list-count">{shared[one].length}</span>
									</>
								)}
							</button>
						))}
					</div>
				</div>
			</SpineHead>
			<Scroll>
				<div className="spine-body">
					{list.length === 0 && <p className="spine-empty">{tab === "files" ? "No files yet" : "No links yet"}</p>}
					{tab === "files" &&
						shared.files.map((file) => (
								<FileRow
									key={`${file.eventId}/${file.index}`}
									file={file}
									name={persona.name}
									now={now}
									onOpen={(opens) => {
										onSaid(null);
										if (opens) setOpened(file);
										else onOpenThread(lineOf(entry, file.eventId));
									}}
								/>
							))}
					{tab === "links" && shared.links.map((link) => <LinkRow key={link.url} link={link} now={now} />)}
					{more && (
						<button type="button" className="list-row list-more" disabled={reading} onClick={readEarlier}>
							{reading ? "Loading…" : "Load earlier messages"}
						</button>
					)}
				</div>
			</Scroll>
			{opened !== null && (
				<SentOpened
					key={`${opened.eventId}/${opened.index}`}
					personaId={persona.id}
					item={{ eventId: opened.eventId, index: opened.index, file: opened.file }}
					mine={opened.from === "me"}
					onClose={() => setOpened(null)}
					onRefused={onSaid}
				/>
			)}
		</>
	);
}

/** A file's row: its name, who sent it and its size, and when; pressed, it opens, or shows its message when that has no Open for it. */
function FileRow({ file, name, now, onOpen }: { file: SharedFile; name: string; now: number; onOpen(opens: boolean): void }) {
	const opens = openWayOf(file.file, file.from === "me") !== null;
	const who = file.from === "me" ? "You" : name;
	const line = [who, file.file.size !== undefined ? sizeText(file.file.size) : ""].filter((part) => part !== "").join(" · ");
	return (
		<button type="button" className="list-row" title={opens ? "Open" : "Show message"} aria-label={`${file.file.name}, ${line}, ${asideTime(file.ts, now)}`} onClick={() => onOpen(opens)}>
			<span className="list-mark" aria-hidden="true">
				<FileIcon />
			</span>
			<span className="min-w-0 flex-1">
				<span className="list-title">
					<span className="list-title-text">{file.file.name}</span>
				</span>
				<span className="list-line">{line}</span>
			</span>
			<span className="list-when">{asideTime(file.ts, now)}</span>
		</button>
	);
}

/** A link's row: its words, its site, and when; pressed, it opens as a message's link does. */
function LinkRow({ link, now }: { link: SharedLink; now: number }) {
	return (
		<button type="button" className="list-row" title="Open link" aria-label={`${link.text}, ${link.host}, ${asideTime(link.ts, now)}`} onClick={() => void openLink(link.url)}>
			<span className="list-mark" aria-hidden="true">
				<Favicon site={link.host} size={14} />
			</span>
			<span className="min-w-0 flex-1">
				<span className="list-title">
					<span className="list-title-text">{link.text}</span>
				</span>
				<span className="list-line">{link.host}</span>
			</span>
			<span className="list-when">{asideTime(link.ts, now)}</span>
		</button>
	);
}
