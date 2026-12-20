import { type KeyboardEvent, type ReactNode, useEffect, useRef, useState } from "react";
import type { DeskSetup, DeskTarget } from "../useNavigation";
import { appVersion, watchUpdates } from "../native";
import { chordKeys } from "../chords";
import {
	ArrowLeftIcon,
	BackupIcon,
	ComputerIcon,
	DesksIcon,
	InboxIcon,
	InfoIcon,
	KeyboardIcon,
	LockIcon,
	SettingsIcon,
	SkillsIcon,
	SparkleIcon,
	ToolsIcon,
	UpDownIcon,
	UpdatesIcon,
	VoiceIcon,
} from "../icons";
import { useRoomSettings } from "../room";
import { MenuButton, type MenuEntry } from "../ui/Menu";
import { Refusal, refused, type Refused } from "../ui/Refusal";
import { wire } from "../wire";
import { AboutSection } from "./About";
import { SecretsSection } from "./Secrets";
import { ShortcutsSection } from "./Shortcuts";
import { SkillsSection } from "./Skills";
import { UpdatesSection } from "./UpdatesSection";
import { phoneRows } from "./Phones";
import { useRemoteAccess } from "./remoteAccess";
import { DesksSection } from "./DesksSection";
import { AddDesk } from "./AddDesk";
import { type Desk, LOCAL_DESK, useActiveDesk, useDesks, wireFor } from "../desks";
import { switchSpace, useActiveSpace, useSpaceDesks, useSpaceMembers, useSpaces } from "../spaces";
import { deskTagName, shortDeskName, useLinkNames } from "../deskLinks";
import { remoteKind, useRemoteKind } from "../deskWords";
import { Group, type Scope } from "./settings/Group";
import { SettingsPage } from "./settings/Page";
import { Row } from "./settings/Rows";
import { ComputerWord, computerWord } from "./settings/format";
import { ComputerSection } from "./settings/Computer";
import { GeneralSection } from "./settings/General";
import { BackupSection, backsUpHere } from "./settings/Backup";
import { InboundSection } from "./settings/Inbound";
import { ProvidersSection } from "./settings/Providers";
import { type TeamMember, ToolsSection } from "./settings/Tools";
import { VoiceSection } from "./settings/Voice";

export { McpOAuthControls } from "./settings/Tools";

export type SettingsSection =
	| "general"
	| "desks"
	| "providers"
	| "voice"
	| "tools"
	| "skills"
	| "computer"
	| "secrets"
	| "inbound"
	| "remote"
	| "updates"
	| "backup"
	| "shortcuts"
	| "about";

type Glyph = (props: { className?: string }) => ReactNode;

// Keep the original section ids for menus and shortcuts. Remote opens Advanced.
const RAIL: { label: string; items: { id: SettingsSection; title: string; glyph: Glyph }[] }[] = [
	{
		label: "Space",
		items: [{ id: "desks", title: "Space", glyph: DesksIcon }],
	},
	{
		label: "This desk",
		items: [
			{ id: "general", title: "General", glyph: SettingsIcon },
			{ id: "providers", title: "Providers", glyph: SparkleIcon },
			{ id: "voice", title: "Voice", glyph: VoiceIcon },
			{ id: "tools", title: "Tools", glyph: ToolsIcon },
			{ id: "computer", title: "Computers", glyph: ComputerIcon },
			{ id: "skills", title: "Skills", glyph: SkillsIcon },
			{ id: "secrets", title: "Secrets", glyph: LockIcon },
			{ id: "inbound", title: "Inbound", glyph: InboxIcon },
		],
	},
	{
		label: "App",
		items: [
			{ id: "updates", title: "Updates", glyph: UpdatesIcon },
			{ id: "backup", title: "Backup", glyph: BackupIcon },
			{ id: "about", title: "About", glyph: InfoIcon },
		],
	},
];

