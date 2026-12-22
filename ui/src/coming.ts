import { useEffect, useState } from "react";
import { type Desk, LOCAL_DESK, useDesks, wireFor } from "./desks";
import type { SpaceAsk, SpaceBring, SpaceComing } from "./generated/contract";
import { onSpaceMembersPush } from "./spaces";

/*
 * The computers of a person who used Hotline before it had Spaces (0.52 and
 * older), on their way into this computer's Space. This computer's desk asks
 * each of them until it is in; the window only shows how far each is, and says
 * which are wanted.
 */

type Coming = { coming: readonly SpaceComing[]; asks: readonly SpaceAsk[] };
const NOBODY: Coming = { coming: [], asks: [] };
const readers = new Set<() => void>();

/** Who is still to come, and which desktops ask this one into their Space, read again whenever the Space changes. */
export function useComing(): Coming {
	const here = useDesks().some((desk) => desk.id === LOCAL_DESK);
	const [now, setNow] = useState(NOBODY);
	useEffect(() => {
		if (!here) return;
		const line = wireFor(LOCAL_DESK);
		let latest = 0;
		const read = () => {
			if (!line.can("spaceSetup")) return;
			const mine = ++latest;
			line.command("spaces.setup", {}).then(
				({ coming, asks }) => { if (mine === latest) setNow({ coming, asks }); },
				() => { /* Reconnecting: what it last said stands. */ },
			);
		};
		readers.add(read);
		const stops = [line.onConnection((state) => { if (state === "open") read(); }), onSpaceMembersPush(read)];
		return () => {
			latest = -1;
			readers.delete(read);
			for (const stop of stops) stop();
		};
	}, [here]);
	return here ? now : NOBODY;
}

/** Whether `one` is this window's own pairing with that computer. */
export const sameComputer = (one: { deskId: string; key: string }, desk: Desk) => desk.kind === "remote" && desk.id === one.deskId && desk.key === one.key;

/** Says which computers come into the Space `id`: all of them, those already on their way included. */
export async function bring(id: string, desks: readonly SpaceBring[]): Promise<void> {
	await wireFor(LOCAL_DESK).command("spaces.bring", { id, desks: desks.map(({ deskId, key, kind }) => ({ deskId, key, kind })) });
	for (const read of readers) read();
}

/** Says whether this computer goes into the Space it was asked into. */
export async function answer(ask: SpaceAsk, yes: boolean): Promise<void> {
	await wireFor(LOCAL_DESK).command("spaces.answer", { deskId: ask.deskId, key: ask.key, id: ask.space.id, yes });
	for (const read of readers) read();
}
