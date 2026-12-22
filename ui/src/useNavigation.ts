import { spaceDesks } from "./spaces";
import { useCallback, useEffect, useRef, useState, type SetStateAction } from "react";
import type { ThreadRef } from "./components/Transcript";
import type { MenuPage } from "./menu";
import type { SettingsSection } from "./components/Settings";
import { chatWindow } from "./chatWindow";
import { activeDeskId, deskKey, setActiveDesk } from "./desks";

export type DeskTarget = { deskId: string; name: string };
export type DeskSetup = boolean | DeskTarget | { review: string };

/** What stands in the conversation's place: a room-wide pane, or nothing. */
export type Pane = "settings" | "new-teammate" | null;

/**
 * What the window opens on when it next shows a desk: the pane, and whether
 * the teammate's Settings page is open in its menu. Set by `openOnDesk` just
 * before the window remounts on another desk, and spent by that mount.
 */
let arriving: { deskId?: string; pane: Pane; settings: boolean; section?: SettingsSection; archivedId?: string } = { pane: null, settings: false };

/**
 * Opens something on another desk: a teammate picked in the rail, its pane,
 * an archived one's conversation, or the new-teammate pane there. The rail lists every desk's teammates
 * (BRO-178), and the screen follows the teammate: its desk becomes the one
 * the window talks to, and nothing needs switching by hand.
 */
export function openOnDesk(deskId: string, open: { personaId?: string; pane?: Pane; settings?: boolean; section?: SettingsSection; archivedId?: string }) {
	if (chatWindow !== null) return;
	if (open.pane !== "settings" && !spaceDesks().some((one) => one.id === deskId)) return;
	if (open.personaId !== undefined) {
		try {
			localStorage.setItem(deskKey(SELECTED_KEY, deskId), open.personaId);
		} catch {
			// Private mode: the desk opens on whoever it had open.
		}
	}
	// An archived one is read with nobody picked.
	if (open.archivedId !== undefined) saveSelected(null, deskId);
	arriving = { deskId, pane: open.pane ?? null, settings: open.settings ?? false, ...(open.section === undefined ? {} : { section: open.section }), ...(open.archivedId === undefined ? {} : { archivedId: open.archivedId }) };
	setActiveDesk(deskId);
}

/**
 * Where the window stands: the teammate open, the pane in the
 * conversation's place, Settings' section, and what each teammate's screen
 * has open beside its conversation.
 */
export function useNavigation() {
	const deskId = activeDeskId();
	const arrival = arriving.deskId === deskId ? arriving : undefined;
	const [selectedId, setSelectedId] = useState<string | null>(loadSelected);
	const [arrivedArchivedId] = useState(arrival?.archivedId ?? null);
	/* What each teammate's screen has open: a thread, and the page open in
	 * its menu. Like the work card below it belongs to them, so leaving a
	 * teammate and coming back finds their screen as it was, and another
	 * teammate's as theirs was. */
	const [spaces, setSpaces] = useState<Record<string, Space>>(() => {
		const id = loadSelected();
		return arrival?.settings && id !== null ? { [id]: { ...NO_SPACE, page: { kind: "settings" } } } : {};
	});
	const selectedRef = useRef(selectedId);
	selectedRef.current = selectedId;
	const shapeSpace = useCallback((change: (was: Space) => Partial<Space>) => {
		const personaId = selectedRef.current;
		if (personaId === null) return;
		setSpaces((all) => {
			const was = all[personaId] ?? NO_SPACE;
			return { ...all, [personaId]: { ...was, ...change(was) } };
		});
	}, []);
	const space = (selectedId !== null ? spaces[selectedId] : undefined) ?? NO_SPACE;
	const thread = space.thread;
	const page = space.page;
	const setThread = useCallback(
		(next: SetStateAction<ThreadRef | null>) => shapeSpace((was) => ({ thread: typeof next === "function" ? next(was.thread) : next })),
		[shapeSpace],
	);
	const setPage = useCallback(
		(next: SetStateAction<MenuPage | null>) => shapeSpace((was) => ({ page: typeof next === "function" ? next(was.page) : next })),
		[shapeSpace],
	);
	const [pane, setPane] = useState<Pane>(() => arrival?.pane ?? null);
	useEffect(() => {
		arriving = { pane: null, settings: false };
	}, []);
	const [settingsSection, showSection] = useState<SettingsSection>(() => arrival?.section ?? "general");
	/* Add a desk, a page under Settings › Devices (task-606), as Pair a relay is
	 * under Connection: the settings rail stays, and its way back is to Devices. Like
	 * Connection's pages it is left behind when another section or the pane is. */
	const [addingDesk, setAddingDesk] = useState<DeskSetup>(false);
	const setSettingsSection = useCallback((section: SettingsSection) => {
		setAddingDesk(false);
		showSection(section);
	}, []);
	/** Opens Settings › Devices › Add a desk, from settings or from the welcome. */
	const addDesk = useCallback((target?: DeskTarget) => {
		showSection("desks");
		setAddingDesk(target ?? true);
		setPane("settings");
	}, []);

	useEffect(() => {
		saveSelected(selectedId, deskId);
	}, [selectedId, deskId]);

	/* A teammate on another desk opens there: the window follows it. */
	const select = useCallback((personaId: string, deskId?: string) => {
		if (deskId !== undefined && deskId !== activeDeskId()) {
			openOnDesk(deskId, { personaId });
			return;
		}
		selectedRef.current = personaId;
		setSelectedId(personaId);
		setAddingDesk(false);
		setPane(null);
	}, []);

	const closePane = useCallback(() => {
		setAddingDesk(false);
		setPane(null);
	}, []);
	const togglePane = useCallback(
		(id: Exclude<Pane, null>) => {
			if (pane === id) {
				closePane();
				return;
			}
			setAddingDesk(false);
			setPane(id);
		},
		[pane, closePane],
	);
	// Start on the desk the person is looking at. The picker only offers its peers.
	const newTeammate = useCallback(() => togglePane("new-teammate"), [togglePane]);

	return {
		selectedId,
		setSelectedId,
		/** The archived teammate this desk was opened on, picked in the rail from another. */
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
	};
}

/** The open teammate survives a reload, which is what makes the tape
 * subscribe able to race wire.connect() — see watchWhenOpen in tape.ts. */
const SELECTED_KEY = "hotline.rail.selected";

/* A chat in a window of its own opens on its teammate, and what it opens after is not saved. */
let chatSelected: string | null = chatWindow?.personaId ?? null;

function loadSelected(): string | null {
	if (chatWindow !== null) return chatSelected;
	try {
		const id = localStorage.getItem(deskKey(SELECTED_KEY));
		return id !== null && id !== "" ? id : null;
	} catch {
		return null;
	}
}

function saveSelected(id: string | null, deskId: string | null): void {
	if (chatWindow !== null) {
		chatSelected = id;
		return;
	}
	try {
		if (id === null) localStorage.removeItem(deskKey(SELECTED_KEY, deskId));
		else localStorage.setItem(deskKey(SELECTED_KEY, deskId), id);
	} catch {
		// Quota, private mode.
	}
}

/** What a teammate's screen has open: a thread, and the page open in its menu. */
type Space = { thread: ThreadRef | null; page: MenuPage | null };
const NO_SPACE: Space = { thread: null, page: null };
