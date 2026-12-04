import { useEffect, useState } from "react";
import { useCommitOnLeave } from "../../commitOnLeave";
import type { BackendChoice, ConfigChoice } from "../../generated/contract";
import { DEFAULT_IDLE_HOURS, DEFAULT_KEEP_DAYS, DEFAULT_QUIET_TURNS, useModelsRevision } from "../../room";
import { Fold, toggled } from "../../ui/Fold";
import { Picker } from "../../ui/Menu";
import { type Accent, ACCENTS, accentOf } from "../../accent";
import { setTheme, THEMES, useTheme } from "../../theme";
import { Segmented } from "../../ui/Segmented";
import { Swatches } from "../../ui/Swatches";
import { wire } from "../../wire";
import { BackendPicker } from "../BackendPicker";
import { HotkeysSection } from "../HotkeysSection";
import { FlatGroup, type Scope } from "./Group";

const MIN_IDLE_HOURS = 1;
const MAX_IDLE_HOURS = 336;
/** The days a closed message between teammates is kept: the desk takes 1 to 3650 (`inboxKeepDays`). */
const MIN_KEEP_DAYS = 1;
const MAX_KEEP_DAYS = 3650;
/** The quiet turns a teammate may begin in an hour before it is paused: the desk takes 1 to 1000 (`quietTurnsPerHour`). */
const MIN_QUIET_TURNS = 1;
const MAX_QUIET_TURNS = 1000;

/**
 * A number that finishes a sentence ("after 8 quiet hours"): a real field,
 * drawn as the number underlined in the instrument face rather than a box,
 * as wide as what is typed in it.
 */
function NumberWords({
	id,
	value,
	min,
	max,
	fallback,
	words,
	onChange,
}: {
	id: string;
	value: string;
	min: number;
	max: number;
	fallback: number;
	words: string;
	onChange(raw: string): void;
}) {
	const shown = value === "" ? String(fallback) : value;
	return (
		<span className="flat-sentence">
			<input
				id={id}
				type="number"
				className="flat-number"
				style={{ width: `${Math.max(shown.length, 1) + 1}ch` }}
				min={min}
				max={max}
				step={1}
				placeholder={String(fallback)}
				value={value}
				onChange={(event) => onChange(event.target.value)}
			/>
			{words}
		</span>
	);
}

