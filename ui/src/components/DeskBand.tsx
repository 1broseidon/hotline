import { createContext, useContext, useEffect, useSyncExternalStore } from "react";
import { useActiveDesk } from "../desks";

/** Opens Add Desk, for the band's "Pair again"; the window provides it. */
export const PairAgain = createContext<(() => void) | null>(null);

/* How many message boxes on screen are showing the band themselves. The
 * window's own band, over the pane, stands only while this is zero. */
let held = 0;
const watchers = new Set<() => void>();
const tell = () => {
	for (const watcher of watchers) watcher();
};
const watch = (watcher: () => void) => {
	watchers.add(watcher);
	return () => {
		watchers.delete(watcher);
	};
};

/** A message box says it shows the band (`here`), so the window's own steps aside. */
export function useBandHere(here: boolean): void {
	useEffect(() => {
		if (!here) return;
		held += 1;
		tell();
		return () => {
			held -= 1;
			tell();
		};
	}, [here]);
}

/**
 * A line for the active desk when it is a remote one that is not there:
 * unreachable (the bridge keeps trying; what shows is what it last said),
 * or no longer paired (the server revoked this computer). Nothing for a
 * local desk or a remote one that is open.
 *
 * It sits on the message box's top edge (`place: "composer"`), where the
 * person is about to type; a pane with no message box showing it (Settings,
 * a read-only thread) gets it over the pane instead (`place: "pane"`).
 */
export function DeskBand({ place }: { place: "composer" | "pane" }) {
	const desk = useActiveDesk();
	const onAddDesk = useContext(PairAgain);
	const taken = useSyncExternalStore(watch, () => held > 0);
	if (place === "pane" && taken) return null;
	if (desk === null || desk.kind !== "remote" || desk.state === undefined || desk.state === "open") return null;
	const revoked = desk.state === "revoked";
	return (
		<p
			role="status"
			data-place={place}
			className={`desk-band flex shrink-0 items-center gap-2 rounded-md bg-raised px-4 py-1.5 text-sm text-ink ${place === "composer" ? "mb-2" : ""}`}
		>
			<span aria-hidden="true" className={`h-1.5 w-1.5 shrink-0 rounded-full ${revoked ? "" : "beat"}`} style={{ background: "var(--warn)" }} />
			<span className="min-w-0 flex-1">
				{revoked
					? `${desk.name} no longer recognises this computer. Pair it again to reach it.`
					: desk.state === "connecting"
						? `Connecting to ${desk.name}…`
						: `Can't reach ${desk.name}${desk.error ? ` (${desk.error})` : ""}. Hotline keeps trying; what you see is what it last said.`}
			</span>
			{revoked && onAddDesk !== null && (
				<button type="button" className="control btn btn-sm" onClick={onAddDesk}>
					Pair again
				</button>
			)}
		</p>
	);
}
