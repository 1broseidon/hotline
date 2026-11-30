import type { RosterEntry } from "../wire";
import { agentMark, Mark } from "./Mark";

/**
 * The agent a teammate runs on, as a small badge on the corner of its face
 * (owner's pick, 2026-11-30: D), in the band's pill and on every face in the
 * rail, so the whole team's agents show at once. The mark sits on a disc
 * of what is behind the face, which rings it off the face; its tooltip is
 * the agent's name. A teammate whose agent has no mark wears none. Nothing
 * is asked of the desk for it: the roster says the agent.
 */
export function AgentBadge({ entry, size }: { entry: RosterEntry; /** The mark's own size; the disc rings it by 2px. */ size: number }) {
	const { persona, session } = entry;
	// A row drawn from an older or partial roster may not say its agent: it wears no badge.
	if (typeof persona.backendId !== "string") return null;
	const mark = agentMark(persona.backendId, session?.currentModelId ?? persona.modelId ?? "");
	if (mark === null) return null;
	return (
		<span className="face-badge" title={agentName(persona.backendId)} style={{ width: size + 4, height: size + 4 }}>
			<Mark id={mark} size={size} />
		</span>
	);
}

/** The names everyone knows the agents by, by their backend's id, as the marks are (ui/Mark.tsx harnessMark). */
const NAMES: [string, string][] = [
	["hotline", "Hotline Agent"],
	["claude", "Claude Code"],
	["codex", "Codex"],
	["gemini", "Gemini CLI"],
	["antigravity", "Antigravity"],
	["cursor", "Cursor"],
	["grok", "Grok Build"],
];

/** The agent's name for the badge's tooltip. */
export function agentName(backendId: string): string {
	const said = backendId.toLowerCase();
	return NAMES.find(([prefix]) => said.startsWith(prefix))?.[1] ?? backendId;
}
