import { useEffect, useState } from "react";
import type { CapabilityJob, CapabilityOptions } from "../generated/contract";
import { Refusal, refused, type Refused } from "../ui/Refusal";
import { Picker } from "../ui/Menu";
import { wire } from "../wire";
import { Group } from "./settings/Group";
import { type Back, SettingsPage } from "./settings/Page";
import { FormFoot, FormRow, OpenRow, PrimaryButton, Row, SwitchRow, TextKey } from "./settings/Rows";
import { deviceTranscription } from "../voice/transcription";
import { useOnThisComputer } from "./settings/scope";
import { setHearOnThisMac, setInterruptBySpeaking, useHearOnThisMac, useInterruptBySpeaking } from "../voice/hearing";
import {
	acknowledgeOf,
	acknowledgePatch,
	AUTOMATIC,
	CALL_WORDS,
	callFront,
	callKind,
	callModelChoices,
	callModelId,
	callModelPick,
	callRows,
	carriedEffort,
	chosenLive,
	choicesFor,
	currentId,
	currentVoiceId,
	effortChoices,
	effortsOf,
	frontPatch,
	IMAGES_OFF_CHOICE,
	listenForOf,
	listenForPatch,
	OFF,
	parseWords,
	type PickerChoice,
	shortModel,
	speechChoices,
	speechLine,
	splitPickId,
	splitVoiceId,
	stored,
	transcriptionLine,
	voiceLabel,
	voicePatch,
	whereTag,
	type Stored,
} from "../useFor";

/** The Transcription picker's own choice: this Mac's recognizer, not a provider. Provider ids never start with a bar. */
const ON_THIS_MAC = "|this-mac";
/** The desk's own models, as the core names their provider. */
const ON_THE_DESK = "local";

/**
 * Which connected provider and model makes images (what it may spend is
 * Budgets, below). It sits under Providers' connections because it is about
 * them: the picker lists only what is already connected, grouped by
 * provider, and Automatic, the first choice, is the key being absent — the
 * desk picks the first provider that can. How calls run is Settings › Voice
 * (`CallSettings`).
 */
export function UseFor({
	options,
	onChanged,
}: {
	options: CapabilityOptions;
	/** The options are stale: ask for them again. */
	onChanged(): void;
}) {
	const { write, refusal } = useWrite(onChanged, CHOICE_FAILED);
	return (
		<>
			<JobRow
				title="Image model"
				detail={options.images.selected?.providerId === OFF ? "Teammates cannot make images" : inUse(options.images)}
				shown={options.images.selected?.providerId === OFF ? undefined : inUseShown(options.images)}
				job={options.images}
			>
				<Picker
					updown
					value={currentId(options.images)}
					choices={withOff(shortChoices(options.images))}
					placeholder="Automatic"
					label="Model for images"
					onChange={(id) => {
						const next = pickModel(id);
						void write({ images: next === null ? null : stored(next.provider, next.model) });
					}}
				/>
			</JobRow>
			{refusal !== null && <Refusal {...refusal} />}
		</>
	);
}

const CHOICE_FAILED = "Couldn't save the choice";

/**
 * Every write is one `settings.update` of the whole setting, so the voice
 * object is merged from what the room holds and not rebuilt from the
 * options, which would drop the caps and the fallback. It answers whether
 * the desk took it, so what the window does beside it (letting go of this
 * Mac's recognizer, leaving a page) waits for a yes. A refusal is said in
 * `failed`, with the desk's own words behind it.
 */
function useWrite(onChanged: () => void, failed: string): { write(patch: Record<string, unknown>): Promise<boolean>; refusal: Refused | null } {
	const [refusal, setRefusal] = useState<Refused | null>(null);
	const write = (patch: Record<string, unknown>) => {
		setRefusal(null);
		return wire
			.command("settings.update", { patch })
			.then(() => {
				onChanged();
				return true;
			})
			.catch((error: unknown) => {
				setRefusal(refused(failed, error));
				return false;
			});
	};
	return { write, refusal };
}

function pickModel(id: string): Stored | null {
	if (id === AUTOMATIC) return null;
	const { providerId, modelId } = splitPickId(id);
	return stored(providerId, modelId);
}

