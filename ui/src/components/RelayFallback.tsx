import { useEffect, useState } from "react";
import { type Desk, useDesks, wireFor } from "../desks";
import type { PairedRelay, RemoteStatus } from "../generated/contract";
import { Picker } from "../ui/Menu";
import { Refusal, type Refused, refused } from "../ui/Refusal";
import { Group } from "./settings/Group";
import { Footnote, Row } from "./settings/Rows";

/** Only transport failures from remote/client.rs. A refused grant, wrong key,
 * expired invitation or unverified advertisement is not a routing problem. */
export function unreachable(reason: string | undefined): boolean {
	return reason === "The desk is unreachable." || reason === "The desk did not answer within ten seconds."
		|| reason === "The desk refused the connection." || reason === "Could not open TLS to the desk."
		|| reason === "The desk disconnected.";
}

/** A paired desk can carry visitors only if its current authenticated hello
 * says so. A bridge alone can be open even while the desk is unreachable. */
export function useRelayDesks(desks: Desk[]) {
	const [ready, setReady] = useState<Set<string>>(new Set());
	useEffect(() => {
		const open = new Set<string>();
		const stops = desks.filter((desk) => desk.kind === "remote" && desk.state === "open").map((desk) => {
			const remote = wireFor(desk.id);
			return remote.onConnection((state) => {
				if (state === "open" && remote.serves()?.includes("relay")) open.add(desk.id);
				else open.delete(desk.id);
				setReady(new Set(open));
			});
		});
		return () => { for (const stop of stops) stop(); };
	}, [desks]);
	return desks.filter((desk) => desk.kind === "remote" && desk.state === "open" && ready.has(desk.id));
}

export function LinkRoute({ relay, busy, onChange }: { relay: NonNullable<RemoteStatus["relay"]>; busy: boolean; onChange(only: boolean): void }) {
	if (typeof relay.linksRelayOnly !== "boolean") return null;
	return <>
		<Row title="Teammate links" detail={relay.linksRelayOnly ? `Only through ${relay.name}` : "Try direct first"}>
			<Picker updown label="Teammate links" value={relay.linksRelayOnly ? "only" : "auto"}
				choices={[{ id: "auto", name: "Automatic" }, { id: "only", name: "Always relay" }]}
				placeholder="Automatic" disabled={busy} onChange={(id) => onChange(id === "only")} />
		</Row>
		{relay.linksRelayOnly && <Footnote>Invite from this desk. Leave the other desk on Automatic. Links pause if the relay goes offline. Choose Automatic before removing it.</Footnote>}
	</>;
}

/** The relay is an extra way IN to this computer, not a proxy for an
 * outgoing claim. An invitation carries the address the relay gave its
 * maker. Never replay a failed claim or change who is linked here. */
export function RelayFallback({ inviting = false }: { inviting?: boolean }) {
	const desks = useDesks();
	const local = desks.find((desk) => desk.kind === "local");
	const core = local && wireFor(local.id);
	const capable = useRelayDesks(desks);
	const [servers, setServers] = useState<PairedRelay[]>([]);
	const [status, setStatus] = useState<RemoteStatus | null>(null);
	const [busy, setBusy] = useState(false);
	const [error, setError] = useState<Refused | null>(null);
	useEffect(() => {
		if (!core) return;
		let active = true;
		void Promise.all([core.command("remote.status", {}), core.command("remote.relays", {})]).then(([next, paired]) => {
			if (!active) return;
			setStatus(next);
			setServers(paired);
		}).catch((e: unknown) => {
			if (active) setError(refused("Couldn't read relays", e));
		});
		return () => { active = false; };
	}, [core]);

	const relay = status?.relay;
	// Selecting a relay starts registration. Only its answer makes the next
	// invitation usable from another network.
	useEffect(() => {
		if (!core || busy || !status?.enabled || status.error || !relay || relay.url) return;
		let active = true;
		const timer = setTimeout(() => {
			void core.command("remote.status", {}).then((next) => {
				if (active) setStatus(next);
			}).catch((e: unknown) => {
				if (active) setError(refused("Couldn't check the relay", e));
			});
		}, 2000);
		return () => { active = false; clearTimeout(timer); };
	}, [core, busy, status, relay]);

	const choose = async (deskId: string, linksRelayOnly?: boolean) => {
		if (!core || busy || (deskId === (relay?.deskId ?? "") && linksRelayOnly === undefined)) return;
		setBusy(true);
		setError(null);
		try {
			setStatus(await core.command("remote.relay", deskId ? { deskId, ...(linksRelayOnly === undefined ? {} : { linksRelayOnly }) } : {}));
		} catch (e) {
			setError(refused("Couldn't change the relay", e));
		} finally {
			setBusy(false);
		}
	};

	// A relay-only pairing has no desk socket. Its grant says what we may
	// ask, not whether the server will answer. Registration checks that.
	const choices = [
		...capable.map((desk) => ({ id: desk.id, name: desk.name, detail: "Desk" })),
		...servers.filter((server) => !desks.some((desk) => desk.id === server.deskId))
			.map((server) => ({ id: server.deskId, name: server.name, detail: "Server" })),
	];
	// Never pass a relay name as the picker's value: a name may equal another desk's id.
	if (relay && !choices.some((choice) => choice.id === relay.deskId)) {
		choices.unshift({ id: relay.deskId, name: relay.name, detail: "Current" });
	}
	return (
		<Group title="Try a relay">
			{inviting && <Footnote>On the other desk, choose a relay in Settings › Remote › Network, then paste a new link here.</Footnote>}
			{status && (choices.length > 0 || relay) && (
				<Row title="Relay to this computer" detail="For connections from other networks">
					<Picker
						updown
						label="Relay to this computer"
						value={relay?.deskId ?? ""}
						choices={relay?.linksRelayOnly ? choices : [{ id: "", name: "None" }, ...choices]}
						placeholder="None"
						disabled={busy}
						onChange={(id) => void choose(id)}
					/>
				</Row>
			)}
			{relay && <LinkRoute relay={relay} busy={busy} onChange={(only) => void choose(relay.deskId, only)} />}
			{status && !relay && choices.length === 0 && <Footnote>To use a server here, go to Settings › Remote › Network › Pair a relay.</Footnote>}
			{relay && !status.enabled && <Footnote>Turn on Remote access in Settings › Remote to use {relay.name}.</Footnote>}
			{relay && status.enabled && !error && (
				status.error ? <Refusal message="Check Remote access" detail={status.error} />
				: relay.error ? <Refusal message={`Couldn't reach ${relay.name}`} detail={relay.error} />
				: !relay.url ? <Footnote>Connecting to {relay.name}…</Footnote>
				: <Footnote tone="accent">{inviting ? `To invite from here through ${relay.name}, use Settings › Remote › Link a desk. Paste that link on the other desk.` : `${relay.name} can now carry connections to this computer.`}</Footnote>
			)}
			{error && <Refusal {...error} />}
		</Group>
	);
}
