import { type KeyboardEvent, type ReactNode, useEffect, useId, useRef, useState } from "react";
import type { DeskSetup, DeskTarget } from "../useNavigation";
import { appVersion, watchUpdates } from "../native";
import { chordKeys } from "../chords";
import {
	AgentsIcon,
	ArrowLeftIcon,
	BackupIcon,
	ComputerIcon,
	DesksIcon,
	EyeIcon,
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
import { type Wire, wire } from "../wire";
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
import { switchSpace, useActiveSpace, useSpaceDesks, useSpaceMembers, useShownSpaces } from "../spaces";
import { deskTagName, shortDeskName, useLinkNames } from "../deskLinks";
import { remoteKind, useRemoteKind } from "../deskWords";
import { Group, type Scope } from "./settings/Group";
import { OnThisComputer } from "./settings/scope";
import { SettingsPage } from "./settings/Page";
import { Row } from "./settings/Rows";
import { ComputerWord, computerWord, count } from "./settings/format";
import { ComputerSection } from "./settings/Computer";
import { type GeneralKey, GeneralSection, generalRefused, useGeneralDesk } from "./settings/General";
import { AgentsSection } from "./settings/Agents";
import { AppearanceSection } from "./settings/Appearance";
import { BackupSection, backsUpHere } from "./settings/Backup";
import { InboundSection } from "./settings/Inbound";
import { ProvidersSection } from "./settings/Providers";
import { type TeamMember, ToolsSection } from "./settings/Tools";
import { VoiceSection } from "./settings/Voice";

export { McpOAuthControls } from "./settings/Tools";

export type SettingsSection =
	| "general"
	| "desks"
	| "agents"
	| "providers"
	| "voice"
	| "tools"
	| "skills"
	| "computer"
	| "secrets"
	| "inbound"
	| "remote"
	| "appearance"
	| "updates"
	| "backup"
	| "shortcuts"
	| "about";

type Glyph = (props: { className?: string }) => ReactNode;

type RailPage = { id: SettingsSection; title: string; glyph: Glyph };

// Keep the original section ids for menus and shortcuts. Remote opens Advanced.
/**
 * The Space's pages, under the Space at the rail's head: its desks and
 * phones, and General, which the Space keeps once for every desk (a desk
 * in no Space keeps it as its own, in the same place).
 */
const SPACE_PAGES: readonly RailPage[] = [
	{ id: "desks", title: "Space", glyph: DesksIcon },
	{ id: "general", title: "General", glyph: SettingsIcon },
];

/** What the desk chosen in the desk box keeps: they follow the desk key above them. */
const DESK_PAGES: readonly RailPage[] = [
	{ id: "agents", title: "Agents", glyph: AgentsIcon },
	{ id: "providers", title: "Providers", glyph: SparkleIcon },
	{ id: "voice", title: "Voice", glyph: VoiceIcon },
	{ id: "tools", title: "Tools", glyph: ToolsIcon },
	{ id: "computer", title: "Computers", glyph: ComputerIcon },
	{ id: "skills", title: "Skills", glyph: SkillsIcon },
	{ id: "secrets", title: "Secrets", glyph: LockIcon },
	{ id: "inbound", title: "Inbound", glyph: InboxIcon },
];

/**
 * This computer's, whichever desk the box has chosen: how the window looks,
 * the app's updates, this computer's desk's backups, the app.
 */
const COMPUTER_PAGES: readonly RailPage[] = [
	{ id: "appearance", title: "Appearance", glyph: EyeIcon },
	{ id: "updates", title: "Updates", glyph: UpdatesIcon },
	{ id: "backup", title: "Backup", glyph: BackupIcon },
	{ id: "about", title: "About", glyph: InfoIcon },
];

/**
 * The rail while settings are open: the Space at its head, its page, then
 * the desk box (the desk key over the pages that desk keeps), then this
 * computer's pages under its word, and the dock at its foot carrying the
 * way back where the team's Settings key was. It does not collapse: it is
 * the only way round settings. Settings is a place you go, not a card over
 * the room, so the room steps aside until you come back.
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
	const computerLabel = useId();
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
	const page = (one: RailPage) => (
		<button
			key={one.id}
			type="button"
			className="set-rail-item"
			aria-label={one.id === "desks" ? `${spaceName}, ${count(total, "desk")}, ${count(phones, "phone")}` : undefined}
			aria-current={(section === "remote" ? "desks" : section) === one.id ? "true" : undefined}
			onClick={() => onSection(one.id)}
		>
			<one.glyph />
			<span>{one.title}</span>
		</button>
	);
	return (
		<nav aria-label="Settings" className="rail settings-rail set-rail flex flex-col" style={width !== undefined ? { width } : undefined}>
			<RailSpace spaceName={spaceName} />
			{/* biome-ignore lint/a11y/noStaticElementInteractions: the arrows walk the buttons inside; each is its own key. */}
			<div ref={list} className="set-rail-list min-h-0 flex-1 overflow-y-auto px-2 pb-2" onKeyDown={walk}>
				<section className="set-rail-group" aria-label="Space">
					{SPACE_PAGES.map(page)}
				</section>
				<DeskBox spaceName={spaceName} desks={desks} here={here} onDesk={onDesk} onAddDesk={onAddDesk}>
					{DESK_PAGES.map(page)}
				</DeskBox>
				<section className="set-rail-group" aria-labelledby={computerLabel}>
					<h3 id={computerLabel} className="set-rail-label">
						{ComputerWord()}
					</h3>
					{COMPUTER_PAGES.map(page)}
				</section>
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

