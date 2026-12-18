import { type ReactNode, useEffect, useRef, useState } from "react";
import type { FoundDesk, FoundInvitation } from "../generated/contract";
import type { Refused } from "../ui/Refusal";
import type { Wire } from "../wire";
import { SPACE_JOIN_NOTICE } from "./ConnectionSection";
import { Group } from "./settings/Group";
import { Footnote, OpenRow } from "./settings/Rows";

/*
 * Desks offering a teammate link on this computer's network
 * (task-606, discovery). Nothing shows while nothing is found: no group, no
 * spinner, no words about looking. The desk asks twice in its first two
 * seconds and then only listens, two minutes at most (`remote/found.rs`);
 * the page reads what it heard and never asks again.
 */

/** What a seat's hello says when its desk looks for desks on the network (`Seat::capabilities_for`). */
const DESK_DISCOVERY = "deskDiscovery";
/** How often the page reads what the look heard; reading asks the network nothing. */
const READ_EVERY_MS = 1000;

/**
 * One look while Add a desk takes invitations. It ends when the page
 * closes or switches to SSH, and the desk ends it
 * by itself after two minutes or when a row is claimed. A look the desk
 * cannot make is simply empty.
 */
export function useDiscovered(wire: Wire | null): FoundDesk[] {
	const [rows, setRows] = useState<FoundDesk[]>([]);
	useEffect(() => {
		setRows([]);
		if (!wire?.can(DESK_DISCOVERY)) return;
		let active = true;
		let id: string | null = null;
		let reading = false;
		const stop = (look: string) => void wire.command("desks.discover", { id: look, stop: true }).catch(() => undefined);
		void wire
			.command("desks.discover", {})
			.then((look) => {
				if (active) id = look.id;
				else stop(look.id);
			})
			.catch(() => undefined);
		const timer = setInterval(() => {
			if (id === null || reading) return;
			reading = true;
			const look = id;
			void wire
				.command("desks.discover", { id: look })
				.then((heard) => {
					if (!active) return;
					if (heard.desks.length > 0) setRows((was) => (same(was, heard.desks) ? was : heard.desks));
					if (!heard.listening) {
						clearInterval(timer);
						id = null;
					}
				})
				.catch(() => undefined)
				.finally(() => {
					reading = false;
				});
		}, READ_EVERY_MS);
		return () => {
			active = false;
			clearInterval(timer);
			if (id !== null) stop(id);
		};
	}, [wire]);
	return rows;
}

function same(was: FoundDesk[], now: FoundDesk[]): boolean {
	return was.length === now.length && was.every((row, at) => row.key === now[at]?.key && row.name === now[at]?.name);
}

/**
 * The Nearby group: drawn only once a row is found, one line a desk, its
 * name. Pressing a row claims a link with that desk; what refused it is said
 * under the list (`said`), naming the desk.
 */
export function DiscoveredGroup({ rows, busy, said, onChoose }: { rows: FoundDesk[]; busy: boolean; said?: ReactNode; onChoose(desk: FoundDesk): void }) {
	if (rows.length === 0) return null;
	return (
		<Group title="Nearby" aside="Link teammates only">
			{rows.map((desk) => (
				<OpenRow key={desk.key} title={desk.name} label={`Link teammates only with ${desk.name}`} disabled={busy} onOpen={() => onChoose(desk)} />
			))}
			{said}
			<Footnote>{SPACE_JOIN_NOTICE}</Footnote>
			<Footnote>For direct access, choose Finish setup in Devices.</Footnote>
		</Group>
	);
}

/** What the claiming desk's refusal of a found desk is called here: by that desk's name, in a few words. */
export function foundRefusal(name: string, error: unknown): Refused {
	const said = error instanceof Error ? error.message : String(error);
	// The desk's own words for an answer that did not open what it advertised (`remote/found.rs`).
	if (said === "Couldn't verify that desk") return { message: `Couldn't verify ${name}` };
	return { message: `Couldn't link ${name}`, detail: said };
}

/**
 * A link claimed from a found desk, waiting on the person here: whether that
 * desk took the code yet (read every second), and the answer. Leaving the
 * page unanswered deletes the link, as Cancel does.
 */
export function useFoundLink(wire: Wire | null, claim: FoundInvitation | null) {
	const [taken, setTaken] = useState<FoundInvitation | null>(null);
	const [problem, setProblem] = useState<string | null>(null);
	const settled = useRef<FoundInvitation | null>(null);
	useEffect(() => {
		setProblem(null);
		if (!wire || !claim) return;
		const { deskId, key, claimId } = claim;
		let active = true;
		let reading = false;
		const timer = setInterval(() => {
			if (reading) return;
			reading = true;
			void wire
				.command("desks.link_settle", { deskId, key, claimId })
				.then((said) => {
					if (!active) return;
					setProblem(null);
					if (said?.taken === true) {
						setTaken(claim);
						clearInterval(timer);
					}
				})
				.catch((error) => {
					if (active) setProblem(error instanceof Error ? error.message : String(error));
				})
				.finally(() => {
					reading = false;
				});
		}, READ_EVERY_MS);
		return () => {
			active = false;
			clearInterval(timer);
			if (settled.current !== claim) void wire.command("desks.link_settle", { deskId, key, claimId, yes: false }).catch(() => undefined);
		};
	}, [wire, claim]);
	return {
		taken: claim !== null && taken === claim,
		problem,
		settle: async (yes: boolean) => {
			if (!wire || !claim) throw new Error("Choose the nearby desk again.");
			const { deskId, key, claimId } = claim;
			settled.current = claim;
			try {
				await wire.command("desks.link_settle", { deskId, key, claimId, yes });
			} catch (error) {
				if (settled.current === claim) settled.current = null;
				throw error;
			}
		},
	};
}
