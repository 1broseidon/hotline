import { useState } from "react";
import type { Persona } from "../../generated/contract";
import { type RosterEntry, wire } from "../../wire";
import { toldLine } from "./Always";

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
 */
export function useTeammateSave(persona: Persona, roster: readonly RosterEntry[] = []) {
	const [busy, setBusy] = useState(false);
	const [refusal, setRefusal] = useState<string | null>(null);
	const [told, setTold] = useState<{ personaId: string; under: ToldUnder; line: string } | null>(null);
	const nameOf = (id: string) => roster.find((entry) => entry.persona.id === id)?.persona.name ?? id;
	const save = (patch: Partial<Persona>) => {
		if (busy) return;
		setBusy(true);
		setRefusal(null);
		setTold(null);
		void wire
			.command("persona.update", { id: persona.id, patch })
			.then((saved) => {
				const under = toldUnder(patch);
				if (saved.told !== undefined && under !== null) setTold({ personaId: persona.id, under, line: toldLine(saved.told, nameOf, persona.name) });
			})
			.catch((error: Error) => setRefusal(error.message))
			.finally(() => setBusy(false));
	};
	// What was said of one teammate's change is not said on another's page.
	const said = told?.personaId === persona.id ? { under: told.under, line: told.line } : null;
	return { busy, setBusy, refusal, setRefusal, save, told: said };
}