/** A desk's kind as the desk key and its menu say it beside its name: this computer's word, or what the desk said it is. */
function kindWord(desk: Desk): string | undefined {
	if (desk.kind === "local") return ComputerWord();
	const kind = remoteKind(desk.id);
	return kind === "server" ? "Server" : kind === "desktop" ? "Desktop" : undefined;
}

/** A Space's initial, for its tile. */
function initial(name: string): string | undefined {
	return Array.from(name)[0]?.toUpperCase();
}

/**
 * The Space at the head of the settings rail, by its initial and name. With
 * more than one Space it is a key that opens them, the one open checked;
 * choosing another moves the window there. With one it is only its name.
 */
function RailSpace({ spaceName }: { spaceName: string }) {
	const spaces = useShownSpaces();
	const active = useActiveSpace();
	const face = (
		<>
			<b className="set-space-tile" aria-hidden="true">
				{initial(spaceName)}
			</b>
			<span className="set-space-name">{spaceName}</span>
		</>
	);
	if (spaces.length < 2) {
		return (
			<div className="set-rail-head">
				<div className="set-space">{face}</div>
			</div>
		);
	}
	const entries: MenuEntry[] = [{ kind: "heading", text: "Spaces" }];
	for (const space of spaces) {
		const count = space.deskIds.length;
		entries.push({
			kind: "item",
			id: `space:${space.id}`,
			text: space.name,
			detail: `${count} ${count === 1 ? "desk" : "desks"}`,
			icon: (
				<b className="space-initial" aria-hidden="true">
					{initial(space.name)}
				</b>
			),
			checked: space === active,
			onSelect: () => {
				if (space !== active) switchSpace(space.id);
			},
		});
	}
	return (
		<div className="set-rail-head">
			<MenuButton entries={entries} align="start" fit className="set-space set-rail-key" label={`Space: ${spaceName}`} title="Switch Space">
				{face}
				<UpDownIcon className="set-rail-chevron" />
			</MenuButton>
		</div>
	);
}

/**
 * The desk box: the desk whose pages these are, as the key heading them,
 * over the pages it keeps. The key is the desk's state dot, its short name
 * and under it its kind; it opens this Space's desks, each with its state, kind and
 * its version or why it has none, and Add a desk at the foot. Choosing a
 * desk moves these pages to it, and nothing outside the box. With one desk
 * and no way to add one there is nothing to choose, so the key is only its
 * name. Each desk goes by its short name (`deskTagName`), never its host
 * name. The key is one height whatever the name and whether it has a kind
 * line, so the rail below it never moves when the desk does.
 */
