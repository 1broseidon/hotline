import { type ReactNode, useEffect, useRef, useState } from "react";
import type { FoundDesk } from "../generated/contract";
import type { Refused } from "../ui/Refusal";
import { wire } from "../wire";
import { Group } from "./settings/Group";
import { OpenRow } from "./settings/Rows";

/*
 * Desks found on this computer's network, for Add a desk's Link desks route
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
 * One look while `on` (the page is open on Link desks): the rows found so
 * far. It ends when `on` goes false or the page closes, and the desk ends it
 * by itself after two minutes or when a row is claimed. A look the desk
 * cannot make is simply empty.
 */
export function useDiscovered(on: boolean): FoundDesk[] {
	const [rows, setRows] = useState<FoundDesk[]>([]);
	useEffect(() => {
		setRows([]);
		if (!on || !wire.can(DESK_DISCOVERY)) return;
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
	}, [on]);
	return rows;
}

function same(was: FoundDesk[], now: FoundDesk[]): boolean {
	return was.length === now.length && was.every((row, at) => row.key === now[at]?.key && row.name === now[at]?.name);
}

/**
 * The Discovered group: drawn only once a row is found, one line a desk, its
 * name. Pressing a row claims a link with that desk; what refused it is said
 * under the list (`said`), naming the desk.
 */
export function DiscoveredGroup({ rows, busy, said, onChoose }: { rows: FoundDesk[]; busy: boolean; said?: ReactNode; onChoose(desk: FoundDesk): void }) {
	if (rows.length === 0) return null;
	return (
		<Group title="Discovered">
			{rows.map((desk) => (
				<OpenRow key={desk.key} title={desk.name} disabled={busy} onOpen={() => onChoose(desk)} />
			))}
			{said}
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
export function useFoundLink(deskId: string | null): { taken: boolean; settle(yes: boolean): Promise<void> } {
	const [taken, setTaken] = useState(false);
	const settled = useRef(false);
	useEffect(() => {
		setTaken(false);
		settled.current = false;
		if (deskId === null) return;
		let active = true;
		let reading = false;
		const timer = setInterval(() => {
			if (reading) return;
			reading = true;
			void wire
				.command("desks.link_settle", { deskId })
				.then((said) => {
					if (active && said?.taken === true) {
						setTaken(true);
						clearInterval(timer);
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
			if (!settled.current) void wire.command("desks.link_settle", { deskId, yes: false }).catch(() => undefined);
		};
	}, [deskId]);
	return {
		taken,
		settle: async (yes) => {
			if (deskId === null) return;
			settled.current = true;
			try {
				await wire.command("desks.link_settle", { deskId, yes });
			} catch (error) {
				settled.current = false;
				throw error;
			}
		},
	};
}
