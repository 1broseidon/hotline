import { useCallback, useEffect, useRef, useState } from "react";
import type { SpaceTools, SpaceToolState } from "./generated/contract";
import { wire } from "./wire";

/** A shared server's state, in the words a row says it. */
export const toolStates: Record<SpaceToolState, string> = {
	ready: "Ready",
	offline: "Offline",
	signIn: "Sign in",
	needsUpdate: "Needs update",
};

function isView(answer: unknown): answer is SpaceTools {
	const view = answer as Partial<SpaceTools> | null;
	return Array.isArray(view?.local) && Array.isArray(view?.shared) && Array.isArray(view?.choices);
}

/**
 * The active desk's servers shared in its Space, read when `standing`
 * changes. Null outside a Space, on a desk too old to say, and on any
 * other refusal: the Space's part of a page is simply not drawn then.
 */
export function useSpaceTools(standing: string) {
	const [view, setView] = useState<SpaceTools | null>(null);
	const ticket = useRef(0);
	const refresh = useCallback(async () => {
		const current = ++ticket.current;
		const next = await wire.command("spaces.tools", {}).catch(() => null);
		if (current === ticket.current) setView(isView(next) ? next : null);
	}, []);
	// biome-ignore lint/correctness/useExhaustiveDependencies: a new standing is what reads it again.
	useEffect(() => {
		void refresh();
		return () => {
			ticket.current++;
		};
	}, [refresh, standing]);
	return { view, refresh };
}
