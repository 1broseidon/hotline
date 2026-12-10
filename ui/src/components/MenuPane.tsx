import { type CSSProperties, type ReactNode, type Ref, useLayoutEffect, useMemo, useRef, useState } from "react";
import { glowOf } from "../bubbles";
import { openComputer, useComputerViewer } from "../computer";
import { useActiveDesk } from "../desks";
import { ChevronRightIcon, ClockIcon, ComputerIcon, FileIcon, FolderIcon, GlobeIcon, MenuIcon, PersonIcon, ProgressRing, SearchIcon, SparkleIcon, TranscriptIcon } from "../icons";
import { type MenuThread, useBrowserLine, useFocusReturn, useMenuThreads } from "../menu";
import { nextRun, nextWhen, paneFit, recentFiles } from "../menuNow";
import { useRoomJobs } from "../room";
import type { SharedFile } from "../sharedFiles";
import { sizeText } from "../sizes";
import { dmOf, useThread } from "../tape";
import { useJobs } from "../threadRows";
import { Band } from "../ui/Band";
import { Scroll } from "../ui/Scroll";
import { wire, type RosterEntry } from "../wire";
import type { ConfigChoice } from "../generated/contract";
import { HOTLINE } from "../agents";
import { modelWords } from "./ModelPicker";
import { PaneEdge } from "./PaneEdge";
import { useModelChoices } from "./Pickers";
import { PlanGauge } from "./PlanGauge";
import { openTeammateBrowser } from "./RemoteBrowser";
import { openWayOf, SentOpened } from "./SentFile";
import { reachSummary } from "./teammate/summaries";
import type { ThreadRef } from "./Transcript";

/** The menu pane's id: the count key says it controls it. */
export const MENU_ID = "conversation-menu";

/**
 * The count key (owner's answer 1, 2026-11-29): how many of the teammate's
 * threads are running, the commands it left running among them as the tree
 * lists them (owner, 2026-11-30), left of the menu's mark, and an amber mark
 * when one waits on the person. It opens and closes the conversation's menu,
 * the one right-hand pane.
 *
 * It stays in place (owner, 2026-11-30): drawn once in the top-right corner
 * of what holds the conversation and the menu (App.tsx, `.menu-key-host`),
 * over the conversation's band while the menu is closed and over the menu's
 * while it is open, whether beside the conversation or over it, so opening
 * the menu moves nothing; its lines fold into an X instead, and the count
 * folds away and the amber mark fades, the menu saying them, leaving the
 * round X. It is held by its right edge, so its mark never moves as it
 * narrows. The bands under it keep clear of it by its width, which it sets
 * on its host (`--menu-key-room`).
 */
export function MenuKey({
	entry,
	roster,
	current,
	open,
	onToggle,
}: {
	entry: RosterEntry;
	roster: readonly RosterEntry[];
	/** The thread on screen, by its list key; none is the conversation. */
	current: string | null;
	open: boolean;
	onToggle(): void;
}) {
	const { running, waiting } = useMenuThreads(entry, roster, current);
	const key = useRef<HTMLButtonElement>(null);
	useLayoutEffect(() => {
		const button = key.current;
		const host = button?.parentElement;
		if (button == null || host == null) return;
		// Its width and the gap a band's keys keep between them.
		const room = () => host.style.setProperty("--menu-key-room", `${button.offsetWidth + 6}px`);
		room();
		const sized = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(room);
		sized?.observe(button);
		return () => {
			sized?.disconnect();
			host.style.removeProperty("--menu-key-room");
		};
	}, []);
	// The count's own width, for it to fold from and back to (index.css).
	const count = running > 0 ? (running > 9 ? "9+" : String(running)) : null;
	const counted = useRef<HTMLSpanElement>(null);
	useLayoutEffect(() => {
		const span = counted.current;
		if (span === null || count === null) return;
		const measure = () => span.style.setProperty("--count-width", `${span.scrollWidth}px`);
		measure();
		// The face it is drawn in may land after it is first measured.
		void document.fonts?.ready.then(measure);
	}, [count]);
	const label = ["Menu", running > 0 ? `${running} ${running === 1 ? "thread" : "threads"} running` : "", waiting ? "a thread needs you" : ""].filter((part) => part !== "").join(", ");
	return (
		<button
			ref={key}
			type="button"
			className="control menu-key"
			aria-label={label}
			aria-expanded={open}
			aria-controls={open ? MENU_ID : undefined}
			title={open ? "Hide menu" : "Show menu"}
			data-waiting={waiting || undefined}
			onClick={onToggle}
		>
			{count !== null && (
				<span ref={counted} className="menu-key-count">
					{count}
				</span>
			)}
			<MenuIcon />
			{waiting && <span aria-hidden="true" className="menu-key-mark" />}
		</button>
	);
}