/** A row's title over its quiet second line. */
function RowText({ title, htmlFor }: { title: string; htmlFor?: string }) {
	return htmlFor === undefined ? (
		<span className="group-row-text">
			<span className="group-row-title">{title}</span>
		</span>
	) : (
		<label className="group-row-text" htmlFor={htmlFor}>
			<span className="group-row-title">{title}</span>
		</label>
	);
}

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
	linkPreviews,
	onLinkPreviews,
	onBackend,
	onDefaultModel,
	onProviders,
	scope,
}: {
	personName: string;
	onPersonName(name: string): void;
	accent: string;
	onAccent(accent: Accent): void;
	idleHours: number;
	defaultBackendId: string;
	defaultModelId: string | null;
	onIdleHours(hours: number): void;
	keepDays: number;
	onKeepDays(days: number): void;
	quietTurns: number;
	onQuietTurns(turns: number): void;
	linkPreviews: boolean;
	onLinkPreviews(on: boolean): void;
	onBackend(id: string): void;
	onDefaultModel(id: string | null): void;
	onProviders: (() => void) | undefined;
	/** Where each group is kept, said only with more than one desk in the window. */
	scope?: Scope;
}) {
	const theme = useTheme();
	const [name, setName] = useState(personName);
	useEffect(() => setName(personName), [personName]);
	const commitName = () => {
		const next = name.trim();
		setName(next);
		if (next !== personName) onPersonName(next);
	};
	useCommitOnLeave(commitName);
	const [hours, setHours] = useState(String(idleHours));
	const [days, setDays] = useState(String(keepDays));
	useEffect(() => setDays(String(keepDays)), [keepDays]);
	const commitDays = (raw: string) => {
		setDays(raw);
		const next = Number(raw);
		if (!Number.isInteger(next) || next < MIN_KEEP_DAYS || next > MAX_KEEP_DAYS) return;
		if (next !== keepDays) onKeepDays(next);
	};
	const [turns, setTurns] = useState(String(quietTurns));
	useEffect(() => setTurns(String(quietTurns)), [quietTurns]);
	const commitTurns = (raw: string) => {
		setTurns(raw);
		const next = Number(raw);
		if (!Number.isInteger(next) || next < MIN_QUIET_TURNS || next > MAX_QUIET_TURNS) return;
		if (next !== quietTurns) onQuietTurns(next);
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
		if (next !== idleHours) onIdleHours(next);
	};

	const [open, setOpen] = useState<"agent" | "model" | null>(null);
	const agentName = backends.find((one) => one.id === defaultBackendId)?.name ?? "Hotline Agent";
	const modelName = defaultModelId === null ? "Last used" : (models.find((one) => one.id === defaultModelId)?.name ?? defaultModelId);

	// Checked in the code, not assumed (owner 2026-12-04): your name, the
	// accent, new teammates and conversations are the desk's room settings
	// (`settings.update` on the active desk); the theme and the shortcuts are
	// this window's, in this computer's localStorage (theme.ts, hotkeys.ts,
	// voice/dictation.ts). So the accent is under You, beside your name, and
	// the theme has Appearance to itself: a group's rule says one place.
	return (
		<>
			<FlatGroup title="You" where={scope?.desk}>
				<div className="group-row">
					<RowText title="Your name" htmlFor="setting-person-name" />
					<input
						id="setting-person-name"
						className="field flat-field"
						autoComplete="given-name"
						maxLength={100}
						placeholder="Your name"
						value={name}
						onChange={(event) => setName(event.target.value)}
						onBlur={commitName}
						onKeyDown={(event) => { if (event.key === "Enter") event.currentTarget.blur(); }}
					/>
				</div>
				<div className="group-row">
					<RowText title="Accent" />
					<Swatches value={accentOf(accent)} choices={ACCENTS} label="Accent" attribute="data-accent" onChange={onAccent} />
				</div>
			</FlatGroup>
			<FlatGroup title="Appearance" where={scope?.computer}>
				<div className="group-row">
					<RowText title="Theme" />
					<Segmented value={theme} choices={THEMES} label="Theme" onChange={setTheme} />
				</div>
			</FlatGroup>
			<HotkeysSection where={scope?.computer} />
			<FlatGroup title="New teammates" where={scope?.desk}>
				<Fold title="Agent" value={agentName} chevron open={open === "agent"} onToggle={() => setOpen((was) => toggled(was, "agent"))}>
					{backends.length > 0 ? (
						<BackendPicker
							backends={backends}
							selected={defaultBackendId}
							name="setting-backend"
							labelledBy="setting-backend"
							onSelect={onBackend}
							onProviders={onProviders}
						/>
					) : (
						<p className="text-sm text-ink-3">Reading which agents this computer can start…</p>
					)}
				</Fold>
				{(defaultBackendId === "hotline" || defaultBackendId === "") && (
					<Fold title="Model" value={modelName} chevron open={open === "model"} onToggle={() => setOpen((was) => toggled(was, "model"))}>
						<Picker
							field
							value={defaultModelId ?? ""}
							choices={[{ id: "", name: "Last used" }, ...models]}
							placeholder="Last used"
							label="Default model"
							onChange={(id) => onDefaultModel(id === "" ? null : id)}
						/>
					</Fold>
				)}
			</FlatGroup>
			<FlatGroup title="Conversations" where={scope?.desk}>
				<div className="group-row">
					<RowText title="Start a new chapter after" htmlFor="setting-idle" />
					<NumberWords id="setting-idle" value={hours} min={MIN_IDLE_HOURS} max={MAX_IDLE_HOURS} fallback={DEFAULT_IDLE_HOURS} words="quiet hours" onChange={commitHours} />
				</div>
				{/* A message between teammates that has closed is removed this many days after it closed. */}
				<div className="group-row">
					<RowText title="Keep closed messages for" htmlFor="setting-keep-days" />
					<NumberWords id="setting-keep-days" value={days} min={MIN_KEEP_DAYS} max={MAX_KEEP_DAYS} fallback={DEFAULT_KEEP_DAYS} words="days" onChange={commitDays} />
				</div>
				{/* A teammate that begins this many quiet turns in an hour is paused with a card: to the person, times it works without them. */}
				<div className="group-row">
					<RowText title="Pause a teammate that works" htmlFor="setting-quiet-turns" />
					<NumberWords id="setting-quiet-turns" value={turns} min={MIN_QUIET_TURNS} max={MAX_QUIET_TURNS} fallback={DEFAULT_QUIET_TURNS} words="times an hour without you" onChange={commitTurns} />
				</div>
				{/* Off, the desk contacts no site an agent linked to: no card, picture or icon. */}
				<label className="group-row group-row-choice" title="Cards, pictures, icons">
					<RowText title="Link previews" />
					<input type="checkbox" role="switch" className="switch" aria-label="Link previews" aria-checked={linkPreviews} checked={linkPreviews} onChange={(event) => onLinkPreviews(event.target.checked)} />
				</label>
			</FlatGroup>
		</>
	);
}
