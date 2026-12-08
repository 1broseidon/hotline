import { useEffect, useRef, useState } from "react";
import { useCommitOnLeave } from "../commitOnLeave";
import type { FolderGrant, Persona, ScheduledJob, SessionInfo } from "../generated/contract";
import { ClockIcon, CloseIcon, ComputerIcon, FolderIcon, InboxIcon, LockIcon, PlugIcon, PlusIcon, TrashIcon } from "../icons";
import type { SettingsSection } from "../menu";
import { confirmRemove, confirmRemovePicture } from "../native";
import { chooseFolder } from "../serverFiles";
import { useRoomRead } from "../roomReads";
import { useRoomSettings } from "../room";
import { bubbleChoices, bubbleOf, ownBubble } from "../bubbles";
import { Swatches } from "../ui/Swatches";
import { MAX_PINS } from "../pins";
import { voiceLabel } from "../useFor";
import { Avatar } from "../ui/Avatar";
import { Picker } from "../ui/Menu";
import { Scroll } from "../ui/Scroll";
import { wire } from "../wire";
import type { RosterEntry } from "../wire";
import { MenuRow } from "./MenuPane";
import { LocalAddresses } from "./teammate/LocalAddresses";
import { asksOnceLine, CollaborationRows, pausedSenders, useSenderName } from "./teammate/Always";
import { BACKGROUND_ABOUT, MACHINE_ABOUT, RowText, SwitchRow } from "./teammate/rows";
import { useTeammateSave } from "./teammate/save";
import { computerSummary, foldersSummary, schedulesSummary, secretsSummary, toolsSummary } from "./teammate/summaries";

// The pane's rows live in ./teammate by concern; what other components take from here is re-exported.
export { BACKGROUND_ABOUT, COMPUTER_ABOUT, MACHINE_ABOUT, SwitchRow } from "./teammate/rows";

/** Where Back or the inbox returned to Settings' first page from: its row takes the focus again. */
export type SettingsReturn = SettingsSection | "inbox";

/**
 * One teammate's Settings, a page of the conversation's menu (owner's
 * answer 7, 2026-11-29), at the menu's width. Its first page opens on who
 * the teammate is, the way a contact opens on the phone: the face, the name
 * under it, the bubble's colours, then the goal, each edited where it
 * stands, and no card round any of it. Under them what is changed often
 * stays a control on the page: the voice it answers a call in, the team's
 * lead, and the permissions that widen what it may do without you (its
 * reach or the harness's mode, background work, who may hand it work, the
 * local addresses its browser may open), each grant with an info key for
 * the risk. What has a list behind it is a row with what is set on its one
 * line, opening its own page in the menu's place as Search does from the
 * menu: Folders, Computer, Secrets, Tools, Schedules (./teammate/Pages),
 * and the inbox. The verbs close it, as under the menu's tree: a fresh
 * chapter, the pin, and removing, which asks through the system dialog
 * like the rail does.
 */