/**
 * How calls run, to the desk or to a teammate, and the rows that choice
 * has. A live model (Grok Voice, GPT-Live, GPT Realtime) hears, talks and
 * runs the teammate's lookups itself in one stream, so it has only its
 * voice; it is listed once for every connected login or key that runs it,
 * since that decides who pays, and never for a provider that is not
 * connected. Turn by turn is the teammate answering on its own model while
 * the desk transcribes and speaks, so it has Transcription and Speech, and
 * the words the desk's own models listen for once one is installed. The
 * call assistant answers calls to the desk either way. Settings › Voice
 * holds it, over the page of the desk's own models.
 */
export function CallSettings({
	options,
	voice,
	onChanged,
	onWords,
}: {
	options: CapabilityOptions;
	/** `settings.voice` as written, so a write to one job keeps the rest. */
	voice: unknown;
	/** The options are stale: ask for them again. */
	onChanged(): void;
	/** Opens the page of words the desk's models listen for. */
	onWords?: (() => void) | undefined;
}) {
	const { write, refusal } = useWrite(onChanged, CHOICE_FAILED);
	const live = options.live ?? [];
	const front = callFront(voice, live);
	const kind = callKind(front);
	const rows = callRows(kind);
	const chosen = chosenLive(live, front);
	const setVoice = (job: "stt" | "tts" | "dispatcher", choice: Stored | null) => {
		void write({ voice: voicePatch(voice, job, choice) });
	};
	const words = CALL_WORDS[kind];
	const detail = kind === "live" && chosen === undefined ? "Not connected" : words.detail;
	const onDesk = options.stt.options.some((one) => one.providerId === ON_THE_DESK);
	const saved = listenForOf(voice);
	// The rule says no place: the desk keeps how calls run, but
	// Transcription on this Mac and Interrupt by speaking are this window's,
	// so they are offered only while the desk is this computer's.
	return (
		<Group title="Calls">
			<Row title="Model" detail={detail} tone={kind === "live" && chosen === undefined ? "warn" : undefined}>
				<Picker
					updown
					value={callModelId(live, front)}
					choices={callModelChoices(live, front)}
					placeholder="Hotline Voice"
					label="Model for calls"
					onChange={(id) => void write({ voice: frontPatch(voice, callModelPick(id)) })}
				/>
			</Row>
			{rows.includes("Voice") && chosen !== undefined && (
				<Row title="Voice" detail={`${voiceLabel(front.voices[chosen.front] ?? chosen.voices[0] ?? "")} on ${chosen.providerName}`}>
					<Picker
						updown
						value={front.voices[chosen.front] ?? chosen.voices[0] ?? ""}
						choices={chosen.voices.map((id) => ({ id, name: voiceLabel(id) }))}
						placeholder="Voice"
						label={`Voice for ${chosen.name}`}
						onChange={(id) => void write({ voice: frontPatch(voice, { provider: chosen.front, credential: chosen.credential, voice: { provider: chosen.front, voice: id } }) })}
					/>
				</Row>
			)}
			{rows.includes("Transcription") && <Transcription options={options} voice={voice} write={write} />}
			{rows.includes("Speech") && (
				<JobRow title="Speech" detail={detailWithPlace(speechLine(options.tts), whereTag(options.tts, options.deviceName))} job={options.tts}>
					<Picker
						updown
						value={currentVoiceId(options.tts)}
						choices={speechChoices(options.tts)}
						placeholder="Automatic"
						label="Speech"
						onChange={(id) => {
							if (id === AUTOMATIC) return setVoice("tts", null);
							const { providerId, modelId, voiceId } = splitVoiceId(id);
							setVoice("tts", stored(providerId, modelId, voiceId));
						}}
					/>
				</JobRow>
			)}
			{rows.includes("Call assistant") && (
				<JobRow title="Call assistant" detail="Answers desk calls" job={options.dispatcher}>
					<Picker
						updown
						value={currentId(options.dispatcher)}
						choices={shortChoices(options.dispatcher)}
						placeholder="Automatic"
						label="Model for the call assistant"
						onChange={(id) => {
							const next = pickModel(id);
							setVoice("dispatcher", next === null ? null : stored(next.provider, next.model, undefined, carriedEffort(options.dispatcher, next.provider, next.model)));
						}}
					/>
				</JobRow>
			)}
			{rows.includes("Call assistant") && effortsOf(options.dispatcher).length > 0 && (
				<Row title="Assistant thinking">
					<Picker
						updown
						value={options.dispatcher.selected?.effort ?? AUTOMATIC}
						choices={effortChoices(options.dispatcher)}
						placeholder="Default thinking"
						label="Call assistant thinking"
						onChange={(id) => {
							const selected = options.dispatcher.selected;
							if (selected === undefined) return;
							setVoice("dispatcher", stored(selected.providerId, selected.modelId, undefined, id === AUTOMATIC ? undefined : id));
						}}
					/>
				</Row>
			)}
			{rows.includes("Acknowledge") && (
				// The call assistant says a short line in the teammate's voice while its model starts (voice.md).
				<SwitchRow
					title="Fill the pause"
					detail="A short line while it thinks"
					label="Acknowledge while the teammate thinks"
					switchTip="Covers the wait"
					checked={acknowledgeOf(voice)}
					onChange={(on) => void write({ voice: acknowledgePatch(voice, on) })}
				/>
			)}
			{rows.includes("Interrupt") && <InterruptBySpeaking />}
			{rows.includes("Transcription") && onDesk && onWords !== undefined && (
				<OpenRow title="Words to listen for" value={saved.length === 0 ? "None" : saved.join(", ")} label="Words to listen for" onOpen={onWords} />
			)}
			{refusal !== null && <Refusal {...refusal} />}
		</Group>
	);
}