/**
 * The conversation's menu (owner's answers, 2026-11-29; the phone's
 * ConversationMenu): a flush, full-height pane beside the conversation, in
 * the teammate's light. It has no head of its own: the band's pill names
 * the teammate, and its band is room to drag under the key. Under THREADS the
 * conversation and the threads going now as a quiet tree, a line and a dot
 * each and no icons, then All threads; then its rows, and the Agent row
 * with the plan's meters at its foot. The rows are the phone's: its
 * Computer, or its desk Browser for one without a computer, then Search,
 * Files and links and Settings;
 * a row whose feature the teammate does not have is left out, never drawn
 * dead. A row opens its page in the pane (`page`), which has its own
 * header and Back. Where the window is too narrow to keep it beside the
 * conversation it lies over it (`overlay`). Either way the count key stands
 * in its top-right corner to close it (A5), drawn over it, not in it
 * (`MenuKey`): its bands keep clear of it.
 */
export function MenuPane({
	entry,
	roster,
	current,
	width,
	onWidth,
	overlay,
	page,
	verbsSlot,
	onConversation,
	onThread,
	onOpenThread,
	onProcess,
	onAllThreads,
	onSearch,
	onFiles,
	onAgent,
	onSettings,
	models,
	onSaid,
}: {
	entry: RosterEntry;
	roster: readonly RosterEntry[];
	/** The thread on screen, by its list key; none is the conversation. */
	current: string | null;
	width: number;
	onWidth(width: number): void;
	overlay: boolean;
	/** A page open in the pane, in the menu's place. */
	page?: ReactNode;
	/** Where the thread on screen puts its verbs (End thread, Loop in…), under the tree. */
	verbsSlot?: Ref<HTMLDivElement> | undefined;
	onConversation(): void;
	onThread(row: MenuThread): void;
	/** Opens a thread or a line of the conversation: NEXT's job, and a file under RECENT with no Open of its own. */
	onOpenThread(open: ThreadRef): void;
	onProcess(processId: string): void;
	onAllThreads(): void;
	onSearch(): void;
	onFiles(): void;
	onAgent(): void;
	onSettings(): void;
	/** The room's models, for what the Agent row says runs the teammate. */
	models: ConfigChoice[];
	/** Where a refusal from the desk goes, for the conversation to say. */
	onSaid(said: string | null): void;
}) {
	const { persona } = entry;
	useFocusReturn(() => document.querySelector<HTMLElement>(".menu-key"));
	return (
		<div className="dock-slot menu-slot" data-overlay={overlay || undefined} style={{ "--dock-width": `${width}px` } as CSSProperties}>
			{!overlay && <PaneEdge width={width} onWidth={onWidth} />}
			<aside id={MENU_ID} className="dock menu-pane" aria-label={`${persona.name}'s menu`} data-glow={glowOf(persona.bubble, persona.id)}>
				{page ?? (
					<MenuRoot
						entry={entry}
						roster={roster}
						current={current}
						verbsSlot={verbsSlot}
						onConversation={onConversation}
						onThread={onThread}
						onOpenThread={onOpenThread}
						onProcess={onProcess}
						onAllThreads={onAllThreads}
						onSearch={onSearch}
						onFiles={onFiles}
						onAgent={onAgent}
						onSettings={onSettings}
						models={models}
						onSaid={onSaid}
					/>
				)}
			</aside>
		</div>
	);
}