/**
 * The rail while settings are open: the desk whose settings these are at its
 * head, the pages in their groups, and the dock at its foot carrying the way
 * back where the team's Settings key was. It does not collapse: it is the
 * only way round settings. Settings is a place you go, not a card over the
 * room, so the room steps aside until you come back.
 */
export function SettingsRail({
	section,
	onSection,
	onBack,
	onDesk,
	width,
	onAddDesk,
}: {
	section: SettingsSection;
	onSection(section: SettingsSection): void;
	onBack(): void;
	/** Show another desk's settings: the window moves there, as it does for a teammate (BRO-178). */
	onDesk?: ((deskId: string) => void) | undefined;
	/** The rail's dragged width: settings' menu stands where the rail does. */
	width?: number | undefined;
	/** Opens the pane that pairs another desk, from the desk menu's foot. */
	onAddDesk?: (() => void) | undefined;
}) {
	const desks = useSpaceDesks();
	const here = useActiveDesk();
	const space = useActiveSpace();
	const members = useSpaceMembers();
	const remote = useRemoteAccess(useDesks().some((desk) => desk.id === LOCAL_DESK));
	const spaceName = members?.space.name ?? (space && !space.ungrouped ? space.name : "Space");
	const phones = phoneRows(remote.status?.devices ?? [], members?.devices ?? []).length;
	const total = members?.desks.length ?? desks.length;
	const list = useRef<HTMLDivElement>(null);
	// Up and down walk the pages, as a list does; Tab leaves the rail.
	const walk = (event: KeyboardEvent<HTMLDivElement>) => {
		if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
		const items = [...(list.current?.querySelectorAll<HTMLButtonElement>(".set-rail-item") ?? [])];
		const from = items.indexOf(document.activeElement as HTMLButtonElement);
		if (from < 0) return;
		event.preventDefault();
		const next = items[(from + (event.key === "ArrowDown" ? 1 : -1) + items.length) % items.length];
		next?.focus();
		next?.click();
	};
	return (
		<nav aria-label="Settings" className="rail settings-rail set-rail flex flex-col" style={width !== undefined ? { width } : undefined}>
			<RailSwitch spaceName={spaceName} desks={desks} here={here} onDesk={onDesk} onAddDesk={onAddDesk} />
			{/* biome-ignore lint/a11y/noStaticElementInteractions: the arrows walk the buttons inside; each is its own key. */}
			<div ref={list} className="set-rail-list min-h-0 flex-1 overflow-y-auto px-2 pb-2" onKeyDown={walk}>
				{RAIL.map((group) => (
					<section key={group.label} className="set-rail-group" aria-label={group.label}>
						{group.items.map((one) => (
							<button
								key={one.id}
								type="button"
								className="set-rail-item"
								aria-label={one.id === "desks" ? `${spaceName}, ${total} desks, ${phones} phones` : undefined}
								aria-current={(section === "remote" ? "desks" : section) === one.id ? "true" : undefined}
								onClick={() => onSection(one.id)}
							>
								<one.glyph />
								<span>{one.title}</span>
							</button>
						))}
					</section>
				))}
			</div>
			<SettingsDock section={section} onSection={onSection} onBack={onBack} />
		</nav>
	);
}

/** How a desk is doing, for its dot: a local desk is reachable while the window runs. */
function deskState(desk: Desk): "open" | "connecting" | "unreachable" | "revoked" | "outdated" | "notAdmitted" {
	if (desk.kind === "local") return "open";
	if (desk.state === "outdated" || desk.outdated || desk.needsUpdate) return "outdated";
	return desk.state ?? "open";
}

/**
 * The Hotline each desk runs, as far as this window knows: the local desk is
 * this app's own; a served desk names its version in the hello it sends its
 * owner (`Wire.deskVersion`). None is said for a desk that has not said.
 */
