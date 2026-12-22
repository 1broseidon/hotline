import { JoinAsk } from "./components/SpaceComing";
import { SpaceSetup } from "./components/SpaceSetup";
import { ComputerActivity } from "./components/ComputerAccess";
import { useSpaceNotices } from "./components/SpaceSwitcher";
import { spaceDesks, switchSpace, useActiveSpace, useShownSpaces, useSpaceWatch } from "./spaces";
import { lazy, Suspense, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { useNarrow } from "./narrow";
import { chordKeys } from "./chords";
import { SettingsIcon } from "./icons";
import type { ConfigChoice } from "./generated/contract";
import { Conversation, type FromPane } from "./components/Conversation";
import { NewTeammate } from "./components/NewTeammate";
import { Rail, RAIL_FACES, RAIL_MIN, RailEdge, unreadOf, useRailSize } from "./components/Rail";
import { ThreadPage } from "./components/ThreadPage";
import { ThreadPlace } from "./components/thread/Pane";
import { MenuPageView } from "./components/MenuPages";
import { clampDock, dockOverlays, loadDockWidth, saveDockWidth } from "./dock";
import { FullView } from "./components/FullView";
import { RemoteBrowser } from "./components/RemoteBrowser";
import { type FullObject, OpenFull } from "./components/Sheet";
import { Speakers } from "./ui/OpenBand";
import { FlushChrome, Titlebar } from "./ui/Titlebar";
import { CallBar, DeskCallCard, DeskCallKey } from "./components/Call";
import { TeamSearch } from "./components/Search";
import { RailUpdates, useRailUpdates } from "./components/RailUpdates";
import { closeCall, startCall, useCall, useCallSnapshot, useVoiceSupport } from "./voice/call";
import { WindowEdges } from "./ui/WindowEdges";
import { MenuKey, MenuPane, MENU_ID } from "./components/MenuPane";
import { conversationLine, NamePill } from "./components/NamePill";
import { loadMenuOpen, type MenuPage, onSettingsFirst, pageBack, saveMenuOpen, threadKey, useSlimWindow } from "./menu";
import { ProcessWork, sameWork, type OpenWork } from "./components/Work";
import type { ThreadRef } from "./components/Transcript";
import { EmptyRoom, Welcome } from "./components/Welcome";
import { LeadPrompt } from "./components/LeadPrompt";
import { confirmRemove, listenToastClicks, platform, setBadge, watchWindowShape } from "./native";
import { watchLooking } from "./looking";
import { noticeRoster, setWindowTitle, toastTarget } from "./notify";
import { useAccent, useModelsRevision, useRoomJobs } from "./room";
import { applyAccent } from "./accent";
import { Band } from "./ui/Band";
import { wire, type Connection, type RosterEntry } from "./wire";
import { activeDeskId, LOCAL_DESK, setActiveDesk, useActiveDesk, wireFor } from "./desks";
import { deskTagName, useLinkNames } from "./deskLinks";
import { useCalm, windowUp } from "./calm";
import { cachedRoster, keepRoster, stopWatches, syncWatches, useBackgroundRosters, useBackgroundUnread, useLocalRestartRoster } from "./deskWatch";
import { ServerFiles } from "./components/ServerFiles";
import type { DeskAsk } from "./deskAsks";
import { useSaved } from "./useSaved";
import { openOnDesk, useNavigation } from "./useNavigation";
import { useSeen } from "./useSeen";
import { useWindowHotkeys } from "./useWindowHotkeys";
import { chatWindow } from "./chatWindow";
import { useArchive } from "./useArchive";
import { ArchivedConversation } from "./components/Archived";


/* Settings is opened now and then, not at launch: it loads on first open,
 * which keeps its nine sections out of the startup bundle. */
const Settings = lazy(() => import("./components/Settings").then((module) => ({ default: module.Settings })));
const SettingsRail = lazy(() => import("./components/Settings").then((module) => ({ default: module.SettingsRail })));

/**
 * The window for the active desk: the desk of the teammate on screen.
 * Opening a teammate on another desk remounts all of it, so the open
 * teammate and every subscription start again on that desk and nothing
 * keeps talking to the one left behind (see desks.ts). The rail draws every
 * desk's teammates either way, from what each desk last said.
 */
export function DeskRoot() {
	const desk = useActiveDesk();
	useSpaceWatch();
	useSpaceNotices();
	const spaces = useShownSpaces();
	const call = useCall();
	const active = useActiveSpace();
	// Do not leave a microphone open to a Space the person has left.
	useLayoutEffect(() => {
		if (call?.deskId && !active?.deskIds.includes(call.deskId)) closeCall();
	}, [call, active]);
	useEffect(() => chatWindow === null ? stopWatches : undefined, []);
	// Every desk not on screen is watched for toasts and unread (deskWatch.ts).
	// A chat in a window of its own leaves that to the main window.
	// biome-ignore lint/correctness/useExhaustiveDependencies: syncWatches reads desks.ts itself; these are what change it.
	useLayoutEffect(() => { if (chatWindow === null) syncWatches(); }, [desk?.id, spaces]);
	if (chatWindow !== null && !desk) return <p className="m-auto text-ink-3">This desk is no longer available.</p>;
	// Keyed by the endpoint too: a desk paired again has a new bridge, and its
	// old connection (and everything subscribed on it) is gone.
	const app = <App key={desk === null ? "none" : `${desk.id} ${desk.origin} ${desk.token}`} />;
	return chatWindow === null ? <><SpaceSetup>{app}</SpaceSetup><JoinAsk /></> : app;
}

export function App() {
	const desk = useActiveDesk();
	const space = useActiveSpace();
	const multiple = useShownSpaces().length > 1;
	const [connection, setConnection] = useState<Connection>("connecting");
	// What the window shows of it: nothing for a blip (calm.ts).
	const calm = useCalm(`wire:${desk?.id ?? ""}`, windowUp(connection, desk));
	const unpaired = desk?.kind === "remote" && desk.state === "revoked";
	const behind = desk?.kind === "remote" && desk.state === "outdated";
	// A desk on another computer goes by its short name when it is away; this computer's has none to say.
	const linkNames = useLinkNames();
	const awayName = desk?.kind === "remote" ? deskTagName(desk, linkNames) : "";
	/* The last roster this desk showed, so switching back to it draws at
	 * once while the fresh snapshot is on its way. */
	const [roster, setRoster] = useState<RosterEntry[]>(() => cachedRoster(activeDeskId() ?? "") ?? []);
	/* Whether the roster snapshot has landed. Before it, an empty roster is
	 * not an empty room, and the welcome pane would flash on every open. */
	const [rosterLoaded, setRosterLoaded] = useState(() => cachedRoster(activeDeskId() ?? "") !== undefined);
	useEffect(() => {
		if (rosterLoaded && desk) keepRoster(desk.id, roster);
	}, [roster, rosterLoaded, desk]);
	const [models, setModels] = useState<ConfigChoice[]>([]);
	/* The accent is the room's, so this desk's choice draws the window. */
	const accent = useAccent();
	useEffect(() => {
		if (accent !== undefined) applyAccent(accent);
	}, [accent]);
	const {
		selectedId,
		setSelectedId,
		arrivedArchivedId,
		setSpaces,
		thread,
		setThread,
		page,
		setPage,
		pane,
		setPane,
		settingsSection,
		setSettingsSection,
		addingDesk,
		setAddingDesk,
		addDesk,
		select,
		closePane,
		togglePane,
		newTeammate,
	} = useNavigation();
	/* The work card each teammate has open, by persona: it belongs to them,
	 * so it goes when you leave them and is there again when you come back. */
	const [works, setWorks] = useState<Record<string, OpenWork>>({});
	const workOf = selectedId !== null && selectedId in works ? works[selectedId]! : undefined;
	const closeWork = useCallback((personaId: string) => {
		setWorks((was) => {
			const { [personaId]: _, ...rest } = was;
			return rest;
		});
	}, []);
	/* The right-hand pane: this teammate's threads, beside the
	 * conversation or over it in a window too narrow. */
	const [dockWidth, setDockWidthState] = useState(loadDockWidth);
	const setDockWidth = useCallback((width: number) => setDockWidthState(clampDock(width)), []);
	useSaved(dockWidth, saveDockWidth);
	/* Whether the pane would leave the conversation too narrow to read beside
	 * it. Only this fact is kept, not the width: a drag of the window edge
	 * reports a new width every frame, and a number would draw the whole app
	 * for each of them. */
	const [paneOverlays, setPaneOverlays] = useState(false);
	/* A narrow window keeps the pane and shows the rail as faces only, open
	 * or closed from the titlebar; there is no dragging it wider there. */
	const narrow = useNarrow();
	const dockWidthRef = useRef(dockWidth);
	dockWidthRef.current = dockWidth;
	const measured = useRef<() => void>(() => {});
	/* The conversation's column is measured wherever it stands now: the
	 * welcome takes its place in an empty room and a first teammate brings it
	 * back as a new element, so the watch moves with it. Watching the one
	 * that left read its width as nothing, and the pane lay over a wide
	 * window from then on (task-308). A column not laid out says nothing. */
	const watching = useRef<ResizeObserver | null>(null);
	const mainRef = useCallback((el: HTMLElement | null) => {
		watching.current?.disconnect();
		watching.current = null;
		if (el === null) return;
		const measure = () => {
			if (!el.isConnected || el.clientWidth === 0) return;
			setPaneOverlays(dockOverlays(el.clientWidth, dockWidthRef.current));
		};
		measured.current = measure;
		watching.current = new ResizeObserver(measure);
		watching.current.observe(el);
	}, []);
	// The pane's own width is the other half of the sum.
	// biome-ignore lint/correctness/useExhaustiveDependencies: the measure reads the width through dockWidthRef; this re-runs it.
	useLayoutEffect(() => measured.current(), [dockWidth]);
	/* The conversation's menu, the one right-hand pane. On a wide window it
	 * stays open beside the conversation until it is closed, and the window
	 * remembers; where it would leave the conversation too narrow it lies over
	 * it for a moment instead, and that is never remembered (A5). */
	// A page waiting on arrival (Edit on another desk's teammate) opens the menu it lives in.
	const [menuOpen, setMenuOpen] = useState(() => loadMenuOpen() || page !== null);
	useEffect(() => saveMenuOpen(menuOpen), [menuOpen]);
	const [slimOpen, setSlimOpen] = useState(() => page !== null);
	// Whether the menu is on screen, for the toggles made before it is worked out: a page set under a hidden menu is opened, not cleared.
	const menuShownRef = useRef(false);
	const slim = useSlimWindow();
	/* The rail: how wide you dragged it, whether it is down to faces, and whether you closed it. */
	const [railSize, setRailSize] = useRailSize();
	const toggleRail = useCallback(() => setRailSize((was) => ({ ...was, open: !was.open })), [setRailSize]);
	/* The Search chord, as a count: each press asks the team's search for the caret. */
	const [searchAsk, setSearchAsk] = useState(0);
	/* What the strip's model or effort picker was refused with. The strip
	 * has no room for a sentence, so the conversation says it; a new
	 * teammate is a new conversation, so it goes when the selection does. */
	const [said, setSaid] = useState<string | null>(null);
	// biome-ignore lint/correctness/useExhaustiveDependencies: a change of teammate is what clears it.
	useEffect(() => {
		setSaid(null);
	}, [selectedId]);
	const [focus, setFocus] = useState<{ eventId: string; at: number } | null>(null);
	/* What the inbox pane asks of the conversation beside it: a follow-up in its message box, or the card a held message waits on. */
	const [fromPane, setFromPane] = useState<(FromPane & { personaId: string }) | null>(null);
	const followUp = useCallback((personaId: string, follow: { aboutItem: string; quote: string }) => setFromPane({ personaId, kind: "follow", ...follow, at: Date.now() }), []);
	const goToCard = useCallback((personaId: string, to: string) => setFromPane({ personaId, kind: "card", to, at: Date.now() }), []);
	const askLoop = useCallback((personaId: string, text: string) => setFromPane({ personaId, kind: "loop", text, at: Date.now() }), []);
	// An ask from the pane is for the conversation open when it was made: left
	// standing, coming back to this teammate would hand it over again.
	// biome-ignore lint/correctness/useExhaustiveDependencies: dropped when the conversation shown changes.
	useEffect(() => setFromPane(null), [selectedId]);
	const jobs = useRoomJobs();
	const modelsRevision = useModelsRevision();
	/* The other desks' teammates, for the one rail and its ⌃1–9. */
	const elsewhere = useBackgroundRosters();
	/* Updates at the rail's foot, in the main window: Hotline's own and the
	 * agents' of the desk on screen. A Hotline restart waits on the teammates
	 * of this computer's desk, which the update stops. */
	const restartRoster = useLocalRestartRoster();
	const updates = useRailUpdates(
		chatWindow === null,
		desk?.id ?? null,
		roster,
		desk?.kind === "local" ? roster : (restartRoster ?? []),
		space?.deskIds.includes(LOCAL_DESK) ?? false,
	);

	useEffect(() => {
		wire.connect();
		return wire.onConnection(setConnection);
	}, []);

	useEffect(() => watchLooking(), []);

	useEffect(() => {
		return wire.subscribe<RosterEntry>(
			{ view: "roster" },
			{
				snapshot: (entries) => {
					setRoster(entries);
					setRosterLoaded(true);
				},
				event: (entry) => {
					setRoster((known) => {
						const at = known.findIndex((one) => one.persona.id === entry.persona.id);
						if (at === -1) return [...known, entry];
						const next = known.slice();
						next[at] = entry;
						return next;
					});
				},
				removed: (personaId) =>
					setRoster((known) => known.filter((one) => one.persona.id !== personaId)),
			},
		);
	}, []);

	/* The room's models are asked for once a socket is up, again after a
	 * reconnect, and whenever the room says they changed: a key added on
	 * another seat, a provider's list refreshed, or a filter saved here. */
	// biome-ignore lint/correctness/useExhaustiveDependencies: modelsRevision is the room saying the list changed.
	useEffect(() => {
		if (connection !== "open") return;
		let current = true;
		wire
			.command("models.list", {})
			.then((next) => current && setModels(next))
			.catch(() => current && setModels([]));
		return () => {
			current = false;
		};
	}, [connection, modelsRevision]);

	const selected = roster.find((one) => one.persona.id === selectedId) ?? null;

	const seen = useSeen(selectedId, selected?.latest);

	// Toasts are the main window's: a chat beside it would post each one twice.
	useEffect(() => {
		if (chatWindow === null && desk?.id === activeDeskId()) noticeRoster(roster, { id: desk.id });
	}, [roster, desk?.id]);

	// The dock's badge is the rail's unread count: the rows in bold, counted,
	// with those on the desks not on screen.
	const unreadElsewhere = useBackgroundUnread();
	const badge = useMemo(
		() => roster.filter((entry) => unreadOf(entry, selectedId, seen)).length + Object.values(unreadElsewhere).reduce((sum, count) => sum + count, 0),
		[roster, selectedId, seen, unreadElsewhere],
	);
	useEffect(() => {
		if (chatWindow === null) void setBadge(badge);
	}, [badge]);

	// In native fullscreen the traffic lights leave with the menu bar, and
	// the rail's gutter for them goes too (index.css).
	useEffect(() => {
		if (platform() !== "macos") return;
		return watchWindowShape(({ fullscreen }) => {
			document.documentElement.toggleAttribute("data-fullscreen", fullscreen);
		});
	}, []);

	const name = selected?.persona.name ?? null;
	useEffect(() => {
		setWindowTitle(name);
	}, [name]);

	useEffect(() => {
		if (selectedId !== null && roster.length > 0 && !roster.some((one) => one.persona.id === selectedId)) {
			setSelectedId(null);
		}
	}, [roster, selectedId, setSelectedId]);

	// A clicked toast is a teammate asking to be looked at; the shell has
	// already raised the window.
	// One from a desk not on screen opens that desk on that teammate.
	useEffect(
		() =>
			chatWindow !== null ? undefined : listenToastClicks((payload) => {
				const { deskId, personaId } = toastTarget(payload);
				if (deskId === "space") switchSpace(personaId);
				else if (deskId !== null || !multiple) select(personaId, deskId ?? undefined);
			}),
		[select, multiple],
	);

	/* The menu lies over the conversation in a window too narrow for both. */
	const menuOverlays = slim || paneOverlays;
	const showMenu = useCallback(
		(open: boolean) => {
			if (menuOverlays) setSlimOpen(open);
			else setMenuOpen(open);
		},
		[menuOverlays],
	);
	/* A page of the menu opens the menu on it; Back on it is the menu. */
	const openPage = useCallback(
		(next: MenuPage) => {
			setPane(null);
			setPage(next);
			showMenu(true);
		},
		[setPane, setPage, showMenu],
	);
	/* The teammate's Settings page, or its Schedules page; the chord closes the first page again, and from a page under it goes to the first. */
	const toggleSettings = useCallback(
		(schedules = false) => {
			if (selectedId === null) return;
			if (onSettingsFirst(page) && !schedules && menuShownRef.current) setPage(null);
			else openPage(schedules ? { kind: "settings", section: "schedules" } : { kind: "settings" });
		},
		[selectedId, page, setPage, openPage],
	);
	/* The name pill: the teammate's Settings page in the menu, opening the menu on it, or switching to it from where the menu is, a page under Settings included. */
	const openSettingsPage = useCallback(() => {
		if (!onSettingsFirst(page)) openPage({ kind: "settings" });
		else showMenu(true);
	}, [page, openPage, showMenu]);
	/* A pick in a menu lying over the conversation puts the menu away, so what was picked is seen. */
	const pickedFromMenu = useCallback(() => {
		if (menuOverlays) setSlimOpen(false);
	}, [menuOverlays]);
	/* A table, a block of code or a diagram from a message opens over the whole window. */
	const [full, setFull] = useState<FullObject | null>(null);
	const closeFull = useCallback(() => setFull(null), []);
	/* An object open belongs to the conversation it came from: another
	 * teammate, or a thread or pane in its place, puts it away. */
	// biome-ignore lint/correctness/useExhaustiveDependencies: the teammate, the thread and the pane are what end it.
	useEffect(() => {
		setFull(null);
	}, [selectedId, pane, thread]);
	/* A thread opens in the conversation's place, in one press, from
	 * anywhere; a teammate's conversation is that teammate, opened. */
	const openThread = useCallback(
		(open: ThreadRef) => {
			if (open.thread.kind === "dm") {
				select(open.thread.key);
				setThread(null);
				if (open.eventId !== undefined) setFocus({ eventId: open.eventId, at: Date.now() });
			} else {
				setPane(null);
				setThread(open);
			}
			pickedFromMenu();
		},
		[select, setThread, setPane, pickedFromMenu],
	);
	/* The conversation back in the thread's place. */
	const backToConversation = useCallback(() => {
		setThread(null);
		pickedFromMenu();
	}, [setThread, pickedFromMenu]);
	const openThreadList = useCallback(() => openPage({ kind: "threads" }), [openPage]);
	/* One inbox item, on the menu's inbox page. */
	const openInboxItem = useCallback((item: string) => openPage({ kind: "inbox", item }), [openPage]);
	/* A thread of another teammate's, opened from an item: in the place of that teammate's conversation. */
	const openTeammateThread = useCallback(
		(personaId: string, open: ThreadRef) => {
			select(personaId);
			setThread(open);
			pickedFromMenu();
		},
		[select, setThread, pickedFromMenu],
	);

	/* A card in Needs you from another conversation: its teammate, on its desk, and the thread it is in where the window stays on this one. */
	const openAsk = useCallback(
		(ask: DeskAsk) => {
			if (ask.thread.kind !== "dm" && ask.deskId === activeDeskId()) openTeammateThread(ask.personaId, { thread: ask.thread });
			else {
				select(ask.personaId, ask.deskId);
				if (ask.deskId === activeDeskId()) setThread(null);
			}
		},
		[openTeammateThread, select, setThread],
	);

	/* A turn's path and steps are a page of the menu: its caption opens it
	 * there, and pressed again with that turn open, it goes back to the menu. */
	const toggleWorkPane = useCallback(
		(personaId: string, blockId: string | null) => {
			if (page?.kind === "path" && page.personaId === personaId && page.blockId === blockId && menuShownRef.current) setPage(null);
			else openPage({ kind: "path", personaId, blockId });
		},
		[page, setPage, openPage],
	);
	/* These two are handed down to the rows of the conversation, and a row
	 * is drawn again when it is handed something new: made here once, not in
	 * the markup on every render, or each roster update draws every row. */
	const toggleSelectedWork = useCallback(
		(blockId: string | null) => {
			if (selectedId !== null) toggleWorkPane(selectedId, blockId);
		},
		[selectedId, toggleWorkPane],
	);
	const openProviders = useCallback(() => {
		setSettingsSection("providers");
		setPane("settings");
	}, [setSettingsSection, setPane]);
	/* A command left running opens in the card over the composer's foot;
	 * pressed again with it open, the card closes. */
	const openWork = useCallback(
		(work: OpenWork) => {
			const was = works[work.personaId];
			if (was !== undefined && sameWork(was, work)) closeWork(work.personaId);
			else setWorks((all) => ({ ...all, [work.personaId]: work }));
		},
		[works, closeWork],
	);

	/* The rail's menu has no room for a sentence, so a refused pin, move, lead or
	 * remove is said where the model picker's refusal is: by the conversation, or
	 * the thread, on screen. The roster's next rows carry each place, pin and lead,
	 * so nothing moved and nothing needs undoing; what was refused is said, so a
	 * press on a desk that is away does not look as if it did nothing. */
	const sayRefused = useCallback((words: string) => (error: unknown) => setSaid(`${words}. ${error instanceof Error ? error.message : String(error)}`), []);

	/* A teammate on another desk is pinned and removed on its own desk. */
	const pinTeammate = useCallback(
		async (personaId: string, slot: number | null, deskId?: string) => {
			const params = slot === null ? { id: personaId } : { id: personaId, slot };
			try {
				if (deskId === undefined) await wire.command("persona.pin", params);
				else await wireFor(deskId).command("persona.pin", params);
			} catch (error) {
				sayRefused(slot === null ? "Couldn't unpin teammate" : "Couldn't pin teammate")(error);
			}
		},
		[sayRefused],
	);

	const arrangeTeam = useCallback(
		async (personaIds: string[], deskId?: string) => {
			try {
				if (deskId === undefined) await wire.command("persona.arrange", { ids: personaIds });
				else await wireFor(deskId).command("persona.arrange", { ids: personaIds });
			} catch (error) {
				// A desk whose core predates the order refuses it too; the list stays as it was.
				sayRefused("Couldn't move teammate")(error);
			}
		},
		[sayRefused],
	);

	const leadTeammate = useCallback(
		async (personaId: string, lead: boolean, deskId?: string) => {
			const params = lead ? { id: personaId } : {};
			try {
				if (deskId === undefined) await wire.command("persona.lead", params);
				else await wireFor(deskId).command("persona.lead", params);
			} catch (error) {
				sayRefused("Couldn't change the lead")(error);
			}
		},
		[sayRefused],
	);

	const removeTeammate = useCallback(
		async (personaId: string, name: string, deskId?: string) => {
			// The desk is the one the teammate was on when asked about, whatever is on screen by the answer.
			const on = deskId ?? activeDeskId();
			const there = on === activeDeskId() ? undefined : spaceDesks().find((desk) => desk.id === on);
			if (!(await confirmRemove(name, there && deskTagName(there, linkNames))) || !spaceDesks().some((desk) => desk.id === on)) return;
			try {
				if (on !== activeDeskId() && on !== null) {
					await wireFor(on).command("persona.delete", { id: personaId });
					return;
				}
				await wire.command("persona.delete", { id: personaId });
				// Whoever is open by the answer, not whoever was open when asked.
				setSelectedId((open) => (open === personaId ? null : open));
				setSpaces(({ [personaId]: _, ...rest }) => rest);
			} catch (error) {
				// The rail's Remove has no page to say it on; the teammate stays listed.
				sayRefused(`Couldn't remove ${name}`)(error);
			}
		},
		[setSelectedId, setSpaces, sayRefused, linkNames],
	);

	/* Leaves the teammate on screen, or only `personaId` if it is the one, and whatever stood in the conversation's place. */
	const leave = useCallback(
		(personaId?: string) => {
			setSelectedId((open) => (personaId === undefined || open === personaId ? null : open));
			if (personaId === undefined) setPane(null);
		},
		[setSelectedId, setPane],
	);
	const archive = useArchive({ roster, selectedId, arrivedId: arrivedArchivedId, conversationPlace: pane === null, select, leave, sayRefused });

	/* Right-clicking chrome should not offer Reload. Fields and a live
	 * selection keep the system's own menu. A teammate row handles its own. */
	useEffect(() => {
		const suppress = (event: MouseEvent) => {
			const target = event.target as HTMLElement | null;
			if (target?.closest("input, textarea, [data-teammate-row]")) return;
			if (window.getSelection()?.isCollapsed === false) return;
			event.preventDefault();
		};
		document.addEventListener("contextmenu", suppress);
		return () => document.removeEventListener("contextmenu", suppress);
	}, []);

	/* Whether a teammate has ever been made in this room, as `welcome`'s
	 * setUp reads it off the room's stream. A room with a teammate is set up
	 * by definition, so the core is asked only while the roster is empty —
	 * on the first snapshot, after the last teammate is deleted, after a
	 * reconnect — and the answer before stands while the next is on its way.
	 * Null until there is one, so neither screen flashes in ahead of it. */
	const [setUp, setSetUp] = useState<boolean | null>(null);
	const empty = rosterLoaded && roster.length === 0;
	useEffect(() => {
		if (!rosterLoaded) return;
		if (!empty) {
			setSetUp(true);
			return;
		}
		if (connection !== "open") return;
		let current = true;
		wire
			.command("welcome", {})
			.then((state) => current && setSetUp(state.setUp))
			// The welcome reads the same command and says what went wrong.
			.catch(() => current && setSetUp(false));
		return () => {
			current = false;
		};
	}, [rosterLoaded, empty, connection]);
	/* An empty room nobody has set up is the welcome alone, in a bare
	 * window; until the core has said which room this is, it is that bare
	 * window with nothing in it yet. */
	/* Another desk's teammates in the window are a room to be in, with its
	 * rail, whether or not this desk has been set up. */
	const welcome = !multiple && empty && setUp !== true && Object.values(elsewhere).every((entries) => entries.length === 0);
	/* Stay on the original desk for the Space decision. The welcome screen
	 * has no team yet: its Connect still opens the remote team directly. */
	const deskAdded = useCallback(
		(deskId: string) => {
			setAddingDesk(welcome ? false : { review: deskId });
			if (welcome && deskId !== activeDeskId()) setActiveDesk(deskId);
		},
		[setAddingDesk, welcome],
	);
	const call = useCall();
	const callState = useCallSnapshot(call);
	const callPhase = callState.phase;
	const calling = call !== null && callPhase !== "ended";
	const { available: voice, directCalls } = useVoiceSupport(connection);
	const nameOf = useCallback((personaId: string) => roster.find((one) => one.persona.id === personaId)?.persona.name, [roster]);
	const personaOf = useCallback((personaId: string) => roster.find((one) => one.persona.id === personaId)?.persona, [roster]);
	const callTeammate = useCallback(
		(entry: RosterEntry) =>
			void startCall(nameOf, { personaId: entry.persona.id, name: entry.persona.name, avatarHash: entry.persona.avatar?.hash }),
		[nameOf],
	);

	/* The menu, beside the conversation or the thread in its place, while a
	 * teammate is on screen and it is open. */
	const menuShown = selected !== null && pane === null && (menuOverlays ? slimOpen : menuOpen);
	menuShownRef.current = menuShown;
	/* The count key opens the menu and closes it, page and all. */
	const toggleMenu = () => {
		if (menuShown) {
			showMenu(false);
			setPage(null);
			return;
		}
		showMenu(true);
		// Opened from the key, focus goes to the menu's first row once it is drawn.
		requestAnimationFrame(() => document.querySelector<HTMLElement>(`#${MENU_ID} .menu-row, #${MENU_ID} .menu-back`)?.focus());
	};
	/* Where the thread in the conversation's place puts its verbs: under the menu's tree, while the menu shows it. */
	const [verbsSlot, setVerbsSlot] = useState<HTMLDivElement | null>(null);

	useWindowHotkeys({
		roster,
		elsewhere,
		selectedId,
		selected,
		pane,
		setPane,
		thread,
		backToConversation,
		page,
		setPage,
		menuShown,
		closeMenu: () => showMenu(false),
		workOf,
		closeWork,
		select,
		closePane,
		togglePane,
		newTeammate,
		toggleSettings,
		toggleRail,
		setSearchAsk,
		setSettingsSection,
		calling,
		voice,
		directCalls,
		nameOf,
		callTeammate,
	});
	/* A narrow window has room for faces beside the pane and no more. */
	const faces = narrow || railSize.compact;
	/* Settings' sections have no faces to fall back to: they stand at the
	 * names' width, and at the narrowest of it in a narrow window. */
	const settingsWidth = narrow ? RAIL_MIN : railSize.width;
	/* What the rail's slot holds while open: Settings' sections, the faces, or the rail as dragged. */
	const railWidth = pane === "settings" ? settingsWidth : faces ? RAIL_FACES : railSize.width;
	/* Settings' sections are the only way round settings, so they stay out
	 * whatever the team's rail was left at, and have no key to hide them. */
	const railShown = (railSize.open && chatWindow === null) || pane === "settings";
	/* A command's card shows only on its own teammate's conversation: not over
	 * Settings or another pane, and not on a teammate who has none open. */
	const workCard = (entry: RosterEntry, open: OpenWork) =>
		open.processId !== undefined ? (
			<ProcessWork
				key={`process-${entry.persona.id}-${open.processId}`}
				personaId={entry.persona.id}
				processId={open.processId}
				process={entry.session.processes?.find((process) => process.id === open.processId)}
				onClose={() => closeWork(entry.persona.id)}
			/>
		) : null;


	// A call to a teammate is the conversation's inset card, or a strip atop
	// a pane with no conversation. A call to the desk grows out of the rail's
	// dock, whose key places it; with the rail closed or showing Settings it
	// is the strip too, and the key is the title bar's.
	const teamSearch = (placement: "above" | "beside" | "below") => (
		<TeamSearch
			roster={roster}
			selectedId={pane === null ? selectedId : null}
			placement={placement}
			ask={searchAsk}
			onPick={(personaId, eventId) => {
				select(personaId);
				if (eventId !== undefined) setFocus({ eventId, at: Date.now() });
			}}
		/>
	);
	const conversationShown = pane === null && selected !== null;
	const teamRail = railSize.open && pane !== "settings";
	const deskCalling = call !== null && call.target === undefined;
	// A failure needs its sentence and choice: use the pane when the rail is faces only.
	const deskInRail = deskCalling && teamRail && !(faces && callState.turnByTurnOffered);
	const callBar = call === null || deskInRail ? undefined : (
		<CallBar
			call={call}
			names={nameOf}
			roster={roster}
			onOpenTeammate={(personaId) => select(personaId, call.deskId ?? undefined)}
			bare={conversationShown && call.target?.personaId === selected?.persona.id}
		/>
	);
	const deskCallKey = (className?: string) => (
		<DeskCallKey call={call} available={voice} onCall={() => void startCall(nameOf)} {...(className !== undefined ? { className } : {})} />
	);
	const settingsKey = (className: string) => (
		<button
			type="button"
			className={className}
			title={`Settings (${chordKeys("settings")})`}
			aria-label="Settings"
			aria-pressed={pane === "settings"}
			onClick={() => togglePane("settings")}
		>
			<SettingsIcon />
		</button>
	);
	return (
		<div className="flex h-full flex-col">
			{welcome && pane === null ? (
				<Titlebar bare />
			) : (
				<FlushChrome
					rail={{ open: railShown, onToggle: toggleRail, key: pane !== "settings" && chatWindow === null, updates: updates.shown ? updates.count : 0 }}
					width={railWidth}
					search={teamSearch("below")}
				/>
			)}
			{platform() === "linux" && <WindowEdges />}
			<ServerFiles />
			{chatWindow === null && <ComputerActivity />}
			{welcome && pane === null ? (
				// A room never set up is the welcome alone: no rail, nothing to pick in it yet.
				<div className="flex min-h-0 flex-1 p-2 pt-0">
					{setUp === false && (
						<Welcome models={models} onCreated={select} onConnectServer={desk?.kind === "local" ? () => addDesk() : null} />
					)}
				</div>
			) : (
			<div className="flex min-h-0 flex-1">
			{/* The rail's slot slides to nothing when the rail closes, and back:
			 * its 8px from the window's edge goes with it, so a closed rail
			 * leaves the pane flush with the window. */}
			<div className="rail-slot" style={{ width: railShown ? railWidth + 16 : 0 }} inert={!railShown}>
			{pane === "settings" ? (
				<Suspense fallback={null}>
					<SettingsRail
						section={settingsSection}
						onSection={setSettingsSection}
						onBack={closePane}
						onDesk={(deskId) => openOnDesk(deskId, { pane: "settings", section: settingsSection })}
						onAddDesk={() => addDesk()}
						width={settingsWidth}
					/>
				</Suspense>
			) : (
			<Rail
				models={models}
				entries={roster}
				loaded={rosterLoaded}
				selectedId={selectedId}
				seen={seen}
				onSelect={select}
				elsewhere={elsewhere}
				onEdit={(id, deskId) => {
					if (deskId !== undefined) {
						openOnDesk(deskId, { personaId: id, settings: true });
						return;
					}
					select(id);
					openPage({ kind: "settings" });
				}}
				onArchive={(id, name, deskId) => void archive.archive(id, name, deskId)}
				onDelete={(id, name, deskId) => void removeTeammate(id, name, deskId)}
				archived={archive.archived}
				archivedOpenId={archive.openId}
				{...(chatWindow === null ? { onOpenArchived: archive.show } : {})}
				onRestoreArchived={(id, name, deskId) => void archive.restore(id, name, deskId)}
				onDeleteArchived={(id, name, deskId) => void removeTeammate(id, name, deskId)}
				onPin={(id, slot, deskId) => void pinTeammate(id, slot, deskId)}
				onArrange={(ids, deskId) => void arrangeTeam(ids, deskId)}
				onLead={(id, lead, deskId) => void leadTeammate(id, lead, deskId)}
				onNew={newTeammate}
				width={faces ? RAIL_FACES : railSize.width}
				compact={faces}
				settings={settingsKey("rail-settings-key")}
				search={teamSearch(faces ? "beside" : "above")}
				deskKey={deskCallKey()}
				deskCard={deskInRail && call !== null ? <DeskCallCard call={call} roster={roster} compact={faces} /> : undefined}
				updates={chatWindow === null ? <RailUpdates model={updates} compact={faces} /> : undefined}
			/>
			)}
			</div>
			{!narrow && railShown && <RailEdge size={railSize} onSize={setRailSize} />}

			<main ref={mainRef} className="@container flex min-w-0 flex-1 flex-col gap-0">
				{rosterLoaded && (
					<LeadPrompt deskId={desk?.id ?? ""} roster={roster} deskCalling={deskCalling} onLead={(id) => void leadTeammate(id, true)} />
				)}
				{/* A pane with no conversation has no band of its own to hang the call from. */}
				{!conversationShown && callBar}
				{/* Settings stands where the pane would, so nothing in it opens there. */}
				<Speakers.Provider value={personaOf}>
				<OpenFull.Provider value={pane === "settings" ? null : setFull}>
				{/* What holds the conversation, or a thread in its place, and the menu:
				 * the count key stands once in its top-right corner, over whichever
				 * band is there, and stays put as the menu opens and closes (MenuKey). */}
				<div className="menu-key-host relative flex min-h-0 min-w-0 flex-1" data-menu-open={menuShown || undefined}>
				{pane === null && selected !== null && <MenuKey entry={selected} roster={roster} current={threadKey(thread)} open={menuShown} onToggle={toggleMenu} />}
				{pane === "settings" ? (
					<Suspense fallback={null}>
						<Settings
							section={settingsSection}
							onSection={setSettingsSection}
							addingDesk={addingDesk}
							onAddDesk={addDesk}
							onDesksBack={() => setAddingDesk(false)}
							onDeskAdded={deskAdded}
							team={roster.map((entry) => ({ ...entry.persona, ...(entry.always !== undefined ? { always: entry.always } : {}) }))}
							onOpenTeammate={(personaId) => {
								closePane();
								select(personaId);
								openPage({ kind: "settings" });
							}}
						/>
					</Suspense>
				) : pane === "new-teammate" ? (
					<NewTeammate
							models={models}
							onCreated={select}
							onClose={closePane}
							onDesk={(deskId) => openOnDesk(deskId, { pane: "new-teammate" })}
							onProviders={openProviders}
						/>
				) : selected !== null && thread !== null ? (
					<ThreadPlace.Provider
						value={{
							verbs: menuShown && page === null ? verbsSlot : null,
						}}
					>
						<ThreadPage
							key={`${selected.persona.id} ${thread.thread.kind}:${thread.thread.key}`}
							open={thread}
							entry={selected}
							roster={roster}
							onOpen={openThread}
							onBack={backToConversation}
							onOpenInboxItem={openInboxItem}
							said={said}
						/>
					</ThreadPlace.Provider>
				) : selected ? (
					<Conversation
						key={selected.persona.id}
						entry={selected}
						onCall={directCalls ? () => callTeammate(selected) : undefined}
						onHangUp={calling && call?.target?.personaId === selected.persona.id ? closeCall : undefined}
						callBar={callBar}
						onProviders={openProviders}
						roster={roster}
						said={said}
						focus={focus}
						onOpenThread={openThread}
						onOpenThreadList={openThreadList}
						onOpenInboxItem={openInboxItem}
						onOpenAsk={chatWindow === null ? openAsk : undefined}
						onOpenWork={toggleSelectedWork}
						workOpen={page?.kind === "path" && page.personaId === selected.persona.id ? page.blockId : undefined}
						{...(fromPane?.personaId === selected.persona.id ? { fromPane } : {})}
						pill={<NamePill entry={selected} title={selected.persona.name} line={conversationLine(connection, selected, calm, unpaired, awayName, behind)} reconnecting={!unpaired && !behind && calm === "reconnecting"} hint="Settings" onPress={openSettingsPage} models={models} />}
						{...(workOf !== undefined ? { dock: workCard(selected, workOf) } : {})}
					/>
				) : archive.open !== null ? (
					<ArchivedConversation key={archive.open.persona.id} teammate={archive.open} roster={roster} onRestore={() => archive.reopen(archive.open?.persona.id ?? "")} />
				) : empty ? (
					<EmptyRoom onNew={newTeammate} />
				) : (
					<div className="pane">
						<Band>
							<span />
						</Band>
						<div className="flex flex-1 flex-col items-center justify-center gap-4 px-6 pb-10">
							<p className="text-center text-ink-3">{rosterLoaded ? "Pick a teammate on the left." : ""}</p>
						</div>
					</div>
				)}
					{menuShown && selected !== null && (
						<MenuPane
							entry={selected}
							roster={roster}
							current={threadKey(thread)}
							width={dockWidth}
							onWidth={setDockWidth}
							overlay={menuOverlays}
							verbsSlot={setVerbsSlot}
							models={models}
							onSaid={setSaid}
							onConversation={backToConversation}
							onThread={(row) => {
								if (row.open !== undefined) openThread(row.open);
							}}
							onOpenThread={openThread}
							onProcess={(processId) => {
								pickedFromMenu();
								setThread(null);
								openWork({ personaId: selected.persona.id, blockId: null, processId });
							}}
							onAllThreads={openThreadList}
							onSearch={() => openPage({ kind: "search" })}
							onFiles={() => openPage({ kind: "files" })}
							// The Agent row opens the one Agent page, on the agent in use (owner, 2026-12-09).
							onAgent={() => openPage({ kind: "model" })}
							onSettings={() => openPage({ kind: "settings" })}
							page={
								page === null ? undefined : (
									<MenuPageView
										key={selected.persona.id}
										page={page}
										entry={selected}
										roster={roster}
										jobs={jobs.filter((job) => job.personaId === selected.persona.id)}
										models={models}
										onPage={openPage}
										onBack={() => setPage(pageBack(page))}
										onSaid={setSaid}
										onProviders={openProviders}
										onOpenThread={openThread}
										onOpenTeammateThread={openTeammateThread}
										onFollowUp={(follow) => {
											setThread(null);
											followUp(selected.persona.id, follow);
										}}
										onGoToCard={(to) => {
											setThread(null);
											goToCard(selected.persona.id, to);
										}}
										onAskLoop={(text) => {
											setThread(null);
											askLoop(selected.persona.id, text);
										}}
										onDeleted={() => {
											setSelectedId(null);
											setPage(null);
										}}
									/>
								)
							}
						/>
					)}
				{full !== null && <FullView object={full} onClose={closeFull} />}
				<RemoteBrowser roster={roster} />
				</div>
				</OpenFull.Provider>
				</Speakers.Provider>
			</main>
			</div>
			)}
		</div>
	);
}