function DeskBox({
	spaceName,
	desks,
	here,
	onDesk,
	onAddDesk,
	children,
}: {
	spaceName: string;
	desks: readonly Desk[];
	here: Desk | null;
	onDesk: ((deskId: string) => void) | undefined;
	onAddDesk: (() => void) | undefined;
	children: ReactNode;
}) {
	const names = useLinkNames();
	const versions = useDeskVersions(desks);
	const localName = useSpaceMembers()?.desks.find((desk) => desk.self)?.name;
	const labelFor = (desk: Desk) => (desk.kind === "local" && localName ? shortDeskName(localName) : deskWord(desk, names));
	/** The kind, when it says more than the name does. */
	const kindFor = (desk: Desk) => {
		const kind = kindWord(desk);
		return kind === labelFor(desk) ? undefined : kind;
	};
	const entries: MenuEntry[] = [{ kind: "heading", text: `Desks in ${spaceName}` }];
	for (const desk of desks) {
		const aside = deskAside(desk, versions[desk.id]);
		const kind = kindFor(desk);
		entries.push({
			kind: "item",
			id: desk.id,
			text: labelFor(desk),
			...(kind === undefined ? {} : { detail: kind }),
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
	const name = here ? labelFor(here) : "";
	const kind = here ? kindFor(here) : undefined;
	const line = kind === undefined ? name : `${name} · ${kind}`;
	const face = here && (
		<>
			<span className="set-desk-dot" aria-hidden="true">
				<span className="desk-dot" data-state={deskState(here)} />
			</span>
			<span className="set-desk-words">
				<span className="set-desk-name">{name}</span>
				{kind !== undefined && <span className="set-desk-kind">{kind}</span>}
			</span>
		</>
	);
	const choosable = desks.length > 1 || onAddDesk !== undefined;
	return (
		<section className="set-rail-group set-desk-box" aria-label={here ? line : "Desk"}>
			{here &&
				(choosable ? (
					<MenuButton entries={entries} align="start" fit className="set-desk-key set-rail-key" label={`Desk: ${line}`} title="Switch desk">
						{face}
						<UpDownIcon className="set-rail-chevron" />
					</MenuButton>
				) : (
					<div className="set-desk-key">{face}</div>
				))}
			{here && <div className="set-desk-rule" aria-hidden="true" />}
			{children}
		</section>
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
 * here; that is the teammate's own pane. Each page is told whether the
 * chosen desk is this computer's, so a page about another computer's desk
 * leaves out what this window keeps for itself (settings/scope.ts).
 */
export function Settings(props: Parameters<typeof SettingsSection>[0]) {
	const here = useActiveDesk();
	return (
		<OnThisComputer.Provider value={here?.kind !== "remote"}>
			<SettingsSection {...props} />
		</OnThisComputer.Provider>
	);
}

function SettingsSection({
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
	const generalDesk = useGeneralDesk();
	const kept = useRoomSettings(generalDesk.deskId);
	const members = useSpaceMembers();
	// A refusal belongs to the page whose change was refused: a name refused
	// as General is left is said on General when it is opened again, never on
	// Computer, and Computer's on Computer.
	const [refusal, setRefusal] = useState<{ section: SettingsSection; refused: Refused } | null>(null);
	const scope = useScope();
	const here = useActiveDesk();
	const names = useLinkNames();
	const local = useDesks().some((desk) => desk.id === LOCAL_DESK);
	const space = useActiveSpace();

	/** Sends one change, and answers whether the desk took it, so a field can put back what the room still has. */
	const send = (on: SettingsSection, line: Pick<Wire, "command">, patch: Record<string, unknown>, say: (error: unknown) => Refused): Promise<boolean> => {
		setRefusal(null);
		return line.command("settings.update", { patch }).then(
			() => true,
			(error: unknown) => {
				setRefusal({ section: on, refused: say(error) });
				return false;
			},
		);
	};
	const refusalOn = (on: SettingsSection) => (refusal?.section === on ? <Refusal {...refusal.refused} /> : null);
	// General goes through its own desk (useGeneralDesk), whichever the box has chosen.
	const generalLine = generalDesk.deskId === undefined || generalDesk.deskId === here?.id ? wire : wireFor(generalDesk.deskId);
	const general = (key: GeneralKey, value: unknown) => send("general", generalLine, { [key]: value }, (error) => generalRefused(key, error));
	const computer = (words: string, change: Record<string, unknown>) => send("computer", wire, change, (error) => refused(words, error));
	// The Space on show by name; until the window has it, still the Space's.
	const shown = space && !space.ungrouped && !space.unverified ? space : undefined;
	const spaceName = (members && members.space.id === shown?.id ? members.space.name : shown?.name) ?? "this Space";

	switch (section) {
		case "general":
			return (
				<GeneralSection
					personName={kept.personName}
					onPersonName={(name) => general("personName", name)}
					accent={kept.accent}
					onAccent={(accent) => void general("accent", accent === "mint" ? null : accent)}
					idleHours={kept.chapterIdleHours}
					onIdleHours={(hours) => general("chapterIdleHours", hours)}
					keepDays={kept.inboxKeepDays}
					onKeepDays={(days) => general("inboxKeepDays", days)}
					quietTurns={kept.quietTurnsPerHour}
					onQuietTurns={(turns) => general("quietTurnsPerHour", turns)}
					archiveAfterDays={kept.archiveAfterDays}
					onArchiveAfter={(days) => void general("archiveAfterDays", days)}
					scope={generalDesk.space ? spaceName : scope?.desk}
					inSpace={generalDesk.space}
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
		case "agents":
			// One desk's: another chosen in the rail is another page, and leaving this one ends a sign-in under way on it.
			return <AgentsSection key={here?.id} defaultBackendId={settings.defaultBackendId} defaultModelId={settings.defaultModelId} onBack={onBack} scope={scope} />;
		case "providers":
			return <ProvidersSection enabledModels={settings.enabledModels} onBack={onBack} scope={scope} />;
		case "voice":
			return <VoiceSection onBack={onBack} scope={scope} />;
		case "tools":
			return <ToolsSection servers={settings.mcpServers} linkPreviews={settings.linkPreviews} team={team} onBack={onBack} scope={scope} />;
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
		case "appearance":
			return <AppearanceSection scope={scope} onBack={onBack} />;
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
			// This computer's desk's, whichever desk the rail has chosen; a browser has none to back up.
			return <BackupSection remote={!backsUpHere(local)} deskName={deskTagName(here ?? undefined, names)} scope={scope} onBack={onBack} />;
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