function useDeskVersions(desks: readonly Desk[]): Readonly<Record<string, string>> {
	const remote = desks.filter((desk) => desk.kind === "remote").map((desk) => desk.id).join("\n");
	const [told, setTold] = useState<Readonly<Record<string, string>>>({});
	useEffect(() => {
		const ids = remote === "" ? [] : remote.split("\n");
		const read = () => {
			const next: Record<string, string> = {};
			for (const id of ids) {
				const version = wireFor(id).deskVersion();
				if (version !== null) next[id] = version;
			}
			setTold((was) => (JSON.stringify(was) === JSON.stringify(next) ? was : next));
		};
		const stops = ids.map((id) => wireFor(id).onConnection(read));
		read();
		return () => {
			for (const stop of stops) stop();
		};
	}, [remote]);
	const local = appVersion();
	const versions: Record<string, string> = { ...told };
	for (const desk of desks) if (desk.kind === "local" && local !== "") versions[desk.id] = local;
	return versions;
}

/** What stands at a desk's right in the menu: its version, or why it has none to show. */
function deskAside(desk: Desk, version: string | undefined): string | undefined {
	const state = deskState(desk);
	if (state === "unreachable") return "can't reach";
	if (state === "connecting") return "connecting";
	if (state === "notAdmitted") return "waiting";
	if (state === "revoked") return "revoked";
	if (state === "outdated") return "needs update";
	return version;
}

/** A desk's kind as the switcher says it under its name: this computer's word, or what the desk said it is. */
function kindWord(desk: Desk): string | undefined {
	if (desk.kind === "local") return ComputerWord();
	const kind = remoteKind(desk.id);
	return kind === "server" ? "Server" : kind === "desktop" ? "Desktop" : undefined;
}

/**
 * Whose settings these are, at the head of the settings rail: one key, the
 * Space by its initial and name, and under it the desk whose pages these
 * are with its state dot and kind. It opens one menu: the Spaces, the one
 * open checked, then this Space's desks, each with its state, kind and its
 * version or why it has none, and Add a desk at the foot. Choosing a desk
 * moves the per-desk pages to it; choosing a Space moves the window there.
 * Each desk goes by its short name (`deskTagName`), never its host name.
 */
function RailSwitch({
	spaceName,
	desks,
	here,
	onDesk,
	onAddDesk,
}: {
	spaceName: string;
	desks: readonly Desk[];
	here: Desk | null;
	onDesk: ((deskId: string) => void) | undefined;
	onAddDesk: (() => void) | undefined;
}) {
	const spaces = useSpaces();
	const active = useActiveSpace();
	const names = useLinkNames();
	const versions = useDeskVersions(desks);
	const localName = useSpaceMembers()?.desks.find((desk) => desk.self)?.name;
	const labelFor = (desk: Desk) => (desk.kind === "local" && localName ? shortDeskName(localName) : deskWord(desk, names));
	const lineFor = (desk: Desk) => {
		const name = labelFor(desk);
		const kind = kindWord(desk);
		return kind === undefined || kind === name ? name : `${name} · ${kind}`;
	};
	const entries: MenuEntry[] = [];
	if (spaces.length > 0) {
		entries.push({ kind: "heading", text: "Spaces" });
		for (const space of spaces) {
			const count = space.deskIds.length;
			entries.push({
				kind: "item",
				id: `space:${space.id}`,
				text: space.name,
				detail: `${count} ${count === 1 ? "desk" : "desks"}`,
				icon: <b className="space-initial" aria-hidden="true">{Array.from(space.name)[0]?.toUpperCase()}</b>,
				checked: space === active,
				onSelect: () => {
					if (space !== active) switchSpace(space.id);
				},
			});
		}
		entries.push({ kind: "rule" });
	}
	entries.push({ kind: "heading", text: `Desks in ${spaceName}` });
	for (const desk of desks) {
		const aside = deskAside(desk, versions[desk.id]);
		const kind = kindWord(desk);
		entries.push({
			kind: "item",
			id: desk.id,
			text: labelFor(desk),
			...(kind === undefined || kind === labelFor(desk) ? {} : { detail: kind }),
			icon: <span className="desk-dot" data-state={deskState(desk)} aria-hidden="true" />,
			...(aside === undefined ? {} : { shortcut: aside }),
			checked: desk.id === here?.id,
			disabled: onDesk === undefined && desk.id !== here?.id,
			onSelect: () => {
				if (desk.id !== here?.id) onDesk?.(desk.id);
			},
		});
	}
	if (onAddDesk !== undefined) entries.push({ kind: "rule" }, { kind: "item", id: "add-desk", text: "Add a desk…", onSelect: onAddDesk });
	const line = here ? lineFor(here) : "";
	return (
		<div className="set-rail-head">
			<MenuButton entries={entries} align="start" className="set-switch" label={`Space and desk: ${spaceName}, ${line}`} title="Switch Space or desk">
				<b className="set-switch-tile" aria-hidden="true">{Array.from(spaceName)[0]?.toUpperCase()}</b>
				<span className="set-switch-words">
					<span className="set-switch-space">{spaceName}</span>
					{here && (
						<span className="set-switch-desk">
							<span className="desk-dot" data-state={deskState(here)} aria-hidden="true" />
							<span className="desk-switch-name">{line}</span>
						</span>
					)}
				</span>
				<UpDownIcon className="set-switch-chevron" />
			</MenuButton>
		</div>
	);
}