function MenuRoot({
	entry,
	roster,
	current,
	verbsSlot,
	onConversation,
	onThread,
	onOpenThread,
	onProcess,
	onAllThreads,
	onSearch,
	onFiles,
	onAgent,
	onSettings,
	models,
	onSaid,
}: {
	entry: RosterEntry;
	roster: readonly RosterEntry[];
	current: string | null;
	verbsSlot?: Ref<HTMLDivElement> | undefined;
	onConversation(): void;
	onThread(row: MenuThread): void;
	onOpenThread(open: ThreadRef): void;
	onProcess(processId: string): void;
	onAllThreads(): void;
	onSearch(): void;
	onFiles(): void;
	onAgent(): void;
	onSettings(): void;
	models: ConfigChoice[];
	onSaid(said: string | null): void;
}) {
	const { persona, session } = entry;
	const threads = useMenuThreads(entry, roster, current);
	const { events, pulling } = useThread(dmOf(persona.id));
	const chapter = useMemo(() => {
		for (let at = events.length - 1; at >= 0; at--) {
			const event = events[at]!;
			if (event.kind === "chapter") return event.title?.trim() || undefined;
		}
		return undefined;
	}, [events]);
	// NEXT and RECENT: its soonest job that will fire, and the last files it sent here.
	const scheduled = useJobs(persona.id);
	const roomJobs = useRoomJobs();
	const next = useMemo(() => nextRun(scheduled, roomJobs, persona.backgroundWork), [scheduled, roomJobs, persona.backgroundWork]);
	const recent = useMemo(() => recentFiles(events), [events]);
	const [opened, setOpened] = useState<SharedFile | null>(null);
	// The computer is looked for again when a turn moves or its setup ends, not only at the slow tick.
	const screen = useComputerViewer(persona.id, persona.computer?.enabled ?? false, `${session.state}|${pulling === null}`);
	// A teammate with a computer has its Computer row; one without, its desk browser's, while it has one this run (the phone's rule).
	const browser = useBrowserLine(persona.computer?.enabled === true ? undefined : session.browser);
	const remote = useActiveDesk()?.kind === "remote";
	// What runs the teammate, said once, on the Agent row: "Claude Code · Opus 5.5".
	const choices = useModelChoices({ entry, models, onSaid }).choices;
	const agentName = persona.backendId === HOTLINE ? "Hotline Agent" : (choices.agents?.find((agent) => agent.id === persona.backendId)?.name ?? persona.backendId);
	const agentLine = `${agentName} · ${modelWords(choices).model}`;
	const fresh = entry.asidesNew ?? 0;
	const goal = persona.goal.trim();
	const reach = reachSummary(persona);
	const { overflow, whole, scroller, pinned } = usePaneFit();
	// The pages: pinned over Agent, or at the end of the column when the pane is too short to pin them (paneFit).
	const pages = (
		<ul className="menu-rows">
			{pulling !== null ? (
				<li>
					<MenuRow
						icon={<ProgressRing value={pulling.total > 0 ? pulling.done / pulling.total : null} />}
						title="Computer"
						under={pulling.total > 0 ? `Setting up · ${Math.round((pulling.done / pulling.total) * 100)}%` : "Setting up"}
					/>
				</li>
			) : (
				screen !== undefined && (
					<li>
						<MenuRow icon={<ComputerIcon />} title="Computer" onPress={() => void openComputer(persona.id, persona.name, screen)} />
					</li>
				)
			)}
			{browser !== null && (
				<li>
					<MenuRow
						icon={<GlobeIcon />}
						title="Browser"
						under={browser.under}
						tone={browser.tone}
						onPress={() => {
							onSaid(null);
							openTeammateBrowser(persona.id, persona.name, remote).catch((reason: unknown) => onSaid(String(reason)));
						}}
					/>
				</li>
			)}
			<li>
				<MenuRow icon={<SearchIcon />} title="Search" onPress={onSearch} />
			</li>
			<li>
				<MenuRow icon={<FolderIcon />} title="Files and links" onPress={onFiles} />
			</li>
			<li>
				<MenuRow icon={<PersonIcon />} title="Settings" onPress={onSettings} />
			</li>
		</ul>
	);
	return (
		<>
			{/* The teammate's name heads the pane on the close key's line, as a page's title does; no face, which the rail and the band's pill show (owner, 2026-12-09). */}
			<Band>
				<h2 className="menu-profile-name">{persona.name}</h2>
			</Band>
			{/* What is live scrolls (layout D, owner's pick 2026-12-09): the teammate, its threads, its next run and its last files. */}
			<Scroll className={overflow ? "menu-scroll menu-scroll-over" : "menu-scroll"} scrollerRef={scroller}>
				<nav className="menu-body" aria-label={`${persona.name}'s menu`}>
					{(goal !== "" || reach !== undefined) && (
						<div className="menu-profile">
							{goal !== "" && <GoalLine key={persona.id} goal={goal} />}
							{reach !== undefined && <p className="menu-profile-reach">{reach}</p>}
						</div>
					)}
					<h3 className="menu-label">Threads</h3>
					<ul className="menu-tree">
						<li>
							<MenuRow icon={<TranscriptIcon />} title="Conversation" under={chapter} current={current === null} onPress={onConversation} />
						</li>
						{threads.rows.map((row) => (
							<li key={row.key}>
								<MenuRow
									kid
									title={row.title}
									under={row.under}
									tone={row.needs ? "needs" : undefined}
									live={row.live}
									current={current === row.key}
									onPress={() => (row.processId !== undefined ? onProcess(row.processId) : onThread(row))}
								/>
							</li>
						))}
						<li>
							<MenuRow kid quiet title="All threads" under={fresh > 0 ? `${fresh} new` : undefined} tone={fresh > 0 ? "lit" : undefined} onPress={onAllThreads} />
						</li>
					</ul>
					<div ref={verbsSlot} className="menu-verbs" />
					{next !== null && (
						<>
							<h3 className="menu-label">Next</h3>
							<ul className="menu-rows">
								<li>
									<MenuRow
										icon={<ClockIcon />}
										title={next.name}
										under={nextWhen(next.nextAt)}
										onPress={() => onOpenThread({ thread: { kind: "job", key: next.id }, title: next.name })}
									/>
								</li>
							</ul>
						</>
					)}
					{recent.length > 0 && (
						<>
							<h3 className="menu-label">Recent</h3>
							<ul className="menu-rows">
								{recent.map((file) => (
									<li key={`${file.eventId}/${file.index}`}>
										<MenuRow
											icon={<FileIcon />}
											title={file.file.name}
											value={file.file.size !== undefined ? sizeText(file.file.size) : undefined}
											onPress={() => {
												onSaid(null);
												// As Files and links opens it: as its message's key does, or that message when it has none.
												if (openWayOf(file.file, false) !== null) setOpened(file);
												else onOpenThread({ thread: dmOf(persona.id), title: persona.name, eventId: file.eventId });
											}}
										/>
									</li>
								))}
							</ul>
						</>
					)}
					{whole && <div className="menu-pages-scrolling">{pages}</div>}
				</nav>
			</Scroll>
			{/* The fixed controls: the pages, then what runs the teammate and how much of it is left, one subject: the
			    Agent row heads it with the plan's Weekly usage row straight under it, folded each time the menu or
			    another teammate opens (owner, 2026-12-09). Over the pages, a hairline says the live part scrolls. */}
			<div className="menu-foot" data-whole={whole || undefined}>
				{!whole && (
					<div ref={pinned} className="menu-pages" data-overflow={overflow || undefined}>
						{pages}
					</div>
				)}
				<hr className="menu-rule" />
				<MenuRow icon={<SparkleIcon />} title="Agent" under={agentLine} chevron onPress={onAgent} />
				<PlanGauge
					key={persona.id}
					plan={session.planUsage}
					onOpen={() => void wire.command("plan.refresh", { personaId: persona.id }).catch(() => {})}
				/>
			</div>
			{opened !== null && (
				<SentOpened
					key={`${opened.eventId}/${opened.index}`}
					personaId={persona.id}
					item={{ eventId: opened.eventId, index: opened.index, file: opened.file }}
					mine={false}
					onClose={() => setOpened(null)}
					onRefused={onSaid}
				/>
			)}
		</>
	);
}