export function Teammate({
	persona,
	session,
	jobs,
	roster,
	returnTo,
	showCollaboration = false,
	onSection,
	onOpenInbox,
	onDeleted,
}: {
	persona: Persona;
	session: SessionInfo;
	jobs: ScheduledJob[];
	roster: RosterEntry[];
	/** The row Back came back to the page from, to take the focus again. */
	returnTo?: SettingsReturn | undefined;
	/** Opened from the line under a change on one of its pages: Permissions › Collaboration open, in sight, with the focus. */
	showCollaboration?: boolean | undefined;
	/** Opens one of its pages in the menu's place. */
	onSection(section: SettingsSection): void;
	/** Opens the teammate's inbox, a page of the menu. */
	onOpenInbox(): void;
	onDeleted(): void;
}) {
	const servers = useRoomSettings().mcpServers;
	const [name, setName] = useState(persona.name);
	const [goal, setGoal] = useState(persona.goal);
	const { busy, setBusy, refusal, setRefusal, save } = useTeammateSave(persona);
	const goalField = useRef<HTMLTextAreaElement>(null);
	const sections = useRef<HTMLUListElement>(null);
	const always = roster.find((entry) => entry.persona.id === persona.id)?.always ?? [];
	// A sender on a linked desk is named by its desk, as its card named it.
	const nameOf = useSenderName(roster);
	// Permissions › Collaboration, which the line under a change on one of its pages points to.
	const [collaborationOpen, setCollaborationOpen] = useState(showCollaboration);
	const collaboration = useRef<HTMLButtonElement>(null);
	// Whole machine moved here: who will ask once on the new footing.
	const [machineMoved, setMachineMoved] = useState(false);
	const hotline = persona.backendId === "hotline";

	useEffect(() => {
		setName(persona.name);
		setGoal(persona.goal);
	}, [persona.name, persona.goal]);

	// Back from one of its pages puts the focus on the row that opened it, scrolled into sight; the
	// line under a change there puts it on Collaboration instead.
	// biome-ignore lint/correctness/useExhaustiveDependencies: where it came back from is read once, as the page opens.
	useEffect(() => {
		if (showCollaboration && collaboration.current !== null) {
			collaboration.current.focus({ preventScroll: true });
			collaboration.current.scrollIntoView?.({ block: "nearest" });
			return;
		}
		if (returnTo === undefined) return;
		sections.current?.querySelector<HTMLElement>(`[data-section="${returnTo}"] > button`)?.focus();
	}, []);

	// biome-ignore lint/correctness/useExhaustiveDependencies: a new teammate is what forgets the last one's move.
	useEffect(() => {
		setMachineMoved(false);
	}, [persona.id]);

	// Opened on a harness teammate, the core looks at its agent when due and
	// reads its plan when old, so the modes the agent offers are here to
	// choose before the teammate ever runs; the row comes with the roster.
	useEffect(() => {
		if (hotline) return;
		void wire.command("plan.refresh", { personaId: persona.id }).catch(() => {});
	}, [hotline, persona.id]);

	// The goal is as tall as its text, never a well with room to spare, up to
	// four lines; past them it fades out.
	const [goalClipped, setGoalClipped] = useState(false);
	// biome-ignore lint/correctness/useExhaustiveDependencies: the goal's text is what changes its height.
	useEffect(() => {
		const field = goalField.current;
		if (!field) return;
		field.style.height = "0";
		field.style.height = `${field.scrollHeight}px`;
		setGoalClipped(field.scrollHeight > field.clientHeight + 1);
	}, [goal]);

	// The agents are named for the harness's row, and for what each Always covers.
	const backends = useRoomRead("backends.list", "", (!hotline && !session.agentName) || always.length > 0);
	const harnessName = session.agentName || backends?.find((one) => one.id === persona.backendId)?.name || null;
	const machineLine = machineMoved
		? asksOnceLine(pausedSenders(always).map(nameOf), persona.reach === "machine" ? "With Whole machine on" : "With Whole machine off", persona.name)
		: null;

	// A name or goal the desk refused goes back to the teammate's own, unless
	// something else has been typed since; the refusal is said at the foot.
	const saveName = () => {
		const trimmed = name.trim();
		if (!trimmed || trimmed === persona.name) {
			setName(persona.name);
			return;
		}
		const was = persona.name;
		void save({ name: trimmed }).then((saved) => {
			if (!saved) setName((now) => (now.trim() === trimmed ? was : now));
		});
	};

	const removePicture = async () => {
		if (await confirmRemovePicture(persona.name)) void save({ avatar: null } as unknown as Partial<Persona>);
	};

	const saveGoal = () => {
		if (goal === persona.goal) return;
		const was = persona.goal;
		void save({ goal }).then((saved) => {
			if (!saved) setGoal((now) => (now === goal ? was : now));
		});
	};
	// Leaving for one of its pages, or the menu, keeps what was typed.
	useCommitOnLeave(saveName);
	useCommitOnLeave(saveGoal);

	const pinned = roster.some((entry) => entry.persona.id === persona.id && entry.pin != null);
	const pinCount = roster.filter((entry) => entry.pin != null).length;
	const togglePin = async () => {
		setRefusal(null);
		try {
			await wire.command("persona.pin", pinned ? { id: persona.id } : { id: persona.id, slot: pinCount });
		} catch (error) {
			setRefusal(error instanceof Error ? error.message : String(error));
		}
	};

	const leader = roster.find((entry) => entry.lead === true)?.persona;
	const lead = leader?.id === persona.id;
	// The only teammate on a desk is its lead, and the core keeps it so.
	const alone = roster.length === 1;
	const toggleLead = async () => {
		setRefusal(null);
		try {
			await wire.command("persona.lead", lead ? {} : { id: persona.id });
		} catch (error) {
			setRefusal(error instanceof Error ? error.message : String(error));
		}
	};

	/* A fresh chapter: the marker is superseded in place and the title lands
	 * on its line in the conversation; only a refusal needs a sentence here. */
	const [chapterBusy, setChapterBusy] = useState(false);
	const startChapter = () => {
		setRefusal(null);
		setChapterBusy(true);
		void wire
			.command("chapter.start_fresh", { personaId: persona.id })
			.catch((error: Error) => setRefusal(error.message))
			.finally(() => setChapterBusy(false));
	};

	const remove = async () => {
		if (busy) return;
		if (!(await confirmRemove(persona.name))) return;
		setBusy(true);
		setRefusal(null);
		try {
			await wire.command("persona.delete", { id: persona.id });
			onDeleted();
		} catch (error) {
			setRefusal(error instanceof Error ? error.message : String(error));
			setBusy(false);
		}
	};

	return (
		<Scroll className="menu-scroll">
			<div className="settings-body">
				<div className="settings-head">
					{persona.avatar === undefined ? (
						<Avatar id={persona.id} name={name.trim() || persona.name} size={64} />
					) : (
						<button
							type="button"
							className="profile-picture"
							title="Remove picture"
							aria-label={`Remove ${persona.name}'s picture`}
							disabled={busy}
							onClick={() => void removePicture()}
						>
							<Avatar id={persona.id} name={name.trim() || persona.name} size={64} hash={persona.avatar.hash} />
							<span className="profile-picture-remove" aria-hidden>
								<TrashIcon />
							</span>
						</button>
					)}
					<input
						aria-label="Name"
						className="profile-name settings-name"
						value={name}
						autoComplete="off"
						spellCheck={false}
						onChange={(event) => setName(event.target.value)}
						onBlur={saveName}
						onKeyDown={(event) => {
							if (event.key === "Enter") event.currentTarget.blur();
							if (event.key === "Escape") {
								setName(persona.name);
								event.currentTarget.blur();
							}
						}}
					/>
					{/* The bubble's colours under the name, their word the swatches' own name. */}
					<Swatches
						value={bubbleOf(persona.bubble, persona.id)}
						choices={bubbleChoices(persona.id)}
						label="Bubble"
						attribute="data-bubble"
						onChange={(bubble) => save({ bubble: bubble === ownBubble(persona.id) ? null : bubble } as unknown as Partial<Persona>)}
					/>
				</div>
				<textarea
					ref={goalField}
					aria-label="Goal"
					title={persona.backendId === "hotline" ? "Given to the teammate at the start of each session" : "Saved as AGENTS.md"}
					className="profile-goal settings-goal"
					data-clipped={goalClipped || undefined}
					rows={1}
					placeholder="What this teammate is for"
					value={goal}
					onChange={(event) => setGoal(event.target.value)}
					onBlur={saveGoal}
				/>

				<div className="grouped">
					<VoiceRow persona={persona} disabled={busy} onSave={save} />
					<div className="group-row">
						{/* On the lead's own sheet the row and its key say it; elsewhere it names who leads. */}
						<RowText title="Team lead" {...(lead ? {} : { value: leader?.name ?? "none" })} />
						<button
							type="button"
							className="control btn-quiet btn-sm"
							disabled={busy || (lead && alone)}
							title={lead && alone ? "Only teammate" : undefined}
							onClick={() => void toggleLead()}
						>
							{lead ? "Remove as lead" : "Make team lead"}
						</button>
					</div>
				</div>

				{/* What it may do without you: reach, waking itself, who may hand it work, where its browser may go. */}
				<section>
					<h3 className="label">Permissions</h3>
					<div className="grouped">
						{hotline ? (
							<>
								<SwitchRow
									title="Whole machine"
									about={MACHINE_ABOUT}
									checked={persona.reach === "machine"}
									disabled={busy}
									onChange={(on) => {
										// Who will ask once is said only once the desk has moved it.
										setMachineMoved(false);
										void save({ reach: on ? "machine" : "workspace" }).then((saved) => {
											if (saved) setMachineMoved(true);
										});
									}}
								/>
								{/* Moved on or off Whole machine, who will ask once there, under the switch that moved it. */}
								{machineLine !== null && <p className="group-hint">{machineLine}</p>}
							</>
						) : (
							<HarnessRows
								personaId={persona.id}
								session={session}
								harness={harnessName ?? "the ACP harness"}
								disabled={busy}
								onRefusal={setRefusal}
							/>
						)}
						<SwitchRow
							title="Background work"
							about={BACKGROUND_ABOUT}
							checked={persona.backgroundWork}
							disabled={busy}
							onChange={(backgroundWork) => save({ backgroundWork })}
						/>
						<CollaborationRows
							personaId={persona.id}
							always={always}
							receiver={persona.name}
							nameOf={nameOf}
							backends={backends}
							open={collaborationOpen}
							onToggle={() => setCollaborationOpen((was) => !was)}
							foldRef={collaboration}
							disabled={busy}
							onRefusal={setRefusal}
						/>
						<LocalAddresses personaId={persona.id} disabled={busy} />
					</div>
				</section>

				{/* What has a list behind it: a row each, what is set said under its name, its page a press away. */}
				<hr className="menu-rule" />
				<ul ref={sections} className="menu-rows" aria-label={`${persona.name}'s settings pages`}>
					<li data-section="folders">
						<MenuRow icon={<FolderIcon />} title="Folders" under={foldersSummary(persona)} chevron onPress={() => onSection("folders")} />
					</li>
					<li data-section="computer">
						<MenuRow icon={<ComputerIcon />} title="Computer" under={computerSummary(persona)} chevron onPress={() => onSection("computer")} />
					</li>
					<li data-section="secrets">
						<MenuRow icon={<LockIcon />} title="Secrets" under={secretsSummary(persona)} chevron onPress={() => onSection("secrets")} />
					</li>
					<li data-section="tools">
						<MenuRow icon={<PlugIcon />} title="Tools" under={toolsSummary(persona, servers)} chevron onPress={() => onSection("tools")} />
					</li>
					<li data-section="schedules">
						<MenuRow icon={<ClockIcon />} title="Schedules" under={schedulesSummary(jobs)} chevron onPress={() => onSection("schedules")} />
					</li>
					<li data-section="inbox">
						<MenuRow icon={<InboxIcon />} title="Inbox" chevron onPress={onOpenInbox} />
					</li>
				</ul>

				{/* The verbs, as the menu has a thread's under its tree. */}
				<hr className="menu-rule" />
				<div className="menu-verbs">
					<button type="button" className="control" disabled={busy || chapterBusy} onClick={startChapter}>
						New chapter
					</button>
					<button
						type="button"
						className="control"
						disabled={busy || (!pinned && pinCount >= MAX_PINS)}
						title={!pinned && pinCount >= MAX_PINS ? "Pins full" : undefined}
						onClick={() => void togglePin()}
					>
						{pinned ? "Unpin" : "Pin to top"}
					</button>
					<button type="button" className="control" data-danger disabled={busy} onClick={() => void remove()}>
						Remove teammate…
					</button>
				</div>

				{refusal !== null && (
					<p role="status" className="settings-refusal selectable text-sm text-danger">
						{refusal}
					</p>
				)}
			</div>
		</Scroll>
	);
}

