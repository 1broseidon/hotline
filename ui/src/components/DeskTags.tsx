import { useEffect, useRef, useState } from "react";
import { LOCAL_DESK, wireFor } from "../desks";
import { hasSpaceMembersPush, onSpaceMembersPush } from "../spaces";
import type { DeskTagChange, DeskTags, SpaceRelayStatus } from "../generated/contract";
import { Footnote, Row, RowText, SwitchRow, TextKey } from "./settings/Rows";
import { visibleWords } from "./deskWords";

type Values = Record<string, DeskTags | undefined>;

/** Only an open seat advertising the new owner command can show switches.
 * A reconnect, new admission or Space invalidates outstanding reads. A
 * refusal is kept by the desk it came from, so its row can say so while it
 * is closed; `error` is the first, for a page with no rows of its own. */
export function useDeskTags(seats: [string, string][]) {
	const identity = JSON.stringify(seats);
	const [values, setValues] = useState<Values>({});
	const [errors, setErrors] = useState<Record<string, string>>({});
	const fail = (id: string, words: string) => setErrors((old) => ({ ...old, [id]: words }));
	const clear = (id: string) => setErrors((old) => (old[id] ? { ...old, [id]: "" } : old));
	const [busy, setBusy] = useState(false);
	const revisions = useRef(new Map<string, number>());
	useEffect(() => {
		const wires = JSON.parse(identity) as [string, string][];
		setValues({});
		setErrors({});
		setBusy(false);
		const stops = wires.map(([id]) => {
			const wire = wireFor(id);
			return wire.onConnection((state) => {
				const rev = (revisions.current.get(id) ?? 0) + 1;
				revisions.current.set(id, rev);
				setValues((old) => ({ ...old, [id]: undefined }));
				setErrors((old) => (old[id] ? { ...old, [id]: "" } : old));
				if (state !== "open" || !wire.can("deskTags")) return;
				void wire.command("desks.tags", {}).then((data) => {
					if (revisions.current.get(id) === rev) setValues((old) => ({ ...old, [id]: data }));
				}, () => {
					if (revisions.current.get(id) === rev) setErrors((old) => ({ ...old, [id]: "Could not read the roles on this desk." }));
				});
			});
		});
		return () => {
			for (const stop of stops) stop();
			for (const [id] of wires) revisions.current.set(id, (revisions.current.get(id) ?? 0) + 1);
		};
	}, [identity]);
	const change = async (id: string, choice: DeskTagChange) => {
		if (busy || !values[id]) return;
		const rev = revisions.current.get(id);
		setBusy(true);
		clear(id);
		try {
			const next = await wireFor(id).command("desks.tags", { change: choice });
			if (revisions.current.get(id) === rev) setValues((old) => ({ ...old, [id]: next }));
		} catch (reason) {
			if (revisions.current.get(id) === rev) fail(id, reason instanceof Error ? reason.message : String(reason));
		} finally {
			setBusy(false);
		}
	};
	const local = values[LOCAL_DESK];
	const relay = local?.relayId;
	const status = local?.spaceRelay;
	// Refresh relay status on `spaceMembers` push when advertised; fall back to 5s polling on older desks.
	// Never let a late read overwrite a switch, a reconnect or a new Space.
	useEffect(() => {
		if (!relay || busy) return;
		let active = true;
		let pending = false;
		const refresh = async () => {
			if (pending) return;
			pending = true;
			for (const id of new Set([LOCAL_DESK, relay])) {
				const rev = revisions.current.get(id);
				if (!active || !rev || !(JSON.parse(identity) as [string, string][]).some(([seat]) => seat === id)) continue;
				const wire = wireFor(id);
				if (!wire.can("deskTags")) continue;
				const next = await wire.command("desks.tags", {}).catch(() => undefined);
				if (active && next && revisions.current.get(id) === rev) setValues((old) => old[id] ? { ...old, [id]: next } : old);
			}
			pending = false;
		};
		if (hasSpaceMembersPush()) {
			const stop = onSpaceMembersPush(() => void refresh());
			return () => { active = false; stop(); };
		}
		const timer = setInterval(() => void refresh(), 5000);
		return () => { active = false; clearInterval(timer); };
	}, [busy, identity, relay]);
	const setRelay = async (on: string, deskId: string, key: string, remove: boolean) => {
		if (busy || !status || remove !== (deskId === relay)) return;
		const previous = status.revision;
		const target = revisions.current.get(on);
		const here = revisions.current.get(LOCAL_DESK);
		setBusy(true);
		clear(on);
		try {
			let route = null;
			const changed = "The desk or Space changed. Check the Relay again.";
			if (!remove) {
				const base = values[on]?.spaceRelay?.base;
				if (!base) throw new Error(changed);
				const result = await wireFor(on).command("desks.tags", { change: { tag: "offerRelay", previous, base } });
				route = result.spaceRelay?.offer;
				if (!route || route.deskId !== deskId || route.key !== key || route.base !== base || route.previous !== previous) throw new Error(changed);
			}
			if (here !== revisions.current.get(LOCAL_DESK) || target !== revisions.current.get(on)) throw new Error(changed);
			const next = await wireFor(LOCAL_DESK).command("desks.tags", { change: { tag: "chooseRelay", previous, route } });
			if (here === revisions.current.get(LOCAL_DESK)) setValues(old => ({ ...old, [LOCAL_DESK]: next }));
		} catch (reason) {
			if (here === revisions.current.get(LOCAL_DESK)) fail(on, reason instanceof Error ? reason.message : String(reason));
		} finally {
			setBusy(false);
		}
	};
	const error = Object.values(errors).find(Boolean) ?? "";
	return { values, change, busy, errors, error, relay, status, setRelay };
}

