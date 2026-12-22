import { useCallback, useEffect, useRef, useState } from "react";
import { chatWindow } from "./chatWindow";
import { activeDeskId, wireFor } from "./desks";
import { type ArchivedTeammate, useArchivedTeammates } from "./room";
import { useSpaceDesks } from "./spaces";
import { openOnDesk } from "./useNavigation";
import { wire, type RosterEntry } from "./wire";

/**
 * Archiving, as the window does it: a teammate leaves the team and is kept
 * whole, its conversation is read from the Archived fold at the rail's
 * foot, and Restore there puts it back and opens it. Archiving asks nothing
 * first, since one press undoes it. The fold is the Space's, as the team
 * over it is: each archived teammate stays on the desk it ran on, and is
 * read, restored and removed there.
 */
export function useArchive({
	roster,
	selectedId,
	arrivedId,
	conversationPlace,
	select,
	leave,
	sayRefused,
}: {
	roster: RosterEntry[];
	selectedId: string | null;
	/** The archived teammate this desk was opened on, from another. */
	arrivedId: string | null;
	/** Nothing stands in the conversation's place: no Settings, no new teammate. */
	conversationPlace: boolean;
	select(personaId: string): void;
	/** Leaves the teammate on screen, if it is this one, with nobody picked. */
	leave(personaId?: string): void;
	/** Says a refusal where the rail's other refusals are said. */
	sayRefused(words: string): (error: unknown) => void;
}) {
	const here = activeDeskId() ?? "";
	const desks = useSpaceDesks();
	// A chat in a window of its own lists nobody, and watches no other desk.
	const others = chatWindow !== null ? [] : desks.filter((desk) => desk.id !== here && desk.state !== "revoked" && desk.state !== "outdated").map((desk) => desk.id);
	const archived = useArchivedTeammates([here, ...others]);
	const [openId, setOpenId] = useState<string | null>(arrivedId);
	/* Restored, and not yet on the roster: its conversation stays on screen
	 * until its row arrives, so the pane never blinks empty between the two. */
	const [restored, setRestored] = useState<string | null>(null);
	const last = useRef<ArchivedTeammate | null>(null);
	const found = openId === null ? undefined : archived.find((one) => one.deskId === here && one.persona.id === openId);
	if (found !== undefined) last.current = found;
	const kept = found ?? (restored !== null && restored === openId && last.current?.persona.id === openId ? last.current : null);
	const open = conversationPlace && selectedId === null ? kept : null;

	// A teammate picked takes the screen, and the archived one is put away.
	useEffect(() => {
		if (selectedId !== null) setOpenId(null);
	}, [selectedId]);
	useEffect(() => {
		if (restored === null || !roster.some((one) => one.persona.id === restored)) return;
		setRestored(null);
		select(restored);
	}, [restored, roster, select]);

	const show = useCallback(
		(personaId: string, deskId: string) => {
			if (deskId !== activeDeskId()) {
				openOnDesk(deskId, { archivedId: personaId });
				return;
			}
			leave();
			setOpenId(personaId);
		},
		[leave],
	);
	const archive = useCallback(
		async (personaId: string, name: string, deskId?: string) => {
			// The desk is the one the teammate was on when asked, whatever is on screen by the answer.
			const on = deskId ?? activeDeskId();
			try {
				if (on !== activeDeskId() && on !== null) {
					await wireFor(on).command("persona.archive", { id: personaId });
					return;
				}
				await wire.command("persona.archive", { id: personaId });
				leave(personaId);
			} catch (error) {
				sayRefused(`Couldn't archive ${name}`)(error);
			}
		},
		[leave, sayRefused],
	);
	/* From its conversation's bar, the teammate restored is opened; from its row's menu it only goes back to the team. */
	const reopen = useCallback(async (personaId: string) => {
		await wire.command("persona.restore", { id: personaId });
		setRestored(personaId);
	}, []);
	const restore = useCallback(
		async (personaId: string, name: string, deskId: string) => {
			try {
				await wireFor(deskId).command("persona.restore", { id: personaId });
			} catch (error) {
				sayRefused(`Couldn't restore ${name}`)(error);
			}
		},
		[sayRefused],
	);

	return { archived, open, openId: open?.persona.id ?? null, show, archive, reopen, restore };
}
