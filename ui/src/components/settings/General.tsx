import { type ReactNode, useEffect, useRef, useState } from "react";
import { putBackIfRefused, useCommitOnLeave } from "../../commitOnLeave";
import type { BackendChoice, ConfigChoice } from "../../generated/contract";
import { DEFAULT_IDLE_HOURS, DEFAULT_KEEP_DAYS, DEFAULT_QUIET_TURNS, useModelsRevision } from "../../room";
import { Picker } from "../../ui/Menu";
import { type Accent, ACCENTS, accentOf } from "../../accent";
import { setTheme, THEMES, useTheme } from "../../theme";
import { Segmented } from "../../ui/Segmented";
import { Swatches } from "../../ui/Swatches";
import { wire } from "../../wire";
import { BackendPicker } from "../BackendPicker";
import { HotkeysSection } from "../HotkeysSection";
import { Group, type Scope } from "./Group";
import { SettingsPage } from "./Page";
import { EmptyRow, NumberField, OpenRow, Row, SwitchRow } from "./Rows";

const MIN_IDLE_HOURS = 1;
const MAX_IDLE_HOURS = 336;
/** The days a closed message between teammates is kept: the desk takes 1 to 3650 (`inboxKeepDays`). */
const MIN_KEEP_DAYS = 1;
const MAX_KEEP_DAYS = 3650;
/** The quiet turns a teammate may begin in an hour before it is paused: the desk takes 1 to 1000 (`quietTurnsPerHour`). */
const MIN_QUIET_TURNS = 1;
const MAX_QUIET_TURNS = 1000;
/** How long a teammate may go with no activity before the desk archives it (`archiveAfterDays`); never unless chosen. */
const ARCHIVE_AFTER = [
	{ id: "", name: "Never" },
	{ id: "14", name: "2 weeks" },
	{ id: "30", name: "1 month" },
	{ id: "90", name: "3 months" },
];

