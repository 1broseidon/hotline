import { type ReactNode, useEffect, useState } from "react";
import { usePeople } from "../../avatars";
import type { Persona, ScheduledJob, SessionInfo } from "../../generated/contract";
import { FolderIcon, RevealIcon } from "../../icons";
import type { SettingsSection } from "../../menu";
import { useRoomSettings } from "../../room";
import { chooseFolder, revealLabel, showPath } from "../../serverFiles";
import { Scroll } from "../../ui/Scroll";
import type { RosterEntry } from "../../wire";
import { OpenLoops } from "../OpenLoops";
import { Schedules } from "../Schedules";
import { FolderRows, foldersNote } from "../Teammate";
import { ComputerRows } from "./ComputerRows";
import { ToldHint } from "./Always";
import { McpRows, SharedServerRows, SkillRows } from "./GrantRows";
import { COMPUTER_ABOUT, InfoKey, NESTED, RowText, SwitchRow } from "./rows";
import { elsewhere, RunsOnRow, useComputerPlace } from "./RunsOn";
import { wire } from "../../wire";
import { useTeammateSave } from "./save";
import { SecretRows } from "./SecretRows";
import { workspaceName } from "./summaries";
import { ToolLedger } from "./ToolLedger";

/** What a computer the Space runs is: one size on every desk, and nothing of the desk's. */
const SPACE_SIZE = "It has 2 CPUs and 4 GB of memory, and no mounted folders.";

/** Each page's title in its band's "← Title", and the words its page is named by after the teammate's ("Ada's folders"). */
export const SECTION_TITLES: Record<SettingsSection, string> = {
	folders: "Folders",
	computer: "Computer",
	secrets: "Secrets",
	tools: "Tools",
	schedules: "Schedules",
};

type PageProps = {
	persona: Persona;
	session: SessionInfo;
	jobs: ScheduledJob[];
	roster: RosterEntry[];
	/** Opens the inbox item a job came from in the menu's place. */
	onOpenInboxItem?: ((itemId: string) => void) | undefined;
	/** Prefills the conversation composer to ask about an open loop. */
	onAskLoop?: ((text: string) => void) | undefined;
	/** Settings' first page with Permissions › Collaboration open: where the line under a change that grew access points. */
	onShowCollaboration?: (() => void) | undefined;
};

/**
 * One of the pages under a teammate's Settings, opened by its row on the
 * first page: what the folds and cards of the one long page held, each on
 * a page of its own in flat rows under mono labels, the way the menu's
 * pages are drawn. Each saves through its own `persona.update` and says a
 * refusal at its own foot, and under the change that grew what the teammate
 * reaches while senders hand it work unasked, the one line saying so.
 */
export function SettingsPage({ section, ...props }: PageProps & { section: SettingsSection }) {
	switch (section) {
		case "folders":
			return <FoldersPage {...props} />;
		case "computer":
			return <ComputerPage {...props} />;
		case "secrets":
			return <SecretsPage {...props} />;
		case "tools":
			return <ToolsPage {...props} />;
		case "schedules":
			return <SchedulesPage {...props} />;
	}
}

/** A page's body: it scrolls under the band, and a refusal from the desk is its last line. */
function Body({ refusal, children }: { refusal?: string | null; children: ReactNode }) {
	return (
		<Scroll className="menu-scroll">
			<div className="settings-body">
				{children}
				{refusal != null && (
					<p role="status" className="settings-refusal selectable text-sm text-danger">
						{refusal}
					</p>
				)}
			</div>
		</Scroll>
	);
}

/**
 * Where it works and what else it may read. The working directory is a row:
 * the folder's name and three quiet keys, the full path, choose, reveal,
 * picked rather than typed. Under it the folders it may also read, each
 * with its own "Can edit", and who holds it to them.
 */
