import { createContext, useContext } from "react";

/** Where the page says its settings are kept, so a group says its own only when it differs. */
export const PageScope = createContext<string | undefined>(undefined);

/** The page's own scope, for a group deciding whether its own is worth saying. */
export function usePageScope(): string | undefined {
	return useContext(PageScope);
}

/**
 * Whether the desk chosen in the settings rail is this computer's own, as
 * Settings says it for the page it draws. The desk box's pages are that
 * desk's settings; what this window keeps for itself on this computer and
 * that still sits on them (this Mac's hearing on Voice, this app's pinned
 * image on Computers), in its storage or its shell rather than on a desk,
 * belongs there only while the desk is this computer's. On another
 * computer's desk it is not drawn at all. The theme and the shortcuts have
 * pages of their own, under this computer. Outside
 * Settings there is no other desk to be about, so it is true.
 */
export const OnThisComputer = createContext(true);

export function useOnThisComputer(): boolean {
	return useContext(OnThisComputer);
}
