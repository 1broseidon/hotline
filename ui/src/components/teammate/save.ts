import { useRef, useState } from "react";
import type { Persona } from "../../generated/contract";
import { type RosterEntry, wire } from "../../wire";
import { toldLine, useSenderName } from "./Always";

/** The part of a Settings page a change was made in, where the line about it is said. */
export type ToldUnder = "workspace" | "folders" | "computer" | "secrets" | "tools";

function toldUnder(patch: Partial<Persona>): ToldUnder | null {
	if ("cwd" in patch) return "workspace";
	if ("folders" in patch) return "folders";
	if ("computer" in patch) return "computer";
	if ("secretGrants" in patch || "secrets" in patch) return "secrets";
	if ("mcpPolicy" in patch) return "tools";
	return null;
}

/**
 * How a Settings page changes the teammate: one `persona.update` at a time,
 * the page's controls held while it is out, and the desk's refusal kept for
 * the page to say at its foot. Each page of Settings has its own, so a
 * refusal is said on the page that made the change. A change that grew
 * what the teammate reaches while senders hand it work unasked comes back
 * told: `told` is the one line the page says under that change, until the
 * next one (`roster` names the senders).
 *
 * `save` answers whether the desk took the change, so a field that drew
 * the change before sending it can put back what the teammate still has.
 * A change made while another is out (the goal left while the name is
 * still saving, whose fields are not held) waits its turn rather than
 * being dropped, so nothing typed is lost without a word.
 */
export function useTeammateSave(persona: Persona, roster: readonly RosterEntry[] = []) {
	const [busy, setBusy] = useState(false);
	const [refusal, setRefusal] = useState<string | null>(null);
	const [told, setTold] = useState<{ personaId: string; under: ToldUnder; line: string } | null>(null);
	const nameOf = useSenderName(roster);
	// The changes still out, in order, and how many, so the page is held until the last one lands.
	const queue = useRef<Promise<unknown>>(Promise.resolve());
	const out = useRef(0);
	const save = (patch: Partial<Persona>): Promise<boolean> => {
		out.current += 1;
		setBusy(true);
		setRefusal(null);
		setTold(null);
		const sent = queue.current
			.then(() => wire.command("persona.update", { id: persona.id, patch }))
			.then((saved) => {
				const under = toldUnder(patch);
				if (saved.told !== undefined && under !== null) setTold({ personaId: persona.id, under, line: toldLine(saved.told, nameOf, persona.name) });
				return true;
			})
			.catch((error: Error) => {
				setRefusal(error.message);
				return false;
			});
		queue.current = sent;
		void sent.then(() => {
			out.current -= 1;
			if (out.current === 0) setBusy(false);
		});
		return sent;
	};
	// What was said of one teammate's change is not said on another's page.
	const said = told?.personaId === persona.id ? { under: told.under, line: told.line } : null;
	return { busy, setBusy, refusal, setRefusal, save, told: said };
}