function FoldersPage({ persona, session, roster, onShowCollaboration }: PageProps) {
	const { busy, refusal, save, told } = useTeammateSave(persona, roster);
	const [pathShown, setPathShown] = useState(false);
	const folders = persona.folders ?? [];
	const hotline = persona.backendId === "hotline";
	// Only a session that is up has said what it takes.
	const running = session.state === "ready" || session.state === "thinking";

	// biome-ignore lint/correctness/useExhaustiveDependencies: a new teammate is what hides the path again.
	useEffect(() => {
		setPathShown(false);
	}, [persona.id]);

	const chooseCwd = async () => {
		const dir = await chooseFolder(persona.cwd);
		// The same folder chosen again is saved too: the desk then records
		// which directory it is now, which is how a teammate refused for a
		// changed working directory is pointed back at it.
		if (dir !== null) save({ cwd: dir });
	};

	return (
		<Body refusal={refusal}>
			<h3 className="label">Workspace</h3>
			<div className="grouped">
				<div className="group-row">
					<RowText title={workspaceName(persona)} />
					<span className="-my-1 flex items-center">
						<InfoKey about={persona.cwd} label="Show the full path" open={pathShown} onToggle={() => setPathShown((was) => !was)} />
						<button
							type="button"
							className="control btn-icon btn-quiet h-6 w-6 text-ink-3"
							title="Choose another folder"
							aria-label="Choose another folder"
							disabled={busy}
							onClick={() => void chooseCwd()}
						>
							<FolderIcon />
						</button>
						<button
							type="button"
							className="control btn-icon btn-quiet h-6 w-6 text-ink-3"
							title={revealLabel()}
							aria-label={revealLabel()}
							onClick={() => showPath(persona.cwd)}
						>
							<RevealIcon />
						</button>
					</span>
				</div>
				{pathShown && (
					<div className={NESTED}>
						<span className="group-row-text">
							<span className="group-row-detail selectable font-mono" style={{ whiteSpace: "normal", wordBreak: "break-all" }}>
								{persona.cwd}
							</span>
						</span>
					</div>
				)}
			</div>
			{told?.under === "workspace" && <ToldHint line={told.line} onShow={onShowCollaboration} />}
			<h3 className="label">Also reads</h3>
			<div className="grouped">
				<FolderRows folders={folders} disabled={busy} onChange={(next) => save({ folders: next })} />
			</div>
			{told?.under === "folders" && <ToldHint line={told.line} onShow={onShowCollaboration} />}
			{folders.length > 0 && (
				<p className="group-hint">
					{foldersNote({
						hotline,
						machine: persona.reach === "machine",
						takesFolders: !running || session.capabilities.additionalDirectories,
						computer: persona.computer?.enabled === true,
					})}
				</p>
			)}
		</Body>
	);
}

/**
 * Its computer: the switch, then, in a Space where another desk can run
 * it, the desk it runs on (RunsOn.tsx), then the desktop and what it is
 * built with (ComputerRows) while it runs on its own desk. On another
 * desk it is that desk's standard computer, so the page is the switch,
 * the desk, and one line about what that means. Where it runs is the
 * desk's to decide and to save (`spaces.place`), never this page's patch.
 */
