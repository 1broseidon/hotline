/**
 * The motion tokens (tokens.css) as numbers, for the few transitions whose
 * end a script has to wait for: a held key acting, a menu leaving, the Stop
 * key's ring closing. The stylesheet is the one place the times are
 * written; this reads them, so a script and the CSS it waits on cannot
 * disagree.
 */

/** Whether the person asked the system for less motion. */
function reducedMotion(): boolean {
	return typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}

/**
 * A `--dur-*` token in milliseconds: 0 where no stylesheet names it (a test's
 * window), and 0 under reduced motion unless the time is `kept`, as the
 * hold's is, because there the time is the meaning, not the decoration.
 */
export function motionMs(token: `--dur-${string}`, kept = false): number {
	if (!kept && reducedMotion()) return 0;
	if (typeof window.getComputedStyle !== "function") return 0;
	const value = window.getComputedStyle(document.documentElement).getPropertyValue(token).trim();
	const number = Number.parseFloat(value);
	if (!Number.isFinite(number)) return 0;
	return value.endsWith("ms") ? number : value.endsWith("s") ? number * 1000 : number;
}
