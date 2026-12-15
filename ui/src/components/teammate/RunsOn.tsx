import { useEffect, useState } from "react";
import { useActiveDesk } from "../../desks";
import type { ComputerPlace, HostState, Persona, PlaceDesk } from "../../generated/contract";
import { confirmComputerMove } from "../../native";
import { type Choice, Picker } from "../../ui/Menu";
import { wire } from "../../wire";
import { visibleWords } from "../deskWords";
import { computerWord } from "../settings/format";
import { RowText } from "./rows";

const AUTOMATIC = "automatic";

/** Why a desk that keeps this computer's files cannot be chosen now, in two words. */
const CANNOT: Partial<Record<HostState, string>> = {
	occupied: "Running another computer", paused: "Paused on that desk", offline: "Offline", notShared: "Not offered",
	unsupported: "Needs an update", runtimeNeeded: "Cannot run computers", full: "Full", storageUnavailable: "Low on storage",
};

/**
 * Where a teammate's computer runs, as the desk it lives on says it, asked
 * when its Computer page opens and after each change to its computer:
 * never on a timer, since the desk asks each other desk how it stands.
 * None for a desk in no Space, and for a seat that may not place a
 * computer (a phone).
 */
export function useComputerPlace(persona: Persona) {
	const [place, setPlace] = useState<ComputerPlace | null>(null);
	// A choice that keeps the same computer (Automatic for a desk by hand) changes nothing the teammate's record shows.
	const [asked, setAsked] = useState(0);
	const standing = JSON.stringify(persona.computer ?? null);
	// biome-ignore lint/correctness/useExhaustiveDependencies: a change to the teammate's computer, or a choice just sent, is what reads its place again.
	useEffect(() => {
		let gone = false;
		void wire.command("spaces.placement", { personaId: persona.id }).then((seen) => { if (!gone) setPlace(Array.isArray(seen?.desks) ? seen : null); }).catch(() => { if (!gone) setPlace(null); });
		return () => { gone = true; };
	}, [persona.id, standing, asked]);
	return { place, read: () => setAsked((n) => n + 1) };
}

/** Whether the Space has a desk besides the teammate's own to speak of: one that can run its computer, or keeps its files. */
export function elsewhere(place: ComputerPlace | null): place is ComputerPlace {
	return place?.desks.some((desk) => desk.id !== place.here) === true;
}

function nameOf(place: ComputerPlace, id: string): string {
	const desk = place.desks.find((one) => one.id === id);
	if (!desk) return "another desk";
	const words = visibleWords(desk.name);
	return place.desks.some((one) => one.id !== id && visibleWords(one.name) === words) ? `${words} · ${desk.admission.slice(0, 6)}` : words;
}

/** Where the computer is now and why, in one line. */
function whereLine(place: ComputerPlace, local: boolean): string {
	if (place.on === null) return "Chosen when its computer first starts.";
	if (place.on === place.here) return `On ${local ? computerWord() : nameOf(place, place.on)}.`;
	return `On ${nameOf(place, place.on)} now. Its files are kept there.`;
}

/**
 * "Runs on": Automatic, or a desk by name. Automatic keeps a computer
 * where it is, so only a desk chosen by hand moves one, and that asks
 * first: the computer starts on the new desk and its files stay on the
 * old one. Under the row, where it is now; a sentence from the desk about
 * a host that is away takes that line's place.
 */
export function RunsOnRow({ persona, place, disabled, note, onPlace }: {
	persona: Persona;
	place: ComputerPlace;
	disabled: boolean;
	/** A further sentence for the line under the row, when nothing is wrong. */
	note?: string;
	/** Sends the choice: a desk by hand, this desk by hand, or neither for Automatic. */
	onPlace(to: { pin?: { desk: string; admission: string }; here: boolean }): void;
}) {
	const local = useActiveDesk()?.kind !== "remote";
	const can = (desk: PlaceDesk) => desk.state === "available" || desk.state === "inUse";
	const choices: Choice[] = [
		{ id: AUTOMATIC, name: "Automatic", detail: "Its own desk first, then the quickest to reach" },
		...place.desks.map((desk) => ({
			id: desk.id,
			name: nameOf(place, desk.id),
			...(can(desk)
				? desk.id === place.here ? { detail: "This desk" } : desk.files && desk.id !== place.on ? { detail: "Keeps earlier files" } : {}
				: { detail: CANNOT[desk.state] ?? "Unavailable", disabled: desk.id !== place.chosen }),
			group: "Desks",
		})),
	];
	const value = place.chosen ?? AUTOMATIC;
	const select = async (id: string) => {
		if (id === value) return;
		if (id === AUTOMATIC) return onPlace({ here: false });
		const desk = place.desks.find((one) => one.id === id);
		if (!desk) return;
		// Only a change of desk needs saying: a computer nowhere yet, or already there, loses nothing.
		if (place.on !== null && place.on !== id && !(await confirmComputerMove(visibleWords(persona.name), nameOf(place, id), nameOf(place, place.on), desk.files))) return;
		onPlace(id === place.here ? { here: true } : { pin: { desk: desk.id, admission: desk.admission }, here: false });
	};
	// A host that is away is named: the desk's own sentence cannot know what this window calls it.
	const away = place.on !== null && place.desks.find((one) => one.id === place.on)?.state === "offline";
	const trouble = away ? `Waiting for ${nameOf(place, place.on ?? "")} to reconnect. Its computer stays there.` : place.reason;
	return (
		<>
			<div className="group-row">
				<RowText title="Runs on" />
				<Picker updown value={value} choices={choices} placeholder="Automatic" label={`Where ${visibleWords(persona.name)}’s computer runs`}
					disabled={disabled} onChange={(id) => void select(id)} />
			</div>
			<p className={`group-hint pb-2.5${trouble ? " text-danger" : ""}`} role={trouble ? "status" : undefined}>
				{trouble ?? `${whereLine(place, local)}${note ? ` ${note}` : ""}`}
			</p>
		</>
	);
}