export function GeneralSection({
	personName,
	onPersonName,
	accent,
	onAccent,
	idleHours,
	defaultBackendId,
	defaultModelId,
	onIdleHours,
	keepDays,
	onKeepDays,
	quietTurns,
	onQuietTurns,
	archiveAfterDays,
	onArchiveAfter,
	linkPreviews,
	onLinkPreviews,
	onBackend,
	onDefaultModel,
	onProviders,
	scope,
	onBack,
	refusal,
}: {
	personName: string;
	/** Each change answers whether the desk took it, so a typed field can put back what the room still has. */
	onPersonName(name: string): Promise<boolean>;
	accent: string;
	onAccent(accent: Accent): void;
	idleHours: number;
	defaultBackendId: string;
	defaultModelId: string | null;
	onIdleHours(hours: number): Promise<boolean>;
	keepDays: number;
	onKeepDays(days: number): Promise<boolean>;
	quietTurns: number;
	onQuietTurns(turns: number): Promise<boolean>;
	/** Days with no activity after which the desk archives a teammate; null is never. */
	archiveAfterDays: number | null;
	onArchiveAfter(days: number | null): void;
	linkPreviews: boolean;
	onLinkPreviews(on: boolean): void;
	onBackend(id: string): void;
	onDefaultModel(id: string | null): void;
	onProviders: (() => void) | undefined;
	/** Where each group is kept, said only with more than one desk in the window. */
	scope?: Scope;
	onBack?: (() => void) | undefined;
	/** What the desk refused of the last change, under the page. */
	refusal?: ReactNode;
}) {
	const theme = useTheme();
	// What the room holds now, for a refusal that lands after later renders.
	const room = useRef({ personName, idleHours, keepDays, quietTurns });
	room.current = { personName, idleHours, keepDays, quietTurns };
	const [name, setName] = useState(personName);
	useEffect(() => setName(personName), [personName]);
	const commitName = () => {
		const next = name.trim();
		setName(next);
		if (next !== personName) putBackIfRefused(onPersonName(next), setName, next, () => room.current.personName);
	};
	useCommitOnLeave(commitName);
	const [hours, setHours] = useState(String(idleHours));
	const [days, setDays] = useState(String(keepDays));
	useEffect(() => setDays(String(keepDays)), [keepDays]);
	const commitDays = (raw: string) => {
		setDays(raw);
		const next = Number(raw);
		if (!Number.isInteger(next) || next < MIN_KEEP_DAYS || next > MAX_KEEP_DAYS) return;
		if (next !== keepDays) putBackIfRefused(onKeepDays(next), setDays, raw, () => String(room.current.keepDays));
	};
	const [turns, setTurns] = useState(String(quietTurns));
	useEffect(() => setTurns(String(quietTurns)), [quietTurns]);
	const commitTurns = (raw: string) => {
		setTurns(raw);
		const next = Number(raw);
		if (!Number.isInteger(next) || next < MIN_QUIET_TURNS || next > MAX_QUIET_TURNS) return;
		if (next !== quietTurns) putBackIfRefused(onQuietTurns(next), setTurns, raw, () => String(room.current.quietTurns));
	};
	const [backends, setBackends] = useState<BackendChoice[]>([]);
	const [models, setModels] = useState<ConfigChoice[]>([]);

	useEffect(() => {
		setHours(String(idleHours));
	}, [idleHours]);

	const modelsRevision = useModelsRevision();

	useEffect(() => {
		void wire
			.command("backends.list", {})
			.then(setBackends)
			.catch(() => setBackends([]));
	}, []);

	// biome-ignore lint/correctness/useExhaustiveDependencies: modelsRevision is the room saying the list changed.
	useEffect(() => {
		let current = true;
		void wire
			.command("models.list", {})
			.then((next) => current && setModels(next))
			.catch(() => current && setModels([]));
		return () => {
			current = false;
		};
	}, [modelsRevision]);

	const commitHours = (raw: string) => {
		setHours(raw);
		const next = Number(raw);
		if (!Number.isInteger(next) || next < MIN_IDLE_HOURS || next > MAX_IDLE_HOURS) return;
		if (next !== idleHours) putBackIfRefused(onIdleHours(next), setHours, raw, () => String(room.current.idleHours));
	};

	// The agent is a list of its own, with what each needs, so it is a page under General.
	const [choosing, setChoosing] = useState(false);
	const agentName = backends.find((one) => one.id === defaultBackendId)?.name ?? "Hotline Agent";

	if (choosing) {
		return (
			<SettingsPage title="Agent" back={{ label: "General", onBack: () => setChoosing(false) }} meta={agentName} scope={scope?.desk}>
				<Group title="Built in" label="Agent for new teammates">
					{backends.length > 0 ? (
						<BackendPicker
							oneLine
							backends={backends}
							selected={defaultBackendId}
							name="setting-backend"
							labelledBy="setting-backend"
							onSelect={onBackend}
							onProviders={onProviders}
						/>
					) : (
						<EmptyRow>Reading agents…</EmptyRow>
					)}
				</Group>
				{refusal}
			</SettingsPage>
		);
	}

	// Checked in the code, not assumed (owner 2026-12-04): your name, the
	// accent, new teammates and conversations are the desk's room settings
	// (`settings.update` on the active desk); the theme and the shortcuts are
	// this window's, in this computer's localStorage (theme.ts, hotkeys.ts,
	// voice/dictation.ts). So the page says the desk once, and Appearance and
	// Shortcuts say this Mac on their rules.
	return (
		<SettingsPage title="General" scope={scope?.desk} onBack={onBack}>
			<Group title="You" where={scope?.desk}>
				<Row title="Your name" htmlFor="setting-person-name">
					<input
						id="setting-person-name"
						className="field set-inline-field"
						autoComplete="given-name"
						maxLength={100}
						placeholder="Your name"
						value={name}
						onChange={(event) => setName(event.target.value)}
						onBlur={commitName}
						onKeyDown={(event) => {
							if (event.key === "Enter") event.currentTarget.blur();
						}}
					/>
				</Row>
				<Row title="Accent">
					<Swatches value={accentOf(accent)} choices={ACCENTS} label="Accent" attribute="data-accent" onChange={onAccent} />
				</Row>
			</Group>
			<Group title="Appearance" where={scope?.computer}>
				<Row title="Theme">
					<Segmented value={theme} choices={THEMES} label="Theme" onChange={setTheme} />
				</Row>
			</Group>
			<HotkeysSection where={scope?.computer} />
			<Group title="New teammates" where={scope?.desk}>
				<OpenRow title="Agent" value={agentName} label={`Agent: ${agentName}`} onOpen={() => setChoosing(true)} />
				{(defaultBackendId === "hotline" || defaultBackendId === "") && (
					<Row title="Model">
						<Picker
							updown
							value={defaultModelId ?? ""}
							choices={[{ id: "", name: "Last used" }, ...models]}
							placeholder="Last used"
							label="Default model"
							onChange={(id) => onDefaultModel(id === "" ? null : id)}
						/>
					</Row>
				)}
			</Group>
			<Group title="Conversations" where={scope?.desk}>
				<Row title="New chapter after" detail="Hours of quiet" htmlFor="setting-idle">
					<NumberField id="setting-idle" value={hours} min={MIN_IDLE_HOURS} max={MAX_IDLE_HOURS} placeholder={String(DEFAULT_IDLE_HOURS)} onChange={commitHours} />
				</Row>
				{/* A message between teammates that has closed is removed this many days after it closed. */}
				<Row title="Keep closed messages" detail="Days after they close" htmlFor="setting-keep-days">
					<NumberField id="setting-keep-days" value={days} min={MIN_KEEP_DAYS} max={MAX_KEEP_DAYS} placeholder={String(DEFAULT_KEEP_DAYS)} onChange={commitDays} />
				</Row>
				{/* A teammate that begins this many quiet turns in an hour is paused with a card: to the person, times it works without them. */}
				<Row title="Pause a teammate after" detail="Turns an hour without you" htmlFor="setting-quiet-turns">
					<NumberField id="setting-quiet-turns" value={turns} min={MIN_QUIET_TURNS} max={MAX_QUIET_TURNS} placeholder={String(DEFAULT_QUIET_TURNS)} onChange={commitTurns} />
				</Row>
				{/* The desk archives a teammate nobody has used for this long: never its lead, a pinned one, one with a schedule, one waiting on the person or one at work. */}
				<Row title="Archive a teammate after" detail="Time with no activity">
					<Picker
						updown
						value={archiveAfterDays === null ? "" : String(archiveAfterDays)}
						// A number of days another window chose is shown as it is, beside the usual choices.
						choices={archiveAfterDays === null || ARCHIVE_AFTER.some((one) => one.id === String(archiveAfterDays)) ? ARCHIVE_AFTER : [...ARCHIVE_AFTER, { id: String(archiveAfterDays), name: `${archiveAfterDays} days` }]}
						placeholder="Never"
						label="Archive a teammate after"
						onChange={(id) => onArchiveAfter(id === "" ? null : Number(id))}
					/>
				</Row>
				{/* Off, the desk contacts no site an agent linked to: no card, picture or icon. */}
				<SwitchRow title="Link previews" checked={linkPreviews} switchTip="Cards, pictures, icons" onChange={onLinkPreviews} />
			</Group>
			{refusal}
		</SettingsPage>
	);
}