/**
 * Whether the menu's live part overflows its scrollport, and whether the pane
 * scrolls whole (`paneFit`), kept as the scrollport, the column and the foot
 * change size: a short window, the plan's dials opening. Before the pane is
 * laid out (no height yet) it holds what it had.
 */
/**
 * The teammate's goal under its name: two lines, and when it runs past
 * them, one press shows the rest and another folds it again (owner,
 * 2026-12-09). A goal that fits is plain words, with nothing to press.
 */
function GoalLine({ goal }: { goal: string }) {
	const words = useRef<HTMLDivElement>(null);
	const [open, setOpen] = useState(false);
	const [cut, setCut] = useState(false);
	// Measured folded, and on the one element whether or not it is a key: a
	// button does not clamp its lines in WebKit, so words that became a
	// button measured whole, became words again, and the pane never settled.
	// biome-ignore lint/correctness/useExhaustiveDependencies: the goal's length changes the measure.
	useLayoutEffect(() => {
		const el = words.current;
		if (el === null || open) return;
		const measure = () => {
			const now = el.scrollHeight > el.clientHeight + 1;
			setCut((was) => (was === now ? was : now));
		};
		measure();
		if (typeof ResizeObserver === "undefined") return;
		const watch = new ResizeObserver(measure);
		watch.observe(el);
		return () => watch.disconnect();
	}, [goal, open]);
	if (!cut && !open)
		return (
			<div ref={words} className="menu-profile-goal">
				{goal}
			</div>
		);
	const flip = () => setOpen(!open);
	return (
		// biome-ignore lint/a11y/useSemanticElements: a button does not clamp its lines in WebKit; these words do, and are the key.
		<div
			ref={words}
			role="button"
			tabIndex={0}
			className="menu-profile-goal"
			data-key=""
			data-open={open || undefined}
			aria-expanded={open}
			title={open ? "Show less" : "Show all"}
			onClick={flip}
			onKeyDown={(event) => {
				if (event.key !== "Enter" && event.key !== " ") return;
				event.preventDefault();
				flip();
			}}
		>
			{goal}
		</div>
	);
}

