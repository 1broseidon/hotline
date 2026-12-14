import { Fragment, useCallback, useEffect, useRef, useState } from "react";
import { LOCAL_DESK, type Desk, wireFor } from "../desks";
import { memberKind, type SpaceList } from "../spaces";
import type { ComputeHost, ComputerChoice, HostState, SpaceComputers } from "../generated/contract";
import { type Choice, Picker } from "../ui/Menu";
import { visibleWords } from "./deskWords";
import { Group } from "./settings/Group";
import { Footnote, Row, SwitchRow, TextKey } from "./settings/Rows";

const status: Record<HostState, string> = {
	available: "Ready", inUse: "In use", occupied: "In use", offline: "Offline",
	unsupported: "Update Hotline or its computer image", notShared: "Off",
	paused: "Paused here", runtimeNeeded: "Start a container runtime",
	full: "Needs capacity", storageUnavailable: "Check storage",
};

function target(h: ComputeHost) {
	return { desk: h.id, admission: h.admission };
}

/** The ids for the window, the signed desk and its admission are distinct.
 * Capture the exact wire before a click, even when the active chat moves. */
type Scope = { wire: ReturnType<typeof wireFor>; view: SpaceComputers };
type Snapshot = { local: Scope; peers: Scope[] };
type Props = { list: SpaceList; desks: readonly Desk[] };

