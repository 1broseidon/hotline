import { useEffect, useReducer } from "react";
import type { Connection } from "./wire";

/** What `windowUp` reads of the desk on screen (desks.ts `Desk`). */
type DeskState = { kind: "local" | "remote"; state?: "connecting" | "open" | "unreachable" | "revoked" | undefined };

/**
 * Whether the window reaches the desk on screen. For a remote desk the
 * window's socket goes to the shell's bridge on this computer, which stays
 * open while the bridge redials the desk itself; the shell's state for the
 * desk says whether that is up, so both must be (security review L1).
 */
export function windowUp(connection: Connection, desk: DeskState | null | undefined): boolean {
	return connection === "open" && (desk?.kind !== "remote" || desk.state === undefined || desk.state === "open");
}

/*
 * What the window shows of a connection, calmly (owner, 2026-12-08: "we
 * should not be flickering things like this anywhere"). A connection drops
 * and comes back all the time (a window come back from sleep, a desk that
 * restarted), and every place that drew the raw state flipped with it: rows
 * went grey a second after the window woke, the pill swapped its line in and
 * out, the rail's notice alternated. Here a drop shows nothing for a grace
 * period, keeping the last good look. Past it the connection is
 * "reconnecting", a calm look; only once it has been down as long as the
 * desk's own redial takes to settle into its slow cadence (five minutes,
 * `remote/backoff.rs`) is it "away", where a desk's teammates go grey. Coming
 * back shows at once.
 */

/** How long a drop or a connect in progress shows nothing different. */
export const GRACE_MS = 8_000;
/** How long a connection is down before it reads as away: when the desk's redial slows to every five minutes. */
export const AWAY_MS = 5 * 60_000;
/**
 * How long a connection must stay up for its next drop to be a new one. Up
 * is shown at once, but a desk that says hello and drops again within this
 * is still the same drop, or its brief opens would keep it "up" for ever
 * (security review L2).
 */
export const STAND_MS = 3_000;

/**
 * `up`: connected, or down for less than the grace after it was. `starting`:
 * never connected yet, and not for long. `reconnecting`: down past the grace.
 * `away`: down past `AWAY_MS`.
 */
export type Calm = "up" | "starting" | "reconnecting" | "away";

type Seen = { downSince: number | null; upSince: number | null; everUp: boolean };

/** Each connection's history, by key, kept across renders and remounts: a row drawn again is no new connection. */
const seen = new Map<string, Seen>();

/** The calm state of a connection down since `downSince` (null: up), at `now`. */
export function calmState(downSince: number | null, everUp: boolean, now: number): Calm {
	if (downSince === null) return "up";
	const down = now - downSince;
	if (down >= AWAY_MS) return "away";
	if (down >= GRACE_MS) return "reconnecting";
	return everUp ? "up" : "starting";
}

/** When the calm state of a connection down since `downSince` next moves by itself, or null. */
export function nextMove(downSince: number | null, now: number): number | null {
	if (downSince === null) return null;
	const down = now - downSince;
	if (down < GRACE_MS) return downSince + GRACE_MS;
	if (down < AWAY_MS) return downSince + AWAY_MS;
	return null;
}

/** Notes where connection `key` stands now, and answers its calm state. */
export function observe(key: string, up: boolean, now: number = Date.now()): { calm: Calm; downSince: number | null } {
	const was = seen.get(key) ?? { downSince: null, upSince: null, everUp: false };
	if (up) {
		// Up shows at once; when the drop it ended began is kept, until it has stood.
		seen.set(key, { downSince: was.downSince, upSince: was.upSince ?? now, everUp: true });
		return { calm: "up", downSince: null };
	}
	const brief = was.upSince !== null && now - was.upSince < STAND_MS;
	const same = was.downSince !== null && (was.upSince === null || brief);
	const next: Seen = { downSince: same ? was.downSince : now, upSince: null, everUp: was.everUp };
	seen.set(key, next);
	return { calm: calmState(next.downSince, next.everUp, now), downSince: next.downSince };
}

/** Forgets every connection's history: for tests. */
export function forgetCalm(): void {
	seen.clear();
}

/**
 * The calm state of connection `key`, which is `up` now or not. It moves by
 * itself as the grace and the away mark pass, and at once when the
 * connection comes back.
 */
export function useCalm(key: string, up: boolean): Calm {
	const [, tick] = useReducer((n: number) => n + 1, 0);
	const now = Date.now();
	const { calm, downSince } = observe(key, up, now);
	const at = nextMove(downSince, now);
	useEffect(() => {
		if (at === null) return;
		const timer = setTimeout(tick, Math.max(0, at - Date.now()) + 1);
		return () => clearTimeout(timer);
	}, [at]);
	return calm;
}

/** Every key's calm state at once, for a list of connections drawn together. */
export function useCalmAll(connections: readonly { key: string; up: boolean }[]): Record<string, Calm> {
	const [, tick] = useReducer((n: number) => n + 1, 0);
	const now = Date.now();
	const shown: Record<string, Calm> = {};
	let soonest: number | null = null;
	for (const { key, up } of connections) {
		const { calm, downSince } = observe(key, up, now);
		shown[key] = calm;
		const at = nextMove(downSince, now);
		if (at !== null && (soonest === null || at < soonest)) soonest = at;
	}
	useEffect(() => {
		if (soonest === null) return;
		const timer = setTimeout(tick, Math.max(0, soonest - Date.now()) + 1);
		return () => clearTimeout(timer);
	}, [soonest]);
	return shown;
}

/**
 * The one line under the rail's keys about the window's own connection, by
 * a fixed order: a core that confirmed it is too old for this window, then a
 * desk away, then one reconnecting. One state, one string, until it moves.
 */
export function connectionNotice(connection: Connection, calm: Calm, desk?: DeskState | null): string | null {
	if (connection === "outdated") return "Needs a newer Hotline";
	if (desk?.kind === "remote" && desk.state === "revoked") return "Unpaired";
	if (calm === "away") return "Can't reach desk";
	if (calm === "reconnecting") return "Reconnecting";
	return null;
}
