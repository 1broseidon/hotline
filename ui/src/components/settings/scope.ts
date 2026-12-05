import { createContext, useContext } from "react";

/** Where the page says its settings are kept, so a group says its own only when it differs. */
export const PageScope = createContext<string | undefined>(undefined);

/** The page's own scope, for a group deciding whether its own is worth saying. */
export function usePageScope(): string | undefined {
	return useContext(PageScope);
}
