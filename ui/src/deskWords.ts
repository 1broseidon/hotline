import { useEffect, useState } from "react";
import { deskTagName, linkNamesNow } from "./deskLinks";
import { activeDeskId, allDesks, wireFor } from "./desks";
import type { RemoteKind } from "./wire";

/**
 * How the window names a desk on another computer (task-608). Such a desk
 * may be a headless server or a desktop app, so it is never "the server":
 * it goes by the short name the rail calls it, or "that desk" when it has
 * none. Where the words truly differ by kind (the commands a server takes,
 * the settings page an app has), the desk's hello says which (`deskKind`),
 * and a kind not yet said reads as the neutral words.
 */

/** What the open desk is called, when it is on another computer: its short name, else "that desk". */
export function openDeskName(): string {
	const id = activeDeskId();
	const desk = allDesks().find((one) => one.id === id);
	const name = desk?.kind === "remote" ? deskTagName(desk, linkNamesNow()) : "";
	return name === "" ? "that desk" : name;
}

/** What a desk on another computer said it is; null for this computer's desk and until its hello says. */
export function remoteKind(deskId: string | null | undefined): RemoteKind | null {
	const desk = allDesks().find((one) => one.id === deskId);
	return desk?.kind === "remote" ? wireFor(desk.id).deskKind() : null;
}

/** The same, read again as the desk's connection moves, since its hello comes with a connection. */
export function useRemoteKind(deskId: string | null | undefined): RemoteKind | null {
	const [kind, setKind] = useState(() => remoteKind(deskId));
	useEffect(() => {
		const desk = allDesks().find((one) => one.id === deskId);
		if (desk?.kind !== "remote") {
			setKind(null);
			return;
		}
		return wireFor(desk.id).onConnection(() => setKind(remoteKind(desk.id)));
	}, [deskId]);
	return kind;
}
