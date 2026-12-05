import { type KeyboardEvent, type ReactNode, useEffect, useRef, useState } from "react";
import { appVersion, watchUpdates } from "../native";
import { chordKeys } from "../chords";
import {
	ArrowLeftIcon,
	ChevronDownIcon,
	ComputerIcon,
	DesksIcon,
	DeviceIcon,
	InboxIcon,
	InfoIcon,
	KeyboardIcon,
	LockIcon,
	SaveIcon,
	SettingsIcon,
	SkillsIcon,
	SparkleIcon,
	ToolsIcon,
	UpdatesIcon,
	VoiceIcon,
} from "../icons";
import { useRoomSettings } from "../room";
import { BackKey, Band } from "../ui/Band";
import { MenuButton, type MenuEntry } from "../ui/Menu";
import { Refusal } from "../ui/Refusal";
import { Scroll } from "../ui/Scroll";
import { wire } from "../wire";
import { AboutSection } from "./About";
import { SecretsSection } from "./Secrets";
import { ShortcutsSection } from "./Shortcuts";
import { SkillsSection } from "./Skills";
import { UpdatesSection } from "./UpdatesSection";
import { RemoteSection } from "./RemoteSection";
import { onServer } from "../serverFiles";
import { DesksSection } from "./DesksSection";
import { type Desk, useActiveDesk, useDesks, wireFor } from "../desks";
import { deskTagName, useLinkNames } from "../deskLinks";
import { Group, type Scope } from "./settings/Group";
import { SettingsPage } from "./settings/Page";
import { Row } from "./settings/Rows";
import { ComputerWord, computerWord } from "./settings/format";
import { ComputerSection } from "./settings/Computer";
import { GeneralSection } from "./settings/General";
import { ImportSection } from "./settings/Import";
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
	| "import"
	| "shortcuts"
	| "about";

type Glyph = (props: { className?: string }) => ReactNode;

/**
 * The rail's pages, in small groups, each with its glyph (owner 2026-12-04,
 * settings v2): who you are and where, what teammates run on, what reaches
 * in and out, and the app itself. Keyboard shortcuts stands in the dock.
 */
