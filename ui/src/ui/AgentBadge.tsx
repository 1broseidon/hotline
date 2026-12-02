import type { RosterEntry } from "../wire";
import { agentMark, Mark } from "./Mark";

/**
 * The agent a teammate runs on, as a small badge on the corner of its face,
 * shown only while the pointer is over the teammate (owner, 2026-12-01: the
 * badge on every face at rest was withdrawn the day before; on hover it and
 * the model beside the name answer "what runs this one?" at a glance and
 * are gone again). It is drawn always and shown by the row's or the pill's
 * hover (index.css). The mark sits on a disc of what is behind the face. A
 * teammate whose agent has no mark wears none.
 */
export function AgentBadge({ entry, size }: { entry: RosterEntry; /** The mark's own size; the disc rings it by 2px. */ size: number }) {
	const { persona, session } = entry;
	// A row drawn from an older or partial roster may not say its agent: it wears no badge.
	if (typeof persona.backendId !== "string") return null;
	const mark = agentMark(persona.backendId, session?.currentModelId ?? persona.modelId ?? "");
	if (mark === null) return null;
	return (
		<span aria-hidden="true" className="face-badge" style={{ width: size + 4, height: size + 4 }}>
			<Mark id={mark} size={size} />
		</span>
	);
}
