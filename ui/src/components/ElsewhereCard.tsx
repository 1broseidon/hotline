import { avatarReadOn } from "../avatars";
import { CardDesk } from "../cardDesk";
import type { DeskAsk } from "../deskAsks";
import { activeDeskId } from "../desks";
import type { RosterEntry } from "../wire";
import { AskCard, askLine } from "./transcript/AskCard";

/**
 * Whether a card takes more than its keys: something typed, or a screen to
 * use. Those are answered in the teammate's own conversation, where its
 * screen is.
 */
function takesMore(ask: DeskAsk["event"], hasComputer: boolean): boolean {
	switch (ask.kind) {
		case "credential_ask":
		case "cookie_ask":
			return true;
		case "secret_use_ask":
			return ask.operation?.kind === "finish";
		case "human_action":
			return !ask.question && hasComputer;
		default:
			return false;
	}
}

/**
 * A card of a conversation that is not the open one, on this desk or
 * another, in the Needs you line: whose it is and where, with the way
 * there, over the card itself, which answers on its own desk. One that
 * takes more than its keys says what it asks and has only the way there.
 */
export function ElsewhereCard({ ask, entry, desk, onOpen }: {
	ask: DeskAsk;
	/** The teammate, as its desk's roster has it. */
	entry: RosterEntry | undefined;
	/** The desk, by the rail's tag, when the window shows more than one. */
	desk?: string | undefined;
	/** Opens the conversation the card is in; none in a window that shows one conversation. */
	onOpen?: ((ask: DeskAsk) => void) | undefined;
}) {
	const name = entry?.persona.name ?? "A teammate";
	const there = ask.deskId === activeDeskId() ? null : ask.deskId;
	return (
		<div className="ask-elsewhere">
			<div className="composer-ask-head">
				<span className="ask-elsewhere-who">
					{name}
					{desk !== undefined && <span className="rail-desk">{desk}</span>}
				</span>
				{onOpen !== undefined && (
					<button type="button" className="composer-ask-next" onClick={() => onOpen(ask)}>
						Open conversation
					</button>
				)}
			</div>
			{takesMore(ask.event, entry?.persona.computer?.enabled === true) ? (
				<p className="ask-elsewhere-what selectable">{askLine(ask.event, name)}</p>
			) : (
				<CardDesk.Provider value={there}>
					<AskCard
						ask={ask.event}
						personaId={ask.personaId}
						thread={ask.thread}
						ownerName={name}
						ownerHash={entry?.persona.avatar?.hash}
						ownerRead={there === null ? undefined : avatarReadOn(there)}
					/>
				</CardDesk.Provider>
			)}
		</div>
	);
}