function ComputerPage({ persona, roster, onShowCollaboration }: PageProps) {
	const { busy, setBusy, refusal, setRefusal, save, told } = useTeammateSave(persona, roster);
	const { place, read } = useComputerPlace(persona);
	const computer = persona.computer;
	const choosing = elsewhere(place);
	const send = async (to: { pin?: { desk: string; admission: string }; here: boolean }, enabled: boolean): Promise<boolean> => {
		if (place === null) return false;
		setBusy(true);
		setRefusal(null);
		try {
			await wire.command("spaces.place", { root: place.root, personaId: persona.id, enabled, ...(computer?.workload ? { workload: computer.workload } : {}), ...to });
			return true;
		} catch (error) {
			setRefusal(error instanceof Error ? error.message : String(error));
			return false;
		} finally {
			setBusy(false);
			read();
		}
	};
	// What is chosen now, for a change that keeps it: the switch.
	const chosen = (): { pin?: { desk: string; admission: string }; here: boolean } => {
		const desk = place?.desks.find((one) => one.id === place.chosen);
		if (!desk || !place) return { here: false };
		return desk.id === place.here && !computer?.workload ? { here: true } : { pin: { desk: desk.id, admission: desk.admission }, here: false };
	};
	const runsOn = choosing && computer?.enabled === true
		? <RunsOnRow persona={persona} place={place} disabled={busy} onPlace={(to) => void send(to, true)}
			{...(computer.workload ? { note: SPACE_SIZE } : {})} />
		: null;
	return (
		<Body refusal={refusal}>
			{computer?.workload ? (
				<>
					<div className="grouped">
						<SwitchRow title="A computer of its own" about={COMPUTER_ABOUT} checked={computer.enabled} disabled={busy || place === null}
							onChange={(on) => void send(chosen(), on)} />
						{runsOn}
					</div>
					{runsOn === null && (
						<p className="group-hint">
							{place === null ? "Its computer runs on another desk in the Space. Change that from a desktop." : SPACE_SIZE}
						</p>
					)}
				</>
			) : (
				<ComputerRows personaId={persona.id} computer={computer} disabled={busy} place={runsOn}
					// Turning one on where another desk could run it is the desk's choice of where.
					onChange={(next) => (next.enabled && computer?.enabled !== true && choosing ? send(chosen(), true) : save({ computer: next }))} />
			)}
			{told?.under === "computer" && <ToldHint line={told.line} onShow={onShowCollaboration} />}
		</Body>
	);
}

/** The logins, passkeys and keys it may use, and the cookies shared with its browser (SecretRows). */
function SecretsPage({ persona, roster, onShowCollaboration }: PageProps) {
	const { busy, refusal, save, told } = useTeammateSave(persona, roster);
	const hotline = persona.backendId === "hotline";
	return (
		<Body refusal={refusal}>
			<SecretRows
				personaId={persona.id}
				teammate={persona.name}
				grants={persona.secretGrants ?? (persona.secrets ?? []).map((name) => ({ name }))}
				computer={persona.computer?.enabled === true}
				asPerson={!hotline || persona.reach === "machine"}
				disabled={busy}
				onChange={(secretGrants) => save({ secretGrants })}
			/>
			{told?.under === "secrets" && <ToldHint line={told.line} onShow={onShowCollaboration} />}
		</Body>
	);
}

/** What it is given to work with, MCP servers and skills, and what actually attached at its last start. */
function ToolsPage({ persona, session, roster, onShowCollaboration }: PageProps) {
	const { busy, refusal, save, told } = useTeammateSave(persona, roster);
	const servers = useRoomSettings().mcpServers;
	return (
		<Body refusal={refusal}>
			<h3 className="label">MCP servers</h3>
			<div className="grouped">
				<McpRows personaId={persona.id} policy={persona.mcpPolicy} servers={servers} disabled={busy} onChange={(mcpPolicy) => save({ mcpPolicy })} />
				{persona.mcpPolicy.mode !== "some" && (
					<SharedServerRows personaId={persona.id} off={persona.mcpPolicy.mode === "none"} />
				)}
			</div>
			{told?.under === "tools" && <ToldHint line={told.line} onShow={onShowCollaboration} />}
			<h3 className="label">Skills</h3>
			<div className="grouped">
				<SkillRows personaId={persona.id} policy={persona.skillPolicy} disabled={busy} onChange={(skillPolicy) => save({ skillPolicy })} />
			</div>
			<ToolLedger personaId={persona.id} sessionState={session.state} servers={servers} />
		</Body>
	);
}

/** Its schedules, and under them the loops it carries open across chapters. */
function SchedulesPage({ persona, jobs, roster, onOpenInboxItem, onAskLoop }: PageProps) {
	const people = usePeople(roster);
	return (
		<Body>
			<Schedules personaId={persona.id} jobs={jobs} backgroundWork={persona.backgroundWork} people={people} onOpenInboxItem={onOpenInboxItem} />
			<OpenLoops personaId={persona.id} onAskLoop={onAskLoop} />
		</Body>
	);
}