async function read(here: string, servers: string[]): Promise<Snapshot> {
	const wire = wireFor(LOCAL_DESK);
	const view = await wire.command("spaces.computers", {});
	if (!view?.root || !here || view.here !== here) throw new Error("Reopen Desks to check this Space.");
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

/** Each desk places the teammates who live on it; this window reaches its
 * own desk and the servers it owns. No discovery or probes when the person
 * is just visiting Settings. */
export function SpaceMachines({ list, desks }: Props) {
	const [open, setOpen] = useState(false);
	const [snapshot, setSnapshot] = useState<Snapshot>();
	const [busy, setBusy] = useState(false);
	const [problem, setProblem] = useState("");
	const ticket = useRef(0);
	const here = list.desks.find((d) => d.self)?.deskId ?? "";
	const servers = list.desks.filter((d) => !d.self && memberKind(list, d) === "server"
		&& desks.some((row) => row.kind === "remote" && row.state === "open" && row.id === d.deskId)).map((d) => d.deskId);
	const standing = JSON.stringify([here, servers, list.comms, ...list.desks.map((d) => [d.key, d.state])]);
	const refresh = useCallback(async (save?: () => Promise<unknown>) => {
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
		if (!open) return;
		setSnapshot(undefined);
		void refresh();
		return () => { ticket.current++; };
	}, [open, refresh]);
	const local = snapshot?.local.view;
	const scopes = snapshot ? [snapshot.local, ...snapshot.peers] : [];
	const placing = list.comms ? scopes.filter((s) => s.view.teammates.length > 0) : [];
	const elsewhere = local?.hosts.filter((h) => !scopes.some((s) => s.view.here === h.id)) ?? [];
	const known = (id: string | null) => local?.hosts.find((h) => h.id === id);
	const name = (id: string | null) => {
		const desk = known(id);
		if (!desk) return "Unavailable desk";
		const words = visibleWords(desk.name);
		return local?.hosts.some((h) => h.id !== id && visibleWords(h.name) === words) ? `${words} · ${desk.admission.slice(0, 6)}` : words;
	};
	const placement = (s: Scope, actor: ComputerChoice) => {
		const person = visibleWords(actor.name);
		const assigned = actor.host;
		const choices: Choice[] = actor.own
			? [{ id: "own", name: "Own computer", detail: `Runs on ${name(s.view.here)}` }]
			: [{ id: "off", name: "Off" }];
		choices.push({ id: "auto", name: "Automatic", detail: assigned ? `Keep files on ${name(assigned)}` : "Use an available desk" });
		for (const h of s.view.hosts) {
			if ((!assigned || assigned === h.id) && known(h.id)?.admission === h.admission) {
				choices.push({ id: `pin-${h.admission}`, name: name(h.id), detail: status[h.state], group: "Pin to desk" });
			}
		}
		const select = (key: string) => {
			const pin = s.view.hosts.find((h) => key === `pin-${h.admission}`);
			if (!pin && key !== "off" && key !== "auto") return;
			if (key === "off" && !actor.enabled) return;
			void refresh(() => s.wire.command("spaces.place", {
				root: s.view.root, personaId: actor.id, enabled: key !== "off",
				...(actor.workload ? { workload: actor.workload } : {}), ...(pin ? { pin: target(pin) } : {}),
			}));
		};
		const current = actor.pin && known(actor.pin);
		const choice = !actor.enabled ? (actor.own ? "own" : "off") : actor.pin ? (current ? `pin-${current.admission}` : "Unavailable") : "auto";
		const detail = actor.reason ?? (assigned ? `Files on ${name(assigned)}`
			: actor.enabled ? "Assigned at first use"
			: actor.own ? `Its files stay on ${name(s.view.here)} if you switch` : undefined);
		return (
			<Row key={actor.id} title={person} detail={detail} tone={actor.enabled && actor.reason ? "warn" : undefined}>
				<Picker value={choice} choices={choices} placeholder="Off" label={`Computer for ${person}`} updown
					disabled={busy || (!actor.enabled && !!actor.reason)} onChange={select} />
			</Row>
		);
	};
	const host = ({ wire, view }: Scope) => {
		const h = known(view.here);
		if (!h) return null;
		const words = name(h.id);
		const state = view.hosts.find((row) => row.id === h.id)?.state;
		return (
			<Fragment key={view.here}>
				<SwitchRow title={words} tag={h.id === here ? "This desk" : "Server"}
					label={`Offer a computer on ${words}`} disabled={busy || (!list.comms && !view.offering)}
					detail={view.offering && state ? status[state] : undefined} checked={view.offering}
					onChange={(enabled) => void refresh(() => wire.command("spaces.offer", { root: view.root, enabled }))} />
				{view.hosted.map((d) => {
					const resume = d.paused && !d.running;
					const person = visibleWords(d.name);
					const action = resume ? "Resume" : "Stop";
					return (
						<Row kid key={d.workload} title={person} detail={d.running ? "Running" : d.paused ? "Paused here" : "Files saved"}>
							{(d.running || resume) && <TextKey label={`${action} ${person} on ${words}`} disabled={busy || (resume && (!view.offering || !list.comms))}
								onClick={() => void refresh(() => wire.command(resume ? "spaces.resumeHosted" : "spaces.stopHosted", { workload: d.workload }))}>{action}</TextKey>}
						</Row>
					);
				})}
			</Fragment>
		);
	};
	const more = <TextKey expanded={open} disabled={busy} onClick={() => setOpen(!open)}>{open ? "Done" : "Manage"}</TextKey>;
	return <>
		<Group title="Space computers" action={open && <TextKey disabled={busy} onClick={() => void refresh()}>Refresh</TextKey>}>
			<Row title="Run computers across desks" detail="Give any teammate an isolated computer on a desk you offer">{more}</Row>
			{open && problem && <Footnote tone="danger">{problem}</Footnote>}
			{open && busy && !local && <Footnote>Checking desks…</Footnote>}
			{open && local && <>
				{!list.comms && <Footnote>Cross-desk communication is off. New computers are paused.</Footnote>}
				{local.hosts.length === 0
					? <Footnote tone="accent">Home is moving. New computers wait until it finishes.</Footnote>
					: <Footnote>Each desk you offer runs one computer at a time for {visibleWords(list.space.name)}, with 2 CPUs and 4 GB of memory. Hosting shares no folders or logins.</Footnote>}
				{scopes.map(host)}
				{local.hosts.filter((h) => !scopes.some((s) => s.view.here === h.id)).map((h) => (
					<Row key={h.admission} title={name(h.id)} detail={h.state === "notShared" ? "Offer from that desk" : status[h.state]} />
				))}
			</>}
		</Group>
		{open && placing.map((s, i) => (
			<Group key={s.view.here} title="Teammates" where={name(s.view.here)}>
				{s.view.teammates.map((actor) => placement(s, actor))}
				{i === placing.length - 1 && <Footnote>
					Automatic picks an available desk on first use. Files stay on that desk, even when the computer is off.
					{elsewhere.length > 0 && ` Teammates on ${elsewhere.map((h) => name(h.id)).join(", ")} are placed from there.`}
				</Footnote>}
			</Group>
		))}
	</>;
}
