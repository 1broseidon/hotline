import { useCallback, useEffect, useRef, useState } from "react";
import { LOCAL_DESK, type Desk, wireFor } from "../desks";
import { memberKind, memberSeat, type SpaceList } from "../spaces";
import type { SpaceComputers } from "../generated/contract";
import { visibleWords } from "./deskWords";
import { Row, TextKey, Value } from "./settings/Rows";

/** The ids for the window, the signed desk and its admission are distinct.
 * Capture the exact wire before a click, even when the active chat moves. */
type Scope = { wire: ReturnType<typeof wireFor>; view: SpaceComputers };
type Snapshot = { local: Scope; peers: Scope[] };

async function read(here: string, servers: string[]): Promise<Snapshot> {
	const wire = wireFor(LOCAL_DESK);
	const view = await wire.command("spaces.computers", {});
	if (!view?.root || !here || view.here !== here) throw new Error("Reopen Computers to check this Space.");
	const peers = await Promise.all(servers.filter((id) => view.hosts.some((h) => h.id === id)).map(async (id) => {
		const server = wireFor(id);
		const reply = await server.command("spaces.computers", {}).catch(() => null);
		if (reply?.here !== id || reply.root !== view.root) return null;
		const same = (key: string) => reply.hosts.some((h) => h.id === key && view.hosts.some((local) => local.id === key && local.admission === h.admission));
		if (!same(id) || !same(here)) return null;
		return { wire: server, view: reply };
	}));
	return { local: { wire, view }, peers: peers.filter((s) => s !== null) };
}

/**
 * The Space's desks as places to run computers, read when Settings ›
 * Computers opens and after each change: this window's own desk, and the
 * servers it owns, which have no window of their own to be set from. It
 * holds no teammate: where a teammate's computer runs is that teammate's
 * settings (teammate/RunsOn.tsx).
 */
export function useSpaceComputers(list: SpaceList | null, desks: readonly Desk[]) {
	const [snapshot, setSnapshot] = useState<Snapshot>();
	const [busy, setBusy] = useState(false);
	const [problem, setProblem] = useState("");
	const ticket = useRef(0);
	const here = list?.desks.find((d) => d.self)?.deskId ?? "";
	// A server is read through its own seat, bound by its id and key (memberSeat), never a desk that only shares its id.
	const servers = list === null ? [] : list.desks.filter((d) => !d.self && memberKind(list, d) === "server")
		.flatMap((d) => desks.filter((row) => row.state === "open" && row.id === memberSeat(list.desks, d, desks)).map((row) => row.id));
	const standing = list === null ? "" : JSON.stringify([here, servers, list.space.id, list.comms, ...list.desks.map((d) => [d.key, d.state])]);
	const refresh = useCallback(async (save?: () => Promise<unknown>) => {
		if (standing === "") return;
		const current = ++ticket.current;
		setBusy(true);
		setProblem("");
		const [self, remotes] = JSON.parse(standing) as [string, string[]];
		try {
			if (save) await save();
			const next = await read(self, remotes);
			if (ticket.current === current) setSnapshot(next);
		} catch (error) {
			if (ticket.current === current) {
				setProblem(error instanceof Error ? error.message : "Couldn’t reach this desk.");
				setSnapshot(undefined);
			}
		} finally {
			if (ticket.current === current) setBusy(false);
		}
	}, [standing]);
	useEffect(() => {
		setSnapshot(undefined);
		void refresh();
		return () => { ticket.current++; };
	}, [refresh]);
	const local = snapshot?.local.view;
	const name = (id: string | null) => {
		const desk = local?.hosts.find((h) => h.id === id);
		if (!desk) return "Unavailable desk";
		const words = visibleWords(desk.name);
		return local?.hosts.some((h) => h.id !== id && visibleWords(h.name) === words) ? `${words} · ${desk.admission.slice(0, 6)}` : words;
	};
	return { snapshot, busy, problem, refresh, name, space: list === null ? "" : visibleWords(list.space.name), comms: list?.comms ?? false };
}

type Hosts = ReturnType<typeof useSpaceComputers>;

/**
 * Active hosted computers on one desk of the Space (local or owned server),
 * rendered inside that desk's expandable row in Space & Devices. Never
 * duplicates the Computers role toggle.
 */
export function HostedRows({ hosts, deskId, where }: { hosts: Hosts; deskId: string; where: string }) {
	const { snapshot, busy, refresh, name, comms } = hosts;
	if (!snapshot) return null;
	const scope = snapshot.local.view.here === deskId
		? snapshot.local
		: snapshot.peers.find((peer) => peer.view.here === deskId);
	if (!scope) return null;
	const kept = scope.view.hosted.length;
	const live = scope.view.hosted.filter((d) => d.running || d.paused);
	if (live.length === 0 && kept === 0) return null;
	return <>
		{live.map((d) => {
			const resume = d.paused && !d.running;
			const action = resume ? "Resume" : "Stop";
			const from = name(d.controller);
			return (
				<Row kid key={d.workload} title={`Computer from ${from}`} detail={d.running ? "Running" : "Paused here"}>
					<TextKey label={`${action} the computer from ${from} on ${where}`} disabled={busy || (resume && (!scope.view.offering || !comms))}
						onClick={() => void refresh(() => scope.wire.command(resume ? "spaces.resumeHosted" : "spaces.stopHosted", { workload: d.workload }))}>{action}</TextKey>
				</Row>
			);
		})}
		{kept > 0 && <Row kid title="Files kept" detail="Kept here while off"><Value mono>{kept}</Value></Row>}
	</>;
}
