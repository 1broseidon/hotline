import { Fragment, useEffect, useRef, useState, type KeyboardEvent } from "react";
import { matchChord, CHORDS } from "../chords";
import { HOTKEYS, hotkeyFromPress, hotkeyLabel, setHotkey, setRecording, useHotkeyRefusals, useHotkeys, type HotkeyId } from "../hotkeys";
import { isDesktop, platform } from "../native";
import { Group } from "./settings/Group";
import { Keycap, Row, RowText } from "./settings/Rows";
import { Segmented } from "../ui/Segmented";
import { SEND_AFTER_MS, setAfterDictation, useAfterDictation, useDictationAvailable, type AfterDictation } from "../voice/dictation";

const AFTER_CHOICES: { id: AfterDictation; name: string; title: string }[] = [
	{ id: "send", name: "Send", title: `Sends after ${SEND_AFTER_MS / 1000}s` },
	{ id: "leave", name: "Don't send", title: "Stays in the box" },
];

const HOLD = platform() === "macos" ? "Add Control, Option or Command" : "Add Ctrl or Alt";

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
		<Group title="Shortcuts" where={where}>
			{rows.map((hotkey) => (
				<Fragment key={hotkey.id}>
					<HotkeyRow
						id={hotkey.id}
						label={hotkey.label}
						under={hotkey.id === "dictate" ? "Tap or hold" : undefined}
						keys={bindings[hotkey.id]}
						refusal={refused[hotkey.id]}
						usedBy={(accelerator) => rows.find((other) => other.id !== hotkey.id && bindings[other.id] === accelerator)?.label}
					/>
					{hotkey.id === "dictate" && (
						<Row title="After dictating">
							<Segmented value={after} choices={AFTER_CHOICES} label="After dictating" onChange={setAfterDictation} />
						</Row>
					)}
				</Fragment>
			))}
		</Group>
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
		// Delete while recording turns the shortcut off: the row says so while it listens.
		if ((press.key === "Backspace" || press.key === "Delete") && !held) {
			setHotkey(id, "");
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
			setNote(`${other} already uses ${hotkeyLabel(accelerator)}`);
			return;
		}
		const chord = matchChord(press);
		if (chord !== null) {
			const row = CHORDS.find((one) => one.id === chord || (one.id === "teammate-seat" && chord.startsWith("teammate-")));
			setNote(`Hotline uses it for ${row!.label}`);
			return;
		}
		setHotkey(id, accelerator);
		setRecordingHere(false);
		setNote(null);
		swallowKeyUp.current = true;
	};

	const message = note ?? refusal ?? (recording ? (keys === "" ? "Press the keys" : "Press keys · ⌫ turns off") : undefined);
	// One line under the name: what went wrong or what to press, else what the keys do.
	return (
		<div className="set-row hotkey-row">
			<RowText title={label} detail={message ?? under} tone={note === null && refusal !== undefined ? "danger" : undefined} />
			<span className="set-end">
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
					{recording ? <Keycap>Press keys…</Keycap> : keys === "" ? <Keycap off>Off</Keycap> : <Keycap>{hotkeyLabel(keys)}</Keycap>}
				</button>
			</span>
		</div>
	);
}