/** What the desk speaks with now, the voices that model offers, and its name when the desk lists one. */
type Speaking = { providerId: string; modelId: string; voice?: string; voices: string[]; label?: string };

/**
 * What calls speak with and its voices, or null while the desk cannot speak:
 * the voice front when the desk runs one (Grok Voice, GPT-Live, GPT
 * Realtime), else Turn by turn's Speech model.
 */
function useSpeaking(): Speaking | null {
	const status = useRoomRead("voice.status");
	const options = useRoomRead("capabilities.options");
	if (status === undefined || options === undefined) return null;
	if (status.front !== undefined) return status.front;
	const tts = status.tts;
	const model = options.tts.options
		.find((provider) => provider.providerId === tts?.providerId)
		?.models.find((one) => one.id === tts?.modelId);
	const voices = model?.voices;
	if (tts === undefined || voices === undefined || voices.length === 0) return null;
	return { ...tts, voices, ...(model?.label !== undefined ? { label: model.label } : {}) };
}

const DESK_VOICE = "";

/**
 * The voice this teammate answers a direct call in. It is one of the voices
 * of whatever calls speak with now, the live model or Turn by turn's Speech
 * model; a voice picked for another reads as the desk's, which is
 * what a call would use.
 */
function VoiceRow({ persona, disabled, onSave }: { persona: Persona; disabled: boolean; onSave(patch: Partial<Persona>): void }) {
	const speaking = useSpeaking();
	if (speaking === null) return null;
	const own = persona.voice;
	const current =
		own !== undefined && own.providerId === speaking.providerId && own.modelId === speaking.modelId && speaking.voices.includes(own.voice)
			? own.voice
			: DESK_VOICE;
	const desk = speaking.voice ?? speaking.voices[0];
	const choices = [
		{ id: DESK_VOICE, name: desk === undefined ? "The desk's" : `The desk's · ${voiceLabel(desk, speaking.label)}` },
		...speaking.voices.map((voice) => ({ id: voice, name: voiceLabel(voice, speaking.label) })),
	];
	return (
		<div className="group-row">
			<RowText title="Voice" />
			<Picker
				value={current}
				choices={choices}
				placeholder="Voice"
				label={`The voice ${persona.name} answers a call in`}
				disabled={disabled}
				onChange={(voice) => {
					if (voice === current) return;
					onSave({
						voice: voice === DESK_VOICE ? null : { providerId: speaking.providerId, modelId: speaking.modelId, voice },
					} as unknown as Partial<Persona>);
				}}
			/>
		</div>
	);
}