const RAIL: { label?: string; items: { id: SettingsSection; title: string; glyph: Glyph }[] }[] = [
	{
		items: [
			{ id: "general", title: "General", glyph: SettingsIcon },
			{ id: "desks", title: "Desks", glyph: DesksIcon },
		],
	},
	{
		label: "Teammates",
		items: [
			{ id: "providers", title: "Providers", glyph: SparkleIcon },
			{ id: "voice", title: "Voice", glyph: VoiceIcon },
			{ id: "tools", title: "Tools", glyph: ToolsIcon },
			{ id: "skills", title: "Skills", glyph: SkillsIcon },
			{ id: "computer", title: "Computer", glyph: ComputerIcon },
		],
	},
	{
		label: "Access",
		items: [
			{ id: "secrets", title: "Secrets", glyph: LockIcon },
			{ id: "inbound", title: "Inbound", glyph: InboxIcon },
			{ id: "remote", title: "Remote", glyph: DeviceIcon },
		],
	},
	{
		label: "App",
		items: [
			{ id: "updates", title: "Updates", glyph: UpdatesIcon },
			{ id: "import", title: "Import", glyph: SaveIcon },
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
	const desks = useDesks();
	const here = useActiveDesk();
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
			{/* Settings are a desk's: the desk of the teammate open, or another one picked here. */}
			{desks.length > 1 && here !== null && onDesk !== undefined && (
				<div className="shrink-0 px-2 pt-1">
					<DeskSwitcher desks={desks} here={here} onDesk={onDesk} onAddDesk={onAddDesk} />
				</div>
			)}
			{/* biome-ignore lint/a11y/noStaticElementInteractions: the arrows walk the buttons inside; each is its own key. */}
			<div ref={list} className="set-rail-list min-h-0 flex-1 overflow-y-auto px-2 pb-2" onKeyDown={walk}>
				{RAIL.map((group) => (
					<section key={group.label ?? "top"} className="set-rail-group" aria-label={group.label}>
						{group.label !== undefined && (
							<p className="set-rail-label" aria-hidden="true">
								{group.label}
							</p>
						)}
						{group.items.map((one) => (
							<button
								key={one.id}
								type="button"
								className="set-rail-item"
								aria-current={section === one.id ? "true" : undefined}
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
function deskState(desk: Desk): "open" | "connecting" | "unreachable" | "revoked" {
	return desk.kind === "local" ? "open" : (desk.state ?? "open");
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
	if (state === "revoked") return "revoked";
	return version;
}

/**
 * Whose settings these are, at the head of the settings rail: one quiet
 * line, the desk's state and its short name, the name the rail and the
 * cards call it (`deskTagName`), never its host name. It opens the menu of
 * every desk in the window, each with its state and its version when the
 * window knows it, and Add a desk at its foot.
 */
function DeskSwitcher({
	desks,
	here,
	onDesk,
	onAddDesk,
}: {
	desks: readonly Desk[];
	here: Desk;
	onDesk(deskId: string): void;
	onAddDesk: (() => void) | undefined;
}) {
	const names = useLinkNames();
	const versions = useDeskVersions(desks);
	const name = deskWord(here, names);
	const entries: MenuEntry[] = desks.map((desk) => {
		const aside = deskAside(desk, versions[desk.id]);
		return {
			kind: "item",
			id: desk.id,
			text: deskWord(desk, names),
			icon: <span className="desk-dot" data-state={deskState(desk)} aria-hidden="true" />,
			...(aside === undefined ? {} : { shortcut: aside }),
			checked: desk.id === here.id,
			onSelect: () => {
				if (desk.id !== here.id) onDesk(desk.id);
			},
		};
	});
	if (onAddDesk !== undefined) entries.push({ kind: "rule" }, { kind: "item", id: "add-desk", text: "Add a desk…", onSelect: onAddDesk });
	return (
		<MenuButton entries={entries} align="start" className="desk-switch" label={`Whose settings: ${name}`} title="Switch desk">
			<span className="desk-dot" data-state={deskState(here)} aria-hidden="true" />
			<span className="desk-switch-name">{name}</span>
			<ChevronDownIcon className="desk-switch-chevron" />
		</MenuButton>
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
	onAddDesk,
	team = [],
	onOpenTeammate,
}: {
	section: SettingsSection;
	onSection?: (section: SettingsSection) => void;
	onBack?: () => void;
	onAddDesk?: () => void;
	/** Who is on the team, to name whom an inbound source may aside, and who takes work unasked, to say what a new tool server reaches. */
	team?: readonly TeamMember[];
	/** Opens a teammate's pane, from a row naming it. */
	onOpenTeammate?: (personaId: string) => void;
}) {
	const settings = useRoomSettings();
	const [refusal, setRefusal] = useState<string | null>(null);
	const scope = useScope();

	const patch = (patch: Record<string, unknown>) => {
		setRefusal(null);
		void wire.command("settings.update", { patch }).catch((error: Error) => setRefusal(error.message));
	};
	const refused = refusal === null ? null : <Refusal message={refusal} />;

	switch (section) {
		case "general":
			return (
				<GeneralSection
					personName={settings.personName}
					onPersonName={(name) => patch({ personName: name })}
					accent={settings.accent}
					onAccent={(accent) => patch({ accent: accent === "mint" ? null : accent })}
					idleHours={settings.chapterIdleHours}
					defaultBackendId={settings.defaultBackendId}
					defaultModelId={settings.defaultModelId}
					onIdleHours={(hours) => patch({ chapterIdleHours: hours })}
					keepDays={settings.inboxKeepDays}
					onKeepDays={(days) => patch({ inboxKeepDays: days })}
					quietTurns={settings.quietTurnsPerHour}
					onQuietTurns={(turns) => patch({ quietTurnsPerHour: turns })}
					linkPreviews={settings.linkPreviews}
					onLinkPreviews={(on) => patch({ linkPreviews: on ? null : false })}
					onBackend={(id) => patch({ defaultBackendId: id })}
					onDefaultModel={(id) => patch({ defaultModelId: id })}
					onProviders={onSection === undefined ? undefined : () => onSection("providers")}
					scope={scope}
					onBack={onBack}
					refusal={refused}
				/>
			);
		case "desks":
			return <DesksSection onAddDesk={onAddDesk ?? (() => {})} scope={scope} onBack={onBack} />;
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
					onRuntime={(id) => patch({ computerRuntime: id })}
					onImage={(image) => patch({ computerImage: image })}
					scope={scope}
					onBack={onBack}
					refusal={refused}
				/>
			);
		case "secrets":
			return <SecretsSection onBack={onBack} team={team} onOpenTeammate={onOpenTeammate} scope={scope} />;
		case "inbound":
			return <InboundSection team={team} scope={scope} onBack={onBack} />;
		case "remote":
			return onServer() ? <ServerRemoteNote scope={scope} onBack={onBack} /> : <RemoteSection scope={scope} onBack={onBack} />;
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
		case "import":
			// Import, which another change replaces, keeps the page it had.
			return (
				<div className="pane">
					<Band>
						{onBack !== undefined && <BackKey onBack={onBack} />}
						<h2 className="pane-title min-w-0 flex-1 truncate pl-1 text-lg font-semibold">Import</h2>
					</Band>
					<Scroll>
						<div className="pane-column flex flex-col gap-6">
							<ImportSection onRefuse={setRefusal} />
							{refused}
						</div>
					</Scroll>
				</div>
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
 * A desk on a server keeps its listener and its devices to itself: a remote
 * owner cannot pair more devices or revoke them, so the page says where
 * that is done instead: on the server, by these commands.
 */
function ServerRemoteNote({ scope, onBack }: { scope: Scope; onBack?: (() => void) | undefined }) {
	return (
		<SettingsPage title="Remote" meta="Paired on the server" scope={scope?.desk} docs="server/pair/" onBack={onBack}>
			<Group title="On the server">
				<Row mono title="hotline pair" detail="Pair a phone" />
				<Row mono title="hotline devices" detail="List paired devices" />
				<Row mono title="hotline revoke" detail="Remove one" />
			</Group>
		</SettingsPage>
	);
}
