import { type ReactNode, useEffect, useMemo, useRef } from "react";
import type { ConfigChoice, ScheduledJob, ThreadId } from "../generated/contract";
import { awaitingSubagents, isWorking } from "../activity";
import { usePeople } from "../avatars";
import { withTurns } from "../dock";
import { useInbox, useInboxWork } from "../inbox";
import { type MenuPage, useFocusReturn } from "../menu";
import { MENU_ID } from "./MenuPane";
import { refreshRoomRead } from "../roomReads";
import { nameIn, useJobs, useThreadRows } from "../threadRows";
import { Band } from "../ui/Band";
import { PageBack } from "../ui/PaneClose";
import { wire, type RosterEntry } from "../wire";
import { InboxList } from "./InboxPane";
import { type FollowUp, InboxTopicPane } from "./InboxTopic";
import { ModelPage } from "./ModelPicker";
import { useModelChoices } from "./Pickers";
import { Teammate } from "./Teammate";
import { ThreadList } from "./ThreadList";
import type { ThreadRef } from "./Transcript";
import { WorkPage } from "./Work";

/**
 * A page of the conversation's menu, in the menu's place at its width, with
 * a screen's header and Back (owner's answers 4, 5 and 7, 2026-11-29): the
 * Model picker, the teammate's Settings, a turn's path and steps, All
 * threads, and the teammate's inbox. A thread any of them opens takes the
 * conversation's place (`onOpenThread`), and the page stays.
 */
export function MenuPageView({
	page,
	entry,
	roster,
	jobs,
	models,
	menuKey,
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
	/** The count key, in the page's header where the menu lies over the conversation. */
	menuKey: ReactNode;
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
	switch (page.kind) {
		case "model":
			return <ModelPageFor entry={entry} models={models} menuKey={menuKey} onBack={onBack} onSaid={onSaid} onProviders={onProviders} />;
		case "settings":
			return (
				<Frame title="Settings" label={`${persona.name}'s settings`} menuKey={menuKey} onBack={onBack}>
					<Teammate
						key={`settings-${persona.id}`}
						persona={persona}
						session={session}
						jobs={jobs}
						roster={roster}
						focusSchedules={page.schedules === true}
						onOpenInboxItem={(item) => onPage({ kind: "inbox", item, from: page })}
						onOpenInbox={() => onPage({ kind: "inbox", from: page })}
						onAskLoop={onAskLoop}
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
				<Frame title="All threads" label={`${persona.name}'s threads`} menuKey={menuKey} onBack={onBack}>
					<AllThreads entry={entry} roster={roster} onOpen={onOpenThread} />
				</Frame>
			);
		case "inbox":
			return <InboxPage page={page} entry={entry} roster={roster} onPage={onPage} onBack={onBack} onOpenThread={onOpenThread} onOpenTeammateThread={onOpenTeammateThread} onFollowUp={onFollowUp} onGoToCard={onGoToCard} />;
	}
}

/** A page's header: Back to the menu with the page's title, then the page. */
function Frame({ title, label, menuKey, onBack, children }: { title: string; label: string; menuKey: ReactNode; onBack(): void; children: ReactNode }) {
	return (
		<section className="menu-page" aria-label={label}>
			<Band>
				<PageBack onBack={onBack} title={title} />
				<span className="min-w-0 flex-1" />
				{menuKey}
			</Band>
			{children}
		</section>
	);
}

/** The Model page: what the band's pill held, read fresh as it opens. */
function ModelPageFor({ entry, models, menuKey, onBack, onSaid, onProviders }: { entry: RosterEntry; models: ConfigChoice[]; menuKey: ReactNode; onBack(): void; onSaid(said: string | null): void; onProviders(): void }) {
	const { choices, extra } = useModelChoices({ entry, models, onSaid, onAddAccount: onProviders });
	const personaId = entry.persona.id;
	// The agents' lists fill in later; the plan named beside the agent is read again when a few minutes old.
	useEffect(() => {
		refreshRoomRead("backends.list");
		void wire.command("plan.refresh", { personaId }).catch(() => {});
	}, [personaId]);
	return <ModelPage {...choices} extra={extra} menuKey={menuKey} onBack={onBack} />;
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