/**
 * An ACP teammate's reach is the harness's own, so who manages it is said
 * under the one thing Hotline can offer, the runtime mode the harness
 * advertised, or stands alone when there is none to choose. The modes are
 * the live session's, or at rest the ones its agent last offered here with
 * the teammate's own choice current. A mode chosen at rest is kept on the
 * teammate and set on its next session before the first prompt.
 */
function HarnessRows({
	personaId,
	session,
	harness,
	disabled,
	onRefusal,
}: {
	personaId: string;
	session: SessionInfo;
	harness: string;
	disabled: boolean;
	onRefusal(text: string | null): void;
}) {
	const modeLabel = session.modeLabel ?? "Runtime mode";
	const managed = `Managed by ${harness}`;
	// An agent that has offered no modes here has nothing to choose: who manages its access is the row.
	if (session.modes.length === 0) {
		return (
			<div className="group-row">
				<RowText title={managed} />
			</div>
		);
	}
	return (
		<div className="group-row">
			<span className="group-row-text">
				<span className="group-row-title">{modeLabel}</span>
				<span className="group-row-detail">{managed}</span>
			</span>
			<Picker
				value={session.currentModeId ?? ""}
				choices={session.modes}
				placeholder={modeLabel}
				label={modeLabel}
				disabled={disabled}
				onChange={(modeId) => {
					onRefusal(null);
					void wire
						.command("session.set_mode", { personaId, modeId })
						.catch((error: Error) => onRefusal(error.message));
				}}
			/>
		</div>
	);
}