/** A job's line and where it runs, in one line: "Parakeet · free · on this Mac". */
function detailWithPlace(line: string, place: string | undefined): string {
	return [line, place].filter((part) => part !== undefined && part !== "").join(" · ");
}

/**
 * Turn by turn's Transcription: the model that turns what is said into
 * words, which only Turn by turn uses; the desk's own free models are
 * downloaded on the Voice models page. This Mac's own recognizer is offered
 * too where the window has one (macOS's speech recognition, so only ever
 * on a Mac), for calls placed from this window, while the desk is this
 * computer's.
 */
function Transcription({
	options,
	voice,
	write,
}: {
	options: CapabilityOptions;
	voice: unknown;
	write(patch: Record<string, unknown>): Promise<boolean>;
}) {
	// This Mac's recognizer is this window's choice, so a page about another computer's desk shows only that desk's.
	const engine = useSpeechOnThisMac();
	const here = useOnThisComputer();
	const hearsHere = engine !== null && here;
	const hearHere = useHearOnThisMac() && hearsHere;
	const job = options.stt;
	const choices: PickerChoice[] = [...(hearsHere ? [{ id: ON_THIS_MAC, name: "On this Mac", group: "This Mac" }] : []), ...shortChoices(job)];
	return (
		<JobRow
			title="Transcription"
			detail={hearHere ? "Apple speech · free" : detailWithPlace(transcriptionLine(job), whereTag(job, options.deviceName))}
			job={job}
			ownChoice={hearsHere}
		>
			<Picker
				updown
				value={hearHere ? ON_THIS_MAC : currentId(job)}
				choices={choices}
				placeholder="Automatic"
				label="Transcription"
				onChange={(id) => {
					if (id === ON_THIS_MAC) return setHearOnThisMac(true);
					// This Mac's recognizer is let go only once the desk took the
					// other choice: refused, the window still hears on this Mac.
					// Another computer's desk leaves this Mac's choice alone.
					void write({ voice: voicePatch(voice, "stt", pickModel(id)) }).then((saved) => {
						if (saved && hearsHere) setHearOnThisMac(false);
					});
				}}
			/>
		</JobRow>
	);
}

/**
 * Which of this Mac's engines would hear a call placed from this window
 * (see voice/call.ts), or null where none can; asked without a prompt.
 */
function useSpeechOnThisMac(): string | null {
	const [engine, setEngine] = useState<string | null>(null);
	useEffect(() => {
		let current = true;
		void deviceTranscription()?.capability().then((capability) => {
			if (current) setEngine(capability.available ? (capability.engine ?? "") : null);
		});
		return () => {
			current = false;
		};
	}, []);
	return engine;
}

/**
 * Talking over the teammate interrupts a Turn by turn call (voice/bargeIn.ts).
 * Offered only where it works: this Mac hears the call with its analyzer,
 * whose echo-cancelled channel it listens to. This computer's choice, on
 * until the person switches it off, and offered only while the desk is
 * this computer's.
 */
