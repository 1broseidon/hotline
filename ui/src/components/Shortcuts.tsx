import { type Chord, CHORDS, CHORD_GROUPS, withCurrentKeys } from "../chords";
import { useHotkeys } from "../hotkeys";
import { isDesktop } from "../native";
import { useDictationAvailable } from "../voice/dictation";
import { Group } from "./settings/Group";
import { Footnote, Keycap, Row } from "./settings/Rows";

/**
 * Every chord the window hears, as a section of Settings. The rows are the table the
 * keydown handler matches, so a shortcut Help forgot is not a shortcut.
 * The system-wide ones show the keys picked in Settings › General, and
 * only where this computer can do what they do.
 */
export function ShortcutsSection() {
	useHotkeys();
	const dictation = useDictationAvailable();
	const offered = (chord: Chord) => chord.hotkey === undefined || (isDesktop() && (chord.hotkey !== "dictate" || dictation));
	return (
		<>
			{CHORD_GROUPS.map((group) => {
				const rows = CHORDS.filter((chord) => chord.group === group.id && offered(chord)).map(withCurrentKeys);
				if (rows.length === 0) return null;
				return (
					<Group key={group.id} title={group.title} count={rows.length}>
						{rows.map((chord) => (
							<Row key={chord.id} title={chord.label}>
								{chord.keys === "" ? <Keycap off>Off</Keycap> : <Keys keys={chord.keys} />}
							</Row>
						))}
						{group.id === "anywhere" && <Footnote>Set in General</Footnote>}
					</Group>
				);
			})}
		</>
	);
}

function Keys({ keys }: { keys: string }) {
	const parts = keys.split("+");
	return (
		<span className="set-keys">
			<span className="sr-only">{keys}</span>
			<span className="set-keys" aria-hidden="true">
				{parts.map((part, index) => (
					// biome-ignore lint/suspicious/noArrayIndexKey: a chord can press the same key twice; its place is what tells them apart.
					<Keycap key={`${part}-${index}`}>{part}</Keycap>
				))}
			</span>
		</span>
	);
}