/**
 * The line under the folder list: who holds the teammate to them. Hotline
 * Agent's own tools do, unless it has the whole machine; an ACP harness
 * enforces its own access, and is handed the folders only when it said it
 * takes them (`takesFolders` is false only for a running session that did not).
 */
export function foldersNote({
	hotline,
	machine,
	takesFolders,
	computer,
}: {
	hotline: boolean;
	machine: boolean;
	takesFolders: boolean;
	computer: boolean;
}): string {
	const who = hotline
		? machine
			? "Whole machine already reaches everything; these folders apply if you turn it off."
			: "Its file tools and protected shell reach these too; the rest of the machine stays hidden."
		: takesFolders
			? "This agent enforces its own access; Hotline passes these folders to it."
			: "This agent enforces its own access. It does not take extra folders, so only Hotline's own file callbacks honour them.";
	return computer ? `${who} Its computer sees them under /home/agent/folders.` : who;
}

/**
 * Folders outside the workspace the teammate may also read, and edit where
 * "Can edit" is on: one row each, and the row that adds one. The caller
 * puts them in a group under the workspace. The list is saved whole on
 * every change; the pane renders what the record holds, which is the path
 * as the core resolved it.
 */
export function FolderRows({
	folders,
	disabled,
	onChange,
}: {
	folders: FolderGrant[];
	disabled: boolean;
	onChange(folders: FolderGrant[]): void;
}) {
	const add = async () => {
		const path = await chooseFolder(undefined, "Choose a folder for it to read");
		if (path === null || folders.some((folder) => folder.path === path)) return;
		onChange([...folders, { path, writable: false }]);
	};

	return (
		<>
			{folders.map((folder) => (
				<div key={folder.path} className="group-row items-start">
					{/* The path with its Remove key, and under it the folder's one setting as its second line, the switch at the right. */}
					<span className="group-row-text flex flex-col gap-1.5">
						<span className="flex items-start gap-2">
							<span className="group-row-title selectable min-w-0 flex-1 font-mono text-sm" style={{ whiteSpace: "normal", wordBreak: "break-all" }}>
								{folder.path}
							</span>
							<button
								type="button"
								className="control btn-icon -my-1 -mr-1.5"
								aria-label={`Remove ${folder.path}`}
								title="Remove"
								disabled={disabled}
								onClick={() => onChange(folders.filter((one) => one.path !== folder.path))}
							>
								<CloseIcon />
							</button>
						</span>
						<label className="group-row-detail flex items-center justify-between gap-2">
							Can edit
							<input
								type="checkbox"
								className="switch"
								checked={folder.writable}
								disabled={disabled}
								onChange={(event) =>
									onChange(folders.map((one) => (one.path === folder.path ? { ...one, writable: event.target.checked } : one)))
								}
							/>
						</label>
					</span>
				</div>
			))}
			<button type="button" className="group-row group-row-add" disabled={disabled} onClick={() => void add()}>
				<PlusIcon />
				Add a folder
			</button>
		</>
	);
}
