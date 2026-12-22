import { createContext, useContext } from "react";
import { askKey, deskAskKey } from "./answering";
import { activeDeskId, wireFor } from "./desks";
import { wire } from "./wire";

/**
 * The desk a card is answered on when it is not the desk on screen: the
 * Needs you line draws the cards of every desk, and each answer goes to the
 * desk whose card it is. Null for a card of the desk on screen.
 */
export const CardDesk = createContext<string | null>(null);

/** Where the card being drawn sends its answer, and the key that answer is kept under. */
export function useCardDesk(): { on: string; wire: Pick<typeof wire, "command">; keyOf(event: { kind: string; id: string }): string } {
	const elsewhere = useContext(CardDesk);
	if (elsewhere === null) return { on: activeDeskId() ?? "", wire, keyOf: askKey };
	return { on: elsewhere, wire: wireFor(elsewhere), keyOf: (event) => deskAskKey(elsewhere, event) };
}
