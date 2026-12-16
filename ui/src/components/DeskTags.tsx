import { useEffect, useRef, useState } from "react";
import { LOCAL_DESK, wireFor } from "../desks";
import type { DeskTagChange, DeskTags } from "../generated/contract";
import { Footnote, Row, SwitchRow, TextKey } from "./settings/Rows";
import { visibleWords } from "./deskWords";

type Values = Record<string, DeskTags | undefined>;

/** Only an open seat advertising the new owner command can show switches.
 * A reconnect, new admission or Space invalidates outstanding reads. */
export function useDeskTags(seats: [string, string][]) {
	const identity = JSON.stringify(seats);
	const [values, setValues] = useState<Values>({});
	const [error, setError] = useState("");
	const [busy, setBusy] = useState(false);
	const revisions = useRef(new Map<string, number>());
	useEffect(() => {
		const wires = JSON.parse(identity) as [string, string][];
		setValues({});
		setError("");
		setBusy(false);
		const stops = wires.map(([id]) => {
			const wire = wireFor(id);
			return wire.onConnection((state) => {
				const rev = (revisions.current.get(id) ?? 0) + 1;
				revisions.current.set(id, rev);
				setValues((old) => ({ ...old, [id]: undefined }));
				if (state !== "open" || !wire.can("deskTags")) return;
				void wire.command("desks.tags", {}).then((data) => {
					if (revisions.current.get(id) === rev) setValues((old) => ({ ...old, [id]: data }));
				}, () => {
					if (revisions.current.get(id) === rev) setError("Could not read the tags for this desk.");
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
		setError("");
		try {
			const next = await wireFor(id).command("desks.tags", { change: choice });
			if (revisions.current.get(id) === rev) setValues((old) => ({ ...old, [id]: next }));
		} catch (reason) {
			if (revisions.current.get(id) === rev) setError(reason instanceof Error ? reason.message : String(reason));
		} finally {
			setBusy(false);
		}
	};
	return { values, change, busy, error, relay: values[LOCAL_DESK]?.relayId };
}

export function TagRows({ tags, on, name, deskId, memberKey }: {
	tags: ReturnType<typeof useDeskTags>;
	on: string;
	name: string;
	deskId: string;
	memberKey: string;
}) {
	const [confirm, setConfirm] = useState(false);
	const cancel = useRef<HTMLButtonElement>(null);
	const data = tags.values[on];
	const relay = tags.relay === deskId;
	const available = data?.relayCapable && on !== LOCAL_DESK && !!tags.values[LOCAL_DESK];
	useEffect(() => {
		if (!available || relay) setConfirm(false);
		else if (confirm) cancel.current?.focus();
	}, [available, relay, confirm]);
	if (!data) return null;
	return <>
		<SwitchRow kid title="Teammates" label={`Teammates on ${name}`} detail="Teammates can live and work on this desk." checked={data.teammates} disabled={tags.busy} onChange={(enabled) => void tags.change(on, { tag: "teammates", enabled })} />
		<SwitchRow kid title="Computers" label={`Computers on ${name}`} detail="Runs computers for teammates in this Space." checked={data.computers} disabled={tags.busy} onChange={(enabled) => void tags.change(on, { tag: "computers", enabled })} />
		{confirm && available && !relay ? (
			<Row kid whole title={`Use ${visibleWords(name)} as the Relay?`} detail={`Desks and phones may connect through ${visibleWords(name)}. It can see where connections come from, when, and how much they send, but not what passes through. It can interrupt connections.`}>
				<button type="button" ref={cancel} className="set-key set-key-inline" onClick={() => setConfirm(false)}>Cancel</button>
				<TextKey disabled={tags.busy} onClick={() => { setConfirm(false); void tags.change(LOCAL_DESK, { tag: "relay", deskId, key: memberKey }); }}>Use as Relay</TextKey>
			</Row>
		) : available || relay ? (
			<SwitchRow kid title="Relay" label={`Relay on ${name}`} detail={relay ? "This desk carries connections for this computer." : "Carries connections from outside your network."} checked={relay} disabled={tags.busy || relay} onChange={() => setConfirm(true)} />
		) : (
			<Row kid whole title="Relay" detail="This desk has no public Relay available to this computer." />
		)}
		{tags.error && <Footnote tone="danger">{tags.error}</Footnote>}
	</>;
}