/**
 * The settings rail's dock, where the team's dock stands and in its
 * material: the way back to the team at the start, the version in the
 * middle (it opens About, and carries a dot when an update is ready), and
 * the shortcuts at the end. It does not scroll with the sections above it.
 */
function SettingsDock({
	section,
	onSection,
	onBack,
}: {
	section: SettingsSection;
	onSection(section: SettingsSection): void;
	onBack(): void;
}) {
	const [updateReady, setUpdateReady] = useState(false);
	useEffect(() => watchUpdates((status) => setUpdateReady(status.available !== null), () => {}), []);

	const version = appVersion();
	const shortcutsChord = chordKeys("shortcuts");
	return (
		<footer className="rail-dock settings-dock">
			<button
				type="button"
				className="settings-dock-back"
				title={`Back (${chordKeys("close")})`}
				aria-label="Back to the team"
				onClick={onBack}
			>
				<ArrowLeftIcon />
			</button>
			<button
				type="button"
				className="settings-dock-version"
				title={updateReady ? "Update ready" : "About Hotline"}
				aria-label={version === "" ? "About Hotline" : `About Hotline, version ${version}`}
				aria-current={section === "about" ? "true" : undefined}
				onClick={() => onSection("about")}
			>
				{version === "" ? "About" : version}
				{updateReady && <span className="rail-foot-dot" aria-hidden="true" />}
			</button>
			<button
				type="button"
				className="settings-dock-shortcuts"
				title={shortcutsChord === "" ? "Keyboard shortcuts" : `Keyboard shortcuts (${shortcutsChord})`}
				aria-label="Keyboard shortcuts"
				aria-current={section === "shortcuts" ? "true" : undefined}
				onClick={() => onSection("shortcuts")}
			>
				<KeyboardIcon />
			</button>
		</footer>
	);
}

/** A desk as settings name it: the local one by the computer's word, capitalised; any other by its short name. */
function deskWord(desk: Desk, names: Readonly<Record<string, string>>): string {
	return desk.kind === "local" ? ComputerWord() : deskTagName(desk, names);
}

/**
 * The room's settings, as a pane in the conversation's place: one page at
 * a time, chosen in the rail, each drawn by the same page, groups and rows
 * (settings/Page.tsx, Group.tsx, Rows.tsx). What a teammate is, is not
 * here; that is the teammate's own pane.
 */