function InterruptBySpeaking() {
	const engine = useSpeechOnThisMac();
	const on = useInterruptBySpeaking();
	const here = useOnThisComputer();
	const hears = useHearOnThisMac();
	if (!here || !hears || engine !== "apple-analyzer") return null;
	return (
		<SwitchRow
			title="Interrupt by speaking"
			detail="Best with headphones"
			checked={on}
			onChange={setInterruptBySpeaking}
		/>
	);
}

/** The same, with the model's id in mono: "OpenAI · gpt-image-2". */
function inUseShown(job: CapabilityJob): React.ReactNode {
	const pick = job.selected ?? job.automatic;
	if (pick === undefined || pick.modelId === undefined) return undefined;
	return (
		<>
			{pick.providerName} · <span className="set-mono">{shortModel(pick.modelId)}</span>
		</>
	);
}

/** What a job runs on now, as its row's second line. */
function inUse(job: CapabilityJob): string {
	const pick = job.selected ?? job.automatic;
	if (pick === undefined) return job.options.length > 0 ? "Choose a provider for images" : "Nothing connected can do this";
	return [pick.providerName, pick.modelId === undefined ? undefined : shortModel(pick.modelId)].filter(Boolean).join(" · ");
}

/** The picker's own words stay short: the row's second line says what Automatic comes to. */
function shortChoices(job: CapabilityJob): PickerChoice[] {
	return choicesFor(job).map((choice) => (choice.id === AUTOMATIC ? { ...choice, name: "Automatic" } : choice));
}

/** Off, last: choicesFor lists a pick no provider offers as "Not connected", which Off is not. */
function withOff(choices: PickerChoice[]): PickerChoice[] {
	return [...choices.filter((choice) => choice.id !== IMAGES_OFF_CHOICE.id), IMAGES_OFF_CHOICE];
}

/**
 * The words the desk's own models listen for besides teammates' names:
 * names and product words a small model would otherwise spell as the
 * nearest common word (voice.md, Hearing on the desk). A page under Voice.
 */
export function ListenForPage({ voice, back, where, onChanged }: { voice: unknown; back: Back; where: string | undefined; onChanged(): void }) {
	const { write, refusal } = useWrite(onChanged, "Couldn't save the words");
	const saved = listenForOf(voice);
	const [text, setText] = useState(saved.join(", "));
	const changed = parseWords(text).join("\n") !== saved.join("\n");
	return (
		<SettingsPage title="Words to listen for" back={back} meta={saved.length === 0 ? "None yet" : `${saved.length} words`} scope={where}>
			<form
				onSubmit={(event) => {
					event.preventDefault();
					// Back only once the desk took them: refused, the page stays with the words typed and says why.
					void write({ voice: listenForPatch(voice, parseWords(text)) }).then((saved) => {
						if (saved) back.onBack();
					});
				}}
			>
				<Group title="Listen for">
					<FormRow wide label="Words" htmlFor="listen-for">
						<input id="listen-for" className="field" spellCheck={false} placeholder="Ophelia, Groq, Kubernetes" aria-label="Words to listen for" value={text} onChange={(event) => setText(event.target.value)} />
						<span className="set-hint">Names and product words</span>
					</FormRow>
				</Group>
				<FormFoot>
					<TextKey onClick={back.onBack}>Cancel</TextKey>
					<PrimaryButton type="submit" disabled={!changed}>
						Save
					</PrimaryButton>
				</FormFoot>
			</form>
			{refusal !== null && <Refusal {...refusal} />}
		</SettingsPage>
	);
}

/**
 * A job's row: its name and what it is for, then its pickers, or the
 * sentence that says what to connect.
 */
function JobRow({
	title,
	detail,
	shown,
	job,
	ownChoice = false,
	children,
}: {
	title: string;
	detail: string;
	/** The line as drawn, when it is more than its words (an id in mono); `detail` stays its words. */
	shown?: React.ReactNode;
	job: CapabilityJob;
	/** The picker offers a choice of its own besides the job's providers (this Mac's recognizer). */
	ownChoice?: boolean;
	children: React.ReactNode;
}) {
	const nothing = job.options.length === 0 && !ownChoice;
	const line = nothing ? (job.unavailable ?? detail) : detail;
	return (
		<Row title={title} detail={nothing || shown === undefined ? line : shown} tip={line} tone={nothing ? "warn" : undefined}>
			{!nothing && children}
		</Row>
	);
}
