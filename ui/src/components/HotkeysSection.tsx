import { Fragment, useEffect, useRef, useState, type KeyboardEvent } from "react";
import { matchChord, withCurrentKeys, CHORDS } from "../chords";
import { HOTKEYS, hotkeyFromPress, hotkeyLabel, setHotkey, setRecording, useHotkeyRefusals, useHotkeys, type HotkeyId } from "../hotkeys";
import { CloseIcon } from "../icons";
import { isDesktop, platform } from "../native";
import { FlatGroup } from "./settings/Group";
import { Segmented } from "../ui/Segmented";
import { SEND_AFTER_MS, setAfterDictation, useAfterDictation, useDictationAvailable, type AfterDictation } from "../voice/dictation";

const AFTER_CHOICES: { id: AfterDictation; name: string; title: string }[] = [
	{ id: "send", name: "Send", title: `Sent ${SEND_AFTER_MS / 1000} seconds after you stop, unless you press Esc` },
	{ id: "leave", name: "Don't send", title: "The words stay in the box for you to send" },
];

const HOLD = platform() === "macos" ? "Hold Control, Option or Command, then press a key." : "Hold Ctrl or Alt, then press a key.";

/**
 * Settings › General › Shortcuts: the keys that work from any app on this
 * computer (hotkeys.ts). Each row records new keys, turns its shortcut off,
 * and says when the system would not give Hotline the keys. Dictate, and
 * what becomes of dictated words, are offered only where this Mac can
 * dictate.
 */
export function HotkeysSection({ where }: { where?: string | undefined } = {}) {
	const bindings = useHotkeys();
	const refused = useHotkeyRefusals();
	const dictation = useDictationAvailable();
	const after = useAfterDictation();
	if (!isDesktop()) return null;
	const rows = HOTKEYS.filter((hotkey) => hotkey.id !== "dictate" || dictation);
	return (
		<FlatGroup title="Shortcuts" where={where}>
			{rows.map((hotkey) => (
				<Fragment key={hotkey.id}>
					<HotkeyRow
						id={hotkey.id}
						label={hotkey.label}
						under={hotkey.id === "dictate" ? "Tap to start and stop, or hold while you talk" : undefined}
						keys={bindings[hotkey.id]}
						refusal={refused[hotkey.id]}
						usedBy={(accelerator) => rows.find((other) => other.id !== hotkey.id && bindings[other.id] === accelerator)?.label}
					/>
					{hotkey.id === "dictate" && (
						<div className="group-row">
							<span className="group-row-text">
								<span className="group-row-title">After dictating</span>
							</span>
							<Segmented value={after} choices={AFTER_CHOICES} label="After dictating" onChange={setAfterDictation} />
						</div>
					)}
				</Fragment>
			))}
			{/* Where this Mac can dictate, Dictate's own line says how; the calls need no word beyond their names. */}
			{!dictation && <p className="group-hint">Work from any app. Press again to hang up.</p>}
		</FlatGroup>
	);
}

function HotkeyRow({
	id,
	label,
	under,
	keys,
	refusal,
	usedBy,
}: {
	id: HotkeyId;
	label: string;
	/** The row's quiet second line, while nothing more pressing is said there. */
	under: string | undefined;
	keys: string;
	refusal: string | undefined;
	usedBy(accelerator: string): string | undefined;
}) {
	const [recording, setRecordingHere] = useState(false);
	const [note, setNote] = useState<string | null>(null);
	// A Space that finished recording would otherwise click the key on its way up and start again.
	const swallowKeyUp = useRef(false);

	// The shortcuts let go while keys are recorded, so pressing the ones
	// already bound reaches this field instead of doing their job.
	useEffect(() => {
		if (!recording) return;
		setRecording(true);
		return () => setRecording(false);
	}, [recording]);

	const record = (event: KeyboardEvent<HTMLButtonElement>) => {
		const press = event.nativeEvent;
		// Tab still moves on, and leaving the field stops recording.
		if (press.key === "Tab" && !press.ctrlKey && !press.altKey && !press.metaKey) return;
		event.preventDefault();
		event.stopPropagation();
		const held = press.ctrlKey || press.altKey || press.metaKey || press.shiftKey;
		if (press.key === "Escape" && !held) {
			setRecordingHere(false);
			setNote(null);
			return;
		}
		const accelerator = hotkeyFromPress(press);
		if (accelerator === null) {
			if (!["Control", "Alt", "Shift", "Meta"].includes(press.key)) setNote(HOLD);
			return;
		}
		const other = usedBy(accelerator);
		if (other !== undefined) {
			setNote(`${other} already uses ${hotkeyLabel(accelerator)}.`);
			return;
		}
		const chord = matchChord(press);
		if (chord !== null) {
			const row = CHORDS.find((one) => one.id === chord || (one.id === "teammate-seat" && chord.startsWith("teammate-")));
			setNote(`${withCurrentKeys(row!).keys} is Hotline's own ${row!.label} shortcut.`);
			return;
		}
		setHotkey(id, accelerator);
		setRecordingHere(false);
		setNote(null);
		swallowKeyUp.current = true;
	};

	const message = note ?? refusal;
	return (
		<div className="group-row hotkey-row">
			<span className="group-row-text">
				<span className="group-row-title">{label}</span>
				{message !== undefined ? (
					<span className={`group-row-detail whitespace-normal ${note === null ? "text-danger" : ""}`}>{message}</span>
				) : (
					under !== undefined && <span className="group-row-detail whitespace-normal">{under}</span>
				)}
			</span>
			<span className="flex items-center gap-1">
				{keys !== "" && !recording && (
					<button type="button" className="chip-x hotkey-clear" title="Turn off" aria-label={`Turn off the ${label} shortcut`} onClick={() => setHotkey(id, "")}>
						<CloseIcon />
					</button>
				)}
				<button
					type="button"
					className="control hotkey-key"
					data-off={keys === "" && !recording ? "" : undefined}
					aria-label={recording ? `Press the keys for ${label}` : `${label} shortcut: ${keys === "" ? "off" : hotkeyLabel(keys)}. Change`}
					aria-pressed={recording}
					onClick={() => {
						setNote(null);
						setRecordingHere(true);
					}}
					onKeyDown={recording ? record : undefined}
					onKeyUp={(event) => {
						if (!swallowKeyUp.current) return;
						swallowKeyUp.current = false;
						event.preventDefault();
					}}
					onBlur={() => {
						setRecordingHere(false);
						setNote(null);
					}}
				>
					{recording ? "Press keys…" : keys === "" ? "Off" : <kbd className="kbd">{hotkeyLabel(keys)}</kbd>}
				</button>
			</span>
		</div>
	);
}