function usePaneFit() {
	const scroller = useRef<HTMLDivElement>(null);
	const pinned = useRef<HTMLDivElement>(null);
	// What pinning the pages takes from the scrollport, as tall as they last stood pinned.
	const pinnedHeight = useRef(0);
	const [fit, setFit] = useState({ overflow: false, whole: false });
	useLayoutEffect(() => {
		const el = scroller.current;
		if (el === null) return;
		const check = () => {
			if (el.clientHeight === 0) return;
			if (!fit.whole && pinned.current !== null) pinnedHeight.current = pinned.current.offsetHeight;
			const next = paneFit({ scrollport: el.clientHeight, content: el.scrollHeight, pinned: pinnedHeight.current, whole: fit.whole });
			setFit((was) => (was.overflow === next.overflow && was.whole === next.whole ? was : next));
		};
		check();
		if (typeof ResizeObserver === "undefined") return;
		const sized = new ResizeObserver(check);
		sized.observe(el);
		if (el.firstElementChild !== null) sized.observe(el.firstElementChild);
		return () => sized.disconnect();
	}, [fit.whole]);
	return { ...fit, scroller, pinned };
}

/**
 * One row of the menu: its icon, its name and the line under it. A thread's
 * row (`kid`) hangs off the conversation's by a tree line, a step quieter and
 * with no icon: the line and its dot say what it is, and one that waits on
 * the person says so in amber. Without `onPress` it only says something
 * (a computer being set up). On a page whose other rows are switches and
 * pickers (a teammate's Settings) a row that opens a page carries a
 * chevron, which is how it reads apart from them; the menu's own rows all
 * open pages, so they need none, but for the Agent row at its foot, which
 * stands apart from them over the plan.
 */
export function MenuRow({
	icon,
	title,
	under,
	tone,
	kid = false,
	quiet = false,
	live = false,
	current = false,
	chevron = false,
	value,
	onPress,
}: {
	icon?: ReactNode;
	title: string;
	under?: string | undefined;
	/** A figure at the row's end, on the right content edge: a file's size. */
	value?: string | undefined;
	tone?: "needs" | "lit" | undefined;
	kid?: boolean;
	quiet?: boolean;
	live?: boolean;
	current?: boolean;
	chevron?: boolean;
	onPress?: (() => void) | undefined;
}) {
	const inner = (
		<>
			{icon !== undefined && <span className="menu-row-icon">{icon}</span>}
			<span className="menu-row-words">
				<span className="menu-row-title">{title}</span>
				{under !== undefined && under !== "" && (
					<span className="menu-row-under" data-tone={tone}>
						{under}
					</span>
				)}
			</span>
			{live && <span aria-hidden="true" className="menu-row-live" />}
			{value !== undefined && <span className="menu-row-value">{value}</span>}
			{chevron && <ChevronRightIcon className="model-page-chevron" />}
		</>
	);
	const label = [title, live ? "working" : "", under ?? "", value ?? ""].filter((part) => part !== "").join(", ");
	return onPress === undefined ? (
		<div className="menu-row" data-kid={kid || undefined} role="status" aria-label={label}>
			{inner}
		</div>
	) : (
		<button
			type="button"
			className="menu-row"
			data-kid={kid || undefined}
			data-quiet={quiet || undefined}
			aria-current={current ? "page" : undefined}
			aria-label={label}
			onClick={onPress}
		>
			{inner}
		</button>
	);
}