export function Settings({
	section,
	onSection,
	onBack,
	addingDesk = false,
	onAddDesk,
	onDesksBack,
	onDeskAdded,
	team = [],
	onOpenTeammate,
}: {
	section: SettingsSection;
	onSection?: (section: SettingsSection) => void;
	onBack?: () => void;
	/** Add a desk is open in the Devices page's place (task-606). */
	addingDesk?: DeskSetup;
	/** Opens Add a desk under Devices. */
	onAddDesk?: (target?: DeskTarget) => void;
	/** Add a desk's way back, to Devices. */
	onDesksBack?: () => void;
	/** Owner pairing finished; review Space membership separately. */
	onDeskAdded?: (deskId: string) => void;
	/** Who is on the team, to name whom an inbound source may aside, and who takes work unasked, to say what a new tool server reaches. */
	team?: readonly TeamMember[];
	/** Opens a teammate's pane, from a row naming it. */
	onOpenTeammate?: (personaId: string) => void;
}) {
	const settings = useRoomSettings();
	// A refusal belongs to the page whose change was refused: a name refused
	// as General is left is said on General when it is opened again, never on
	// Computer, and Computer's on Computer.
	const [refusal, setRefusal] = useState<{ section: SettingsSection; refused: Refused } | null>(null);
	const scope = useScope();
	const here = useActiveDesk();
	const names = useLinkNames();
	const kind = useRemoteKind(here?.id);
	const space = useActiveSpace();

	/** Sends one change, and answers whether the desk took it, so a field can put back what the room still has. */
	const patch = (on: SettingsSection, words: string, patch: Record<string, unknown>): Promise<boolean> => {
		setRefusal(null);
		return wire.command("settings.update", { patch }).then(
			() => true,
			(error: unknown) => {
				setRefusal({ section: on, refused: refused(words, error) });
				return false;
			},
		);
	};
	const refusalOn = (on: SettingsSection) => (refusal?.section === on ? <Refusal {...refusal.refused} /> : null);
	const general = (words: string, change: Record<string, unknown>) => patch("general", words, change);
	const computer = (words: string, change: Record<string, unknown>) => patch("computer", words, change);

	switch (section) {
		case "general":
			return (
				<GeneralSection
					personName={settings.personName}
					onPersonName={(name) => general("Couldn't save your name", { personName: name })}
					accent={settings.accent}
					onAccent={(accent) => general("Couldn't change the accent", { accent: accent === "mint" ? null : accent })}
					idleHours={settings.chapterIdleHours}
					defaultBackendId={settings.defaultBackendId}
					defaultModelId={settings.defaultModelId}
					onIdleHours={(hours) => general("Couldn't save chapter hours", { chapterIdleHours: hours })}
					keepDays={settings.inboxKeepDays}
					onKeepDays={(days) => general("Couldn't save the days", { inboxKeepDays: days })}
					quietTurns={settings.quietTurnsPerHour}
					onQuietTurns={(turns) => general("Couldn't save the pause", { quietTurnsPerHour: turns })}
					archiveAfterDays={settings.archiveAfterDays}
					onArchiveAfter={(days) => void general("Couldn't change when teammates are archived", { archiveAfterDays: days })}
					linkPreviews={settings.linkPreviews}
					onLinkPreviews={(on) => general("Couldn't change link previews", { linkPreviews: on ? null : false })}
					onBackend={(id) => general("Couldn't change the agent", { defaultBackendId: id })}
					onDefaultModel={(id) => general("Couldn't change the model", { defaultModelId: id })}
					onProviders={onSection === undefined ? undefined : () => onSection("providers")}
					scope={scope}
					onBack={onBack}
					refusal={refusalOn("general")}
				/>
			);
		case "desks":
			return addingDesk && (addingDesk === true || "deskId" in addingDesk) ? (
				<AddDesk finish={addingDesk === true ? undefined : addingDesk} back={{ label: space && !space.ungrouped && !space.unverified ? space.name : "Space", onBack: onDesksBack ?? (() => {}) }} scope={scope?.computer} onOpen={onDeskAdded ?? (() => {})} />
			) : (
				<DesksSection key="desks" review={addingDesk ? addingDesk.review : undefined} onAddDesk={onAddDesk ?? (() => {})} scope={scope} onBack={onBack} />
			);
		case "providers":
			return <ProvidersSection enabledModels={settings.enabledModels} onBack={onBack} scope={scope} />;
		case "voice":
			return <VoiceSection onBack={onBack} scope={scope} />;
		case "tools":
			return <ToolsSection servers={settings.mcpServers} team={team} onBack={onBack} scope={scope} />;
		case "skills":
			return <SkillsSection onBack={onBack} scope={scope} />;
		case "computer":
			return (
				<ComputerSection
					runtime={settings.computerRuntime}
					image={settings.computerImage}
					onRuntime={(id) => computer("Couldn't change the runtime", { computerRuntime: id })}
					onImage={(image) => computer("Couldn't change the image", { computerImage: image })}
					scope={scope}
					onBack={onBack}
					refusal={refusalOn("computer")}
				/>
			);
		case "secrets":
			return <SecretsSection onBack={onBack} team={team} onOpenTeammate={onOpenTeammate} scope={scope} />;
		case "inbound":
			return <InboundSection team={team} scope={scope} onBack={onBack} />;
		case "remote": {
			// Connection is this computer's. On a desk of another Space, say where that desk's is set.
			const local = space && !space.ungrouped && !space.unverified && space.deskIds.includes(LOCAL_DESK);
			if (!local && here?.kind !== "local") {
				return <ElsewhereConnectionNote deskId={here?.id} deskName={deskTagName(here ?? undefined, names)} scope={scope} onBack={onBack} />;
			}
			return <DesksSection key="remote" advanced onMain={() => onSection?.("desks")} onAddDesk={onAddDesk ?? (() => {})} scope={scope} onBack={onBack} />;
		}
		case "updates":
			return <UpdatesSection scope={scope} onBack={onBack} />;
		case "shortcuts":
			return (
				<SettingsPage title="Keyboard shortcuts" onBack={onBack}>
					<ShortcutsSection />
				</SettingsPage>
			);
		case "about":
			return <AboutSection onBack={onBack} />;
		case "backup":
			return (
				<BackupSection
					remote={!backsUpHere(here?.kind)}
					deskName={deskTagName(here ?? undefined, names)}
					deskKind={here?.kind === "remote" ? kind : undefined}
					scope={scope}
					onBack={onBack}
				/>
			);
	}
}

