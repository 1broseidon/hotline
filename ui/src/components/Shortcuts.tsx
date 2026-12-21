import { CHORDS, CHORD_GROUPS } from "../chords";
import { HotkeysSection } from "./HotkeysSection";
import { Group } from "./settings/Group";
import { Keycap, Row } from "./settings/Rows";

/**
 * Every chord the window hears, as a section of Settings. First the keys
 * that work from any app on this computer, which are set here
 * (HotkeysSection); then the window's own, read only. Those rows are the
 * table the keydown handler matches, so a shortcut Help forgot is not a
 * shortcut.
 */
export function ShortcutsSection() {
	return (
		<>
			<HotkeysSection />
			{CHORD_GROUPS.filter((group) => group.id !== "anywhere").map((group) => {
				const rows = CHORDS.filter((chord) => chord.group === group.id);
				if (rows.length === 0) return null;
				return (
					<Group key={group.id} title={group.title}>
						{rows.map((chord) => (
							<Row key={chord.id} title={chord.label}>
								{chord.keys === "" ? <Keycap off>Off</Keycap> : <Keys keys={chord.keys} />}
							</Row>
						))}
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
