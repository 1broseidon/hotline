import type { Persona, TranscriptEvent } from "../generated/contract";
import { dataDirectory } from "../native";
import { Avatar } from "../ui/Avatar";
import { FIRST_GOAL } from "../goals";

/**
 * The first conversation's opening: the teammate's face, one line, and
 * three things to ask, fitted to the folder the teammate works in. A folder
 * Hotline made for them is its own, so the prompts start on its goal; a
 * folder the person picked is a project, so the prompts read it. A prompt
 * fills the composer and does not send: the words are theirs to change.
 *
 * The card reads the tape, not a flag: it is there while nothing has been
 * said, and gone for good once a user line is on the tape.
 */

/**
 * Whether nothing has been said yet. A handoff or a teammate's request is as
 * much a first word as the person's own, and a tape opened on its last lines
 * (`more`) has a history above them even when no user line is in view.
 */
export function untouched(events: TranscriptEvent[], more: boolean): boolean {
	return !more && !events.some((event) => event.kind === "user" || event.kind === "delivery" || event.kind === "agent");
}

/**
 * What to ask first, as a few words the person can send or change. The
 * first teammate, made to help with anything, is asked what anyone would
 * ask a new helper. Another in a folder Hotline made starts on its goal, or,
 * with no goal to start on, makes something to show it works. A project
 * folder is code, so the prompts read it.
 */
export function startersFor(persona: Pick<Persona, "goal">, own: boolean): string[] {
	const goal = persona.goal.trim();
	if (own && goal === FIRST_GOAL) return ["What can you do?", "Plan my week with me", "Help me write something"];
	if (own && goal !== "") return ["What can you do?", "Where should we start?", "What do you need?"];
	return own ? ["What can you do?", "Make a small game here", "Write a README here"] : ["How is this built?", "Find something to fix", "What would you change first?"];
}

/**
 * The empty conversation's own opening, under the tape while nothing has
 * been said: the teammate's face, one line of the window's own (never a
 * line made up in the teammate's voice), and three things to say as pills.
 */
export function Starters({ persona, onPick }: { persona: Persona; onPick(text: string): void }) {
	const prompts = startersFor(persona, isOwnFolder(persona.cwd));
	return (
		<fieldset className="opener" aria-label="Things to try">
			<p className="opener-line">
				<Avatar id={persona.id} name={persona.name} size={28} hash={persona.avatar?.hash} />
				<span>Say hello to {persona.name}</span>
			</p>
			<div className="opener-pills">
				{prompts.map((prompt) => (
					<button key={prompt} type="button" className="opener-pill" onClick={() => onPick(prompt)}>
						{prompt}
					</button>
				))}
			</div>
		</fieldset>
	);
}

/** A folder under the data directory is one Hotline made for the teammate. */
function isOwnFolder(cwd: string): boolean {
	const data = dataDirectory();
	return data !== "" && (cwd === data || cwd.startsWith(data.endsWith("/") || data.endsWith("\\") ? data : `${data}/`) || cwd.startsWith(`${data}\\`));
}