/**
 * Where a settings page's groups are kept, said only with more than one
 * desk in the window: this window's own on this computer (this Mac on a
 * Mac; in a browser, this browser), the room's on the active desk, by the
 * short name the rail calls it.
 */
function useScope(): Scope {
	const desks = useDesks();
	const here = useActiveDesk();
	const names = useLinkNames();
	if (desks.length < 2 || here === null) return undefined;
	const computer = computerWord();
	return { computer, desk: here.kind === "local" ? computer : deskTagName(here, names) };
}

/**
 * Outside the local Space the page has no desk here to set. Say where its
 * phones are paired instead, on that desk: a server by these commands, a
 * desktop app on its own Devices page. Until its hello says which, the page
 * only says it is done there.
 */
function ElsewhereConnectionNote({ deskId, deskName, scope, onBack }: { deskId: string | undefined; deskName: string; scope: Scope; onBack?: (() => void) | undefined }) {
	const kind = useRemoteKind(deskId);
	return (
		<SettingsPage title="Connection" scope={scope?.desk} docs="server/pair/" onBack={onBack}>
			<Group title={`On ${deskName === "" ? "that desk" : deskName}`}>
				{kind === "server" ? (
					<>
						<Row mono title="hotline pair" detail="Pair a phone" />
						<Row mono title="hotline devices" detail="List paired devices" />
						<Row mono title="hotline revoke" detail="Remove one" />
					</>
				) : kind === "desktop" ? (
					<Row title="Settings › Space" detail="Pair or revoke phones" />
				) : (
					<Row title="Pair and revoke phones" detail="Only on that desk" />
				)}
			</Group>
		</SettingsPage>
	);
}