function names(ids: string[], said: (id: string) => string) {
	return ids.map(id => visibleWords(said(id))).join(", ") || "None";
}

/** Which desks lose their way in when the Relay goes. `plain` sets the lines inside a confirmation, off the tree. */
export function RelayLoss({ status, name, said, plain = false }: { status: SpaceRelayStatus; name: string; said: (id: string) => string; plain?: boolean }) {
	const note = `${visibleWords(name)} keeps what it has already seen. A desk that is away may keep trying it until it next connects to the Space.`;
	if (plain) return <>
		<RowText whole title="Will not be reachable from outside your network" detail={names(status.affected, said)} />
		<RowText whole title="Away, so not known" detail={names(status.away, said)} />
		<p className="set-foot">{note}</p>
	</>;
	return <>
		<Row kid whole title="Will not be reachable from outside your network" detail={names(status.affected, said)} />
		<Row kid whole title="Away, so not known" detail={names(status.away, said)} />
		<Footnote>{note}</Footnote>
	</>;
}

/**
 * A desk's roles, inside its opened row on Settings › Devices: Teammates and
 * Computers as switches, and the Relay, chosen after a confirmation. A desk
 * whose roles could not be read says so in their place.
 */
export function RoleRows({ tags, on, name, deskId, memberKey, said = id => id, desks = [] }: {
	tags: ReturnType<typeof useDeskTags>;
	on: string;
	name: string;
	deskId: string;
	memberKey: string;
	said?: (id: string) => string;
	desks?: string[];
}) {
	const [review, setReview] = useState<string | null>(null);
	const cancel = useRef<HTMLButtonElement>(null);
	const data = tags.values[on];
	const relay = tags.relay === deskId;
	const available = tags.status && (relay || data?.spaceRelay?.base);
	const identity = JSON.stringify([deskId, memberKey, name, tags.status?.revision, data?.spaceRelay?.base, relay]);
	const confirm = review === identity;
	useEffect(() => {
		if (!available || !confirm) setReview(null);
		else cancel.current?.focus();
	}, [available, confirm]);
	const host = data?.spaceRelay;
	const moving = relay && host && host.revision === tags.status?.revision;
	const total = desks.filter(d => d !== deskId);
	const ready = total.filter(d => host?.ready.includes(d));
	const away = total.filter(d => !ready.includes(d) && tags.status?.away.includes(d));
	const error = tags.errors[on];
	if (!data && !relay) return error ? <Row kid whole title="Roles" detail={error} tone="danger" /> : null;
	return <>
		{data && <>
		<SwitchRow kid title="Teammates" label={`Teammates on ${name}`} detail="Teammates can live and work on this desk." checked={data.teammates} disabled={tags.busy} onChange={(enabled) => void tags.change(on, { tag: "teammates", enabled })} />
		<SwitchRow kid title="Computers" label={`Computers on ${name}`} detail="Runs computers for teammates in this Space." checked={data.computers} disabled={tags.busy} onChange={(enabled) => void tags.change(on, { tag: "computers", enabled })} />
		</>}
		{moving && ready.length < total.length && !confirm && <Row kid whole title="Relay" detail={`${ready.length} of ${total.length} desks have moved to this Relay.${away.length > 0 ? ` Away, so not yet moved: ${names(away, said)}.` : ""}`} />}
		{confirm && available && tags.status ? <>
			{/* The question, what it costs, then the two keys: read top to bottom, Cancel first. */}
			<div className="set-row set-confirm" data-confirm="" data-stack="">
				<RowText whole title={relay ? `Remove the Relay from ${visibleWords(name)}?` : `Use ${visibleWords(name)} as the Relay?`} detail={relay ? "Desks and phones will use direct connections." : `Desks and phones may connect through ${visibleWords(name)}. It can see where connections come from, when, and how much they send, but not what passes through. It can interrupt connections.`} />
				{relay && <RelayLoss plain name={name} status={tags.status} said={said} />}
				<span className="set-end">
					<button type="button" ref={cancel} className="set-key set-key-inline" onClick={() => setReview(null)}>Cancel</button>
					<TextKey disabled={tags.busy} onClick={() => { setReview(null); void tags.setRelay(on, deskId, memberKey, relay); }}>{relay ? "Remove Relay" : "Use as Relay"}</TextKey>
				</span>
			</div>
		</> : available ? (
			<SwitchRow kid title="Relay" label={`Relay on ${name}`} detail={relay ? "Carries connections for this Space." : "Carries connections from outside your network."} checked={relay} disabled={tags.busy} onChange={() => setReview(identity)} />
		) : (
			<Row kid whole title="Relay" detail="This desk needs a public HTTPS address and Remote turned on." />
		)}
		{error && <Footnote tone="danger">{error}</Footnote>}
	</>;
}
