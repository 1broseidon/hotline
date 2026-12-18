import { Fragment, useCallback, useEffect, useRef, useState } from "react";
import { LOCAL_DESK, type Desk, wireFor } from "../desks";
import { memberKind, memberSeat, type SpaceList } from "../spaces";
import type { HostState, SpaceComputers } from "../generated/contract";
import { visibleWords } from "./deskWords";
import { Group } from "./settings/Group";
import { computerWord } from "./settings/format";
import { Footnote, Row, SwitchRow, TextKey, Value } from "./settings/Rows";

/** How another desk stands as a place to run computers, in a few plain words. */
const STATUS: Record<HostState, string> = {
	available: "Runs computers", inUse: "Runs computers · 1 running", occupied: "Runs computers · 1 running",
	paused: "Runs computers", notShared: "Not offered", offline: "Offline", unsupported: "Needs an update",
	runtimeNeeded: "Cannot run computers", full: "Full", storageUnavailable: "Low on storage",
};

/** Why a desk that offers cannot run a computer yet, as its switch's line. */
function blocked(state: HostState | undefined, where: string): string | undefined {
	switch (state) {
		case "runtimeNeeded": return `Start a container runtime on ${where} to run computers there.`;
		case "unsupported": return `The 0.13.0 computer image is needed on ${where}.`;
		case "full": return `A computer needs 2 CPUs and 4 GB of memory on ${where}.`;
		case "storageUnavailable": return `Storage on ${where} could not be checked.`;
		default: return undefined;
	}
}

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

/** The computers a desk is running or has paused for other desks, each named by the desk it belongs to, with its one key. */
function Hosted({ hosts, scope, where }: { hosts: Hosts; scope: Scope; where: string }) {
	const { busy, refresh, name, comms } = hosts;
	const kept = scope.view.hosted.length;
	return <>
		{scope.view.hosted.filter((d) => d.running || d.paused).map((d) => {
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
		{kept > 0 && <Row kid title="Files kept" detail="Each computer's files stay here while it is off"><Value mono>{kept}</Value></Row>}
	</>;
}

/**
 * This desk's one switch, first in its group on Settings › Computers:
 * whether teammates on the Space's other desks may run their computers
 * here. Under it, what it is running for them now.
 */
export function HostRows({ hosts }: { hosts: Hosts }) {
	const scope = hosts.snapshot?.local;
	if (!scope) return hosts.problem ? <Footnote tone="danger">{hosts.problem}</Footnote> : null;
	const { view, wire } = scope;
	const where = computerWord();
	const state = view.hosts.find((h) => h.id === view.here)?.state;
	const trouble = view.offering ? blocked(state, where) : undefined;
	return <>
		{wire.can("deskTags") ? <Row title="Computers" detail={trouble ?? "Change this desk’s Computers role in Devices."}><Value>{view.offering ? "On" : "Off"}</Value></Row> : <SwitchRow title="Run teammates’ computers here" checked={view.offering}
			detail={trouble ?? `Teammates on other desks in ${hosts.space} can run their computers on ${where}.`} tone={trouble ? "warn" : undefined}
			disabled={hosts.busy || (!hosts.comms && !view.offering)}
			onChange={(enabled) => void hosts.refresh(() => wire.command("spaces.offer", { root: view.root, enabled }))} />}
		<Hosted hosts={hosts} scope={scope} where={where} />
	</>;
}

/**
 * The Space's other desks, one row each: its name, its kind, and how it
 * stands as a place to run computers. Each desk sets its own switch, so
 * these rows only say; a server this window owns has no window of its
 * own, and is the one row with a switch.
 */
export function SpaceDesks({ hosts, list }: { hosts: Hosts; list: SpaceList }) {
	const { snapshot, busy, problem, refresh, name, space, comms } = hosts;
	const local = snapshot?.local.view;
	const others = local?.hosts.filter((h) => h.id !== local.here) ?? [];
	const kind = (id: string) => {
		const desk = list.desks.find((d) => d.deskId === id);
		return desk && memberKind(list, desk) === "server" ? "Server" : "Desktop";
	};
	// The last other desk left: this desk's own switch is all there is to say.
	if (local && local.hosts.length > 0 && others.length === 0) return null;
	return (
		<Group title={`In ${space}`} action={<TextKey disabled={busy} onClick={() => void refresh()}>Refresh</TextKey>}>
			{busy && !local && <Footnote>Checking desks…</Footnote>}
			{others.map((h) => {
				const owned = snapshot?.peers.find((s) => s.view.here === h.id);
				const words = name(h.id);
				if (!owned) return <Row key={h.admission} title={words} tag={kind(h.id)}><Value tone="quiet">{STATUS[h.state]}</Value></Row>;
				const trouble = owned.view.offering ? blocked(h.state, words) : undefined;
				return (
					<Fragment key={h.admission}>
						{owned.wire.can("deskTags") ? <Row title={words} tag="Server" detail={trouble ?? STATUS[h.state]} /> : <SwitchRow title={words} tag="Server" label={`Run teammates’ computers on ${words}`} checked={owned.view.offering}
							detail={trouble ?? (owned.view.offering ? STATUS[h.state] : undefined)} tone={trouble ? "warn" : undefined}
							disabled={busy || (!comms && !owned.view.offering)}
							onChange={(enabled) => void refresh(() => owned.wire.command("spaces.offer", { root: owned.view.root, enabled }))} />}
						<Hosted hosts={hosts} scope={owned} where={words} />
					</Fragment>
				);
			})}
			{local && !problem && local.hosts.length === 0 && <Footnote tone="accent">Teammates are moving. Computers wait until it finishes.</Footnote>}
			{!comms && <Footnote>Cross-desk communication is off. No computer starts on another desk.</Footnote>}
			{local && others.length > 0 && <Footnote>A desk runs one computer at a time for {space}, with 2 CPUs and 4 GB of memory. It shares no folders or sign-ins.</Footnote>}
		</Group>
	);
}
