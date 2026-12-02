import { useState } from "react";
import type { Persona } from "../../generated/contract";
import { wire } from "../../wire";

/**
 * How a Settings page changes the teammate: one `persona.update` at a time,
 * the page's controls held while it is out, and the desk's refusal kept for
 * the page to say at its foot. Each page of Settings has its own, so a
 * refusal is said on the page that made the change.
 */
export function useTeammateSave(persona: Persona) {
	const [busy, setBusy] = useState(false);
	const [refusal, setRefusal] = useState<string | null>(null);
	const save = (patch: Partial<Persona>) => {
		if (busy) return;
		setBusy(true);
		setRefusal(null);
		void wire
			.command("persona.update", { id: persona.id, patch })
			.catch((error: Error) => setRefusal(error.message))
			.finally(() => setBusy(false));
	};
	return { busy, setBusy, refusal, setRefusal, save };
}
