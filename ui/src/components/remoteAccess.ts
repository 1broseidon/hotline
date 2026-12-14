import { useEffect, useRef, useState } from "react";
import { LOCAL_DESK, wireFor } from "../desks";
import type { RemoteStatus } from "../generated/contract";
import { type Refused, refused } from "../ui/Refusal";

/**
 * This computer's remote access as a settings page reads and changes it:
 * the status, asked for again every two seconds, and one change at a time.
 * Devices lists who is paired from it and Connection sets how they reach
 * this desk, so both stand on the same reading. It is always this
 * computer's desk, even while a teammate on another desk is open; `on` is
 * false in a window with no desk of its own, which reads nothing.
 */
export function useRemoteAccess(on = true) {
	const wire = on ? wireFor(LOCAL_DESK) : null;
	const [status, setStatus] = useState<RemoteStatus | null>(null);
	const [error, setError] = useState<Refused | null>(null);
	const [busy, setBusy] = useState(false);
	const [clock, setClock] = useState(Date.now());
	const revision = useRef(0);
	const pending = useRef(false);
	const mounted = useRef(false);
	useEffect(() => {
		if (!wire) return;
		mounted.current = true;
		let active = true;
		let refreshing = false;
		const refresh = () => {
			if (pending.current || refreshing) return;
			refreshing = true;
			const started = revision.current;
			void wire.command("remote.status", {}).then((next) => {
				if (active && started === revision.current) setStatus(next);
			}).catch((e: unknown) => {
				// A change's own refusal says more than a read that failed after it.
				if (active && started === revision.current) setError((was) => was ?? refused("Couldn't read remote access", e));
			}).finally(() => { refreshing = false; });
		};
		refresh();
		const timer = setInterval(() => { setClock(Date.now()); refresh(); }, 2000);
		return () => { active = false; mounted.current = false; clearInterval(timer); };
	}, [wire]);
	/**
	 * One change at a time, refused in `words`; answers whether it was made.
	 * `after` reads again what a step that half happened may have changed
	 * (a relay paired whose status never came back), so no list stays stale.
	 */
	const run = async (words: string, action: () => Promise<void>, after?: () => Promise<void>): Promise<boolean> => {
		if (pending.current) return false;
		pending.current = true;
		revision.current++;
		setBusy(true);
		setError(null);
		try {
			await action();
			return true;
		} catch (e) {
			if (mounted.current) setError(refused(words, e));
			await after?.();
			return false;
		} finally {
			revision.current++;
			pending.current = false;
			if (mounted.current) setBusy(false);
		}
	};
	// The listener's own state (`status.error`, "Waiting for …") is the desk's sentence, not a refusal of ours.
	const problem: Refused | null = error ?? (status?.error ? { message: status.error } : null);
	return { wire, status, setStatus, error, setError, problem, busy, run, clock, setClock, revision, pending, mounted };
}

export type RemoteAccess = ReturnType<typeof useRemoteAccess>;
