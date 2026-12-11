import { useEffect, useRef } from "react";

/**
 * A field that saves when it loses focus loses its words when it leaves the
 * screen instead: React removes an input without a blur, so closing Settings
 * or the teammate pane with the cursor still in the field never saved it.
 * This runs the field's own commit then, and when the window is closed. The
 * commit compares against what is stored, as each already does on blur, so
 * running it after a blur already saved changes nothing.
 */
export function useCommitOnLeave(commit: () => void) {
	const latest = useRef(commit);
	latest.current = commit;
	useEffect(() => {
		const leave = () => latest.current();
		window.addEventListener("pagehide", leave);
		return () => {
			window.removeEventListener("pagehide", leave);
			leave();
		};
	}, []);
}

/**
 * A typed field shows its words before the desk has them; when the desk
 * refuses them, the field goes back to what the room still holds, so it
 * never reads as if the change took. A field already typed on past the
 * refused words keeps the newer ones: their own send answers for them.
 */
export function putBackIfRefused(taken: Promise<boolean>, setDraft: (put: (was: string) => string) => void, sent: string, kept: () => string) {
	void taken.then((ok) => {
		if (!ok) setDraft((was) => (was === sent ? kept() : was));
	});
}
