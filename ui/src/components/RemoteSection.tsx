import { useEffect, useRef, useState } from "react";
import type { DeviceRole, PairedRelay, RemoteStatus } from "../generated/contract";
import { allDesks, LOCAL_DESK, useConnectedRemotes, useDesks, wireFor, type Desk } from "../desks";
import { declineRelay, forgetRelay, moveDeskToRelay, pairDeskByLink, writeClipboard } from "../native";
import { Picker } from "../ui/Menu";
import { Refusal, refused, type Refused } from "../ui/Refusal";
import type { RosterEntry } from "../wire";
import { phonePlan, startPhone, type PhoneCode } from "../phonePairing";
import type { Space } from "../spaces";
import { LinkRoute, relayDesks } from "./RelayFallback";
import { ComputerWord, count, hostOf, shortDate } from "./settings/format";
import { Group, type Scope } from "./settings/Group";
import { type Back, SettingsPage } from "./settings/Page";
import { AddRow, ConfirmRow, EmptyRow, Footnote, FormFoot, FormRow, Glyph, OpenRow, PrimaryButton, Row, SwitchRow, TextKey } from "./settings/Rows";

/** A relay device may only stand in on this desk's relay (ADR 0006). */
const ROLE_LABELS: Record<DeviceRole, string> = { owner: "Owner", companion: "Companion", relay: "Relay only" };

/** Six digits as both computers show them: 482 913. */
export function spacedCode(code: string): string {
	return code.length === 6 ? `${code.slice(0, 3)} ${code.slice(3)}` : code;
}

export const SPACE_JOIN_NOTICE = "A desk without a Space joins the other desk’s Space. If neither has one, they create Personal. Both desks share their teammate lists.";

/**
 * Optional, and quiet until someone has one: the https address a tunnel, a
 * reverse proxy or a forwarded port gives this desk. Phones learn it and try
 * it after this computer's own addresses, so pairing still happens on the
 * network the phone is standing in. A page under Network.
 */
function PublicAddressPage({ status, busy, back, where, error, onSave }: { status: RemoteStatus; busy: boolean; back: Back; where: string | undefined; error: Refused | null; onSave: (url: string | null) => Promise<boolean> }) {
	const saved = status.publicUrl ?? "";
	const [text, setText] = useState(saved);
	// A tunnel runs on this computer, so it reaches a listener on all host IPs
	// through localhost, and one bound to a single address only through it.
	const target = status.endpoint && (status.host === "all" ? `https://localhost:${new URL(status.endpoint).port}` : status.endpoint);
	const changed = text.trim() !== saved;
	// Back to Network only once the desk has it; refused, the page stays with
	// the address as typed and says so, rather than closing as if it took.
	const save = (url: string | null) =>
		void onSave(url).then((taken) => {
			if (taken) back.onBack();
		});
	return (
		<SettingsPage title="Public address" back={back} meta={saved === "" ? "None" : hostOf(saved)} scope={where}>
			<form
				onSubmit={(e) => {
					e.preventDefault();
					save(text.trim() || null);
				}}
			>
				<Group title="Address" action={saved ? <TextKey danger disabled={busy} onClick={() => save(null)}>Remove</TextKey> : undefined}>
					<FormRow wide label="URL" htmlFor="public-address">
						<input id="public-address" className="field font-mono text-sm" type="url" inputMode="url" spellCheck={false} placeholder="https://desk.example.com" aria-label="Public address" value={text} disabled={busy} onChange={(e) => setText(e.target.value)} />
						<span className="set-hint">{target ? <>Tunnel to <span className="set-mono">{hostOf(target)}</span> · self-signed</> : "Turn on Remote access first"}</span>
					</FormRow>
				</Group>
				<FormFoot>
					<TextKey onClick={back.onBack}>Cancel</TextKey>
					<PrimaryButton type="submit" disabled={busy || !changed}>
						Save
					</PrimaryButton>
				</FormFoot>
			</form>
			{error && <Refusal {...error} />}
		</SettingsPage>
	);
}

/**
 * Whether to offer keeping `desk`'s server as a relay only (ADR 0006): its
 * hello on this session said it runs a relay, the person has not declined,
 * and this desktop has no teammates there. The roster is asked for afresh,
 * since a kept one may be from before a teammate was made.
 */
function useRelayOffer(desk: Desk | undefined): boolean {
	const [offer, setOffer] = useState(false);
	const deskId = desk?.id;
	const declined = desk?.relayDeclined === true;
	// A new endpoint is a new connection, and its hello is the one to read.
	const endpoint = desk === undefined ? "" : `${desk.origin} ${desk.token}`;
	// biome-ignore lint/correctness/useExhaustiveDependencies: a new endpoint is a new connection to read.
	useEffect(() => {
		setOffer(false);
		if (deskId === undefined || declined) return;
		const remote = wireFor(deskId);
		remote.connect();
		return remote.subscribe<RosterEntry>({ view: "roster" }, {
			snapshot: (entries) => setOffer(entries.length === 0 && (remote.serves()?.includes("relay") ?? false)),
			event: () => setOffer(false),
		});
	}, [deskId, declined, endpoint]);
	return offer;
}

/**
 * What the shell kept from pairing `deskId`: a relay's invitation (`hotline
 * pair --relay --link`, or any on a relay-only server) is kept as a
 * relay, not a desk (ADR 0006). A new relay becomes this desk's relay when it
 * has none, so pairing one is enough to use it; a relay already chosen is left
 * for the Relay picker to change. `relay` is undefined when it paired a desk.
 * Relays are this computer's, so its own desk is asked whichever is active.
 */
export async function keepPairedRelay(deskId: string): Promise<{ relays: PairedRelay[]; relay: PairedRelay | undefined; status: RemoteStatus | null }> {
	const local = allDesks().find((desk) => desk.kind === "local");
	if (local === undefined) throw new Error("No local desk for relays");
	const core = wireFor(local.id);
	const relays = await core.command("remote.relays", {});
	const relay = relays.find((one) => one.deskId === deskId);
	if (relay === undefined) return { relays, relay, status: null };
	const status = await core.command("remote.status", {});
	return { relays, relay, status: status.relay ? status : await core.command("remote.relay", { deskId }) };
}

/**
 * What kind of address this is, when its range says so: the private ranges
 * are this computer's local network, 100.64.0.0/10 the shared range a
 * Tailscale or VPN address is drawn from. Nothing for any other.
 */
export function addressKind(address: string): string | undefined {
	const host = address.replace(/^\[|\](:\d+)?$/g, "").replace(/:\d+$/, "");
	const parts = host.split(".").map(Number);
	if (parts.length === 4 && parts.every((part) => Number.isInteger(part) && part >= 0 && part <= 255)) {
		const [a = 0, b = 0] = parts;
		if (a === 10 || (a === 172 && b >= 16 && b <= 31) || (a === 192 && b === 168)) return "Local network";
		if (a === 100 && b >= 64 && b <= 127) return "Tailscale or VPN";
		if (a === 127) return `${ComputerWord()} only`;
		return undefined;
	}
	if (/^f[cd][0-9a-f]{2}:/i.test(host)) return "Local network";
	if (/^fe80:/i.test(host)) return "This link only";
	return undefined;
}

/** An address phones reach this desk at: its kind, and Copy, which says Copied for a moment. */
function AddressRow({ address }: { address: string }) {
	const [copied, setCopied] = useState(false);
	useEffect(() => {
		if (!copied) return;
		const timer = window.setTimeout(() => setCopied(false), 1500);
		return () => window.clearTimeout(timer);
	}, [copied]);
	return (
		<Row title={<span className="selectable">{address}</span>} mono detail={addressKind(address)}>
			<TextKey label={`Copy ${address}`} onClick={() => void writeClipboard(address).then(() => setCopied(true), () => {})}>
				{copied ? "Copied" : "Copy"}
			</TextKey>
		</Row>
	);
}

/** The shell accepts both owners and relays. Don't spend a desk invitation on the Network page. */
function relayInvitation(link: string): boolean {
	const prefix = "hotline://pair?";
	if (!link.startsWith(prefix)) return false;
	const encoded = link.slice(prefix.length).split("&").find((part) => part.startsWith("p="))?.slice(2);
	if (!encoded || encoded.length > 16384) return false;
	try {
		const payload = JSON.parse(atob(encoded.replaceAll("-", "+").replaceAll("_", "/")));
		return payload?.role === "relay" && !payload.kind;
	} catch { return false; }
}

/** Pairing another relay from the link `hotline pair --relay --link` prints there: a page under Network. */
function PairRelayPage({ busy, back, where, error, onAdd }: { busy: boolean; back: Back; where: string | undefined; error: Refused | null; onAdd(link: string): Promise<boolean> }) {
	const [link, setLink] = useState("");
	const ready = link.trim().startsWith("hotline://pair");
	return (
		<SettingsPage title="Pair a relay" back={back} scope={where}>
			<form
				onSubmit={(e) => {
					e.preventDefault();
					void onAdd(link.trim()).then((added) => {
						if (added) back.onBack();
					});
				}}
			>
				<Group title="Relay">
					<FormRow wide label="Link" htmlFor="relay-link">
						<input id="relay-link" className="field font-mono text-sm" spellCheck={false} placeholder="hotline://pair?p=…" aria-label="Relay link" value={link} disabled={busy} onChange={(e) => setLink(e.target.value)} />
						<span className="set-hint">
							From <span className="set-mono">hotline pair --relay --link</span>
						</span>
					</FormRow>
				</Group>
				<FormFoot>
					<TextKey onClick={back.onBack}>Cancel</TextKey>
					<PrimaryButton type="submit" disabled={busy || !ready}>
						Pair
					</PrimaryButton>
				</FormFoot>
			</form>
			{error && <Refusal {...error} />}
		</SettingsPage>
	);
}

export function RemoteSection({ space, scope, onBack }: { space?: Space | undefined; scope?: Scope; onBack?: (() => void) | undefined } = {}) {
	const [status, setStatus] = useState<RemoteStatus | null>(null);
	// This page controls this computer, even when a remote teammate is active.
	const wire = wireFor(LOCAL_DESK);
	const desks = useDesks();
	const connected = useConnectedRemotes(desks);
	const [single, setSingle] = useState(false);
	const plan = space && !single ? phonePlan(space, desks, connected) : undefined;
	const phone = useRef<ReturnType<typeof startPhone> | null>(null);
	const [issued, setIssued] = useState<PhoneCode | null>(null);
	const pairing = issued?.code ?? null;
	const clearPhone = () => {
		void phone.current?.cancel();
		phone.current = null;
		setIssued(null);
	};
	const [error, setError] = useState<Refused | null>(null);
	const [busy, setBusy] = useState(false);
	const [clock, setClock] = useState(Date.now());
	const [copied, setCopied] = useState(false);
	const [linked, setLinked] = useState(false);
	const [page, setPage] = useState<"network" | "public" | "relay" | null>(null);
	const [asking, setAsking] = useState<{ kind: "revoke" | "forget"; id: string } | null>(null);
	const [relays, setRelays] = useState<PairedRelay[]>([]);
	const revision = useRef(0);
	const pending = useRef(false);
	const mounted = useRef(false);
	useEffect(() => {
		mounted.current = true;
		let active = true;
		let refreshing = false;
		const refresh = () => {
			if (pending.current || refreshing) return;
			refreshing = true;
			const started = revision.current;
			void wire.command("remote.status", {}).then((next) => {
				if (active && started === revision.current) setStatus(next);
			}).catch((e: unknown) => {
				// A change's own refusal says more than a read that failed after it.
				if (active && started === revision.current) setError((was) => was ?? refused("Couldn't read remote access", e));
			}).finally(() => { refreshing = false; });
		};
		refresh();
		void wire.command("remote.relays", {}).then((paired) => { if (active) setRelays(paired); }).catch((e: unknown) => {
			if (active) setError((was) => was ?? refused("Couldn't read relays", e));
		});
		const timer = setInterval(() => { setClock(Date.now()); refresh(); }, 2000);
		return () => { active = false; mounted.current = false; clearInterval(timer); void phone.current?.cancel(); };
	}, [wire]);
	useEffect(() => {
		setLinked(false);
		const current = phone.current;
		if (!pairing || !current) return;
		let active = true;
		let polling = false;
		const poll = async () => {
			if (Number(pairing.expiresAt) <= Date.now()) { clearInterval(timer); return; }
			if (polling || pending.current) return;
			polling = true;
			const started = revision.current;
			try {
				const claimed = await current.poll();
				if (active && started === revision.current && claimed) {
					clearInterval(timer);
					setLinked(true);
				}
			} catch {
				if (active && started === revision.current) setError({ message: "Couldn't check the pairing" });
			} finally { polling = false; }
		};
		const timer = setInterval(() => void poll(), 2000);
		return () => {
			active = false;
			clearInterval(timer);
		};
	}, [pairing]);
	/**
	 * One change at a time, refused in `words`; answers whether it was made.
	 * `after` reads again what a step that half happened may have changed
	 * (a relay paired whose status never came back), so no list stays stale.
	 */
	const run = async (words: string, action: () => Promise<void>, after?: () => Promise<void>): Promise<boolean> => {
		if (pending.current) return false;
		pending.current = true;
		revision.current++;
		setBusy(true);
		setError(null);
		try {
			await action();
			return true;
		} catch (e) {
			if (mounted.current) setError(refused(words, e));
			await after?.();
			return false;
		} finally {
			revision.current++;
			pending.current = false;
			if (mounted.current) setBusy(false);
		}
	};
	/** The relays and the status as the desk has them now, each kept as it was when its read fails too. */
	const reread = async () => {
		const [paired, next] = await Promise.allSettled([wire.command("remote.relays", {}), wire.command("remote.status", {})]);
		if (!mounted.current) return;
		if (paired.status === "fulfilled") setRelays(paired.value);
		if (next.status === "fulfilled") setStatus(next.value);
	};
	const configure = (enabled: boolean, host = status?.host ?? "all") => run("Couldn't change remote access", async () => {
		clearPhone();
		setCopied(false);
		setStatus(await wire.command("remote.configure", { enabled, host }));
	});
	const expiresAt = pairing ? Number(pairing.expiresAt) : 0;
	const expired = pairing !== null && expiresAt <= clock;
	const beginPairing = () => run("Couldn't link a phone", async () => {
		// A replacement invalidates the displayed invitation, even while its reply is pending.
		clearPhone();
		const current = startPhone(wire, plan);
		phone.current = current;
		try {
			const next = await current.issue();
			if (!next || !mounted.current) return;
			setIssued(next);
		} catch (error) {
			void current.cancel();
			// A host refusal could quote a member URL. Never put it behind Details.
			if (plan) throw new Error("Check remote access on this computer and try again.");
			throw error;
		}
		setClock(Date.now());
		setCopied(false);
	});
	const host = status?.host ?? "all";
	// A relay is a server this computer pairs with, as a desk or as a relay
	// only; the server carries sealed records it cannot read, and phones
	// still pin this desk.
	const capable = relayDesks(connected);
	const relayOnly = relays.filter((one) => !desks.some((desk) => desk.id === one.deskId));
	const relay = status?.relay ?? null;
	const relayDesk = desks.find((desk) => desk.id === relay?.deskId);
	const offered = useRelayOffer(relayDesk);
	const relayThrough = (deskId: string | null) => run("Couldn't change the relay", async () => {
		setStatus(await wire.command("remote.relay", deskId ? { deskId } : {}));
	});
	const addRelay = async (link: string) => {
		let added = false;
		if (!relayInvitation(link)) {
			setError({ message: "Use a relay link here. Add a desk in Settings › Desks." });
			return false;
		}
		await run("Couldn't pair the relay", async () => {
			const kept = await keepPairedRelay((await pairDeskByLink(link)).deskId);
			setRelays(kept.relays);
			if (!kept.status) throw new Error("The relay wasn't added.");
			setStatus(kept.status);
			added = true;
		}, reread);
		return added;
	};
	const forget = (deskId: string) => run("Couldn't forget the relay", async () => {
		// The core keeps its chosen relay by id, and forgetting the server
		// does not clear it: stop standing in on it first.
		if (relay?.deskId === deskId) setStatus(await wire.command("remote.relay", {}));
		await forgetRelay(deskId);
		setRelays(await wire.command("remote.relays", {}));
	}, reread);
	const moveToRelay = (deskId: string) => run("Couldn't move to relay", async () => {
		await moveDeskToRelay(deskId);
		setRelays(await wire.command("remote.relays", {}));
	}, reread);
	// The address it was told to listen on is no longer one of this computer's.
	const hostGone = status?.enabled === true && host !== "all" && !status.addresses.includes(host);
	// Remote is drawn only for this computer's own desk (a server's says where
	// it pairs instead), so everything here is kept on this computer.
	const where = scope?.computer;
	const toRemote: Back = { label: "Remote", onBack: () => setPage(null) };
	const toNetwork: Back = { label: "Network", onBack: () => setPage("network") };
	// The listener's own state (`status.error`, "Waiting for …") is the desk's sentence, not a refusal of ours.
	const problem: Refused | null = error ?? (status?.error ? { message: status.error } : null);
	const refusal = problem ? <Refusal {...problem} /> : null;
	const hostWords = host === "all" ? "All host IPs" : hostGone ? `${host} (unavailable)` : host;

	if (page === "public" && status) {
		return <PublicAddressPage key={status.publicUrl ?? ""} status={status} busy={busy} back={toNetwork} where={where} error={problem} onSave={(url) => run(url ? "Couldn't save the address" : "Couldn't remove the address", async () => { setStatus(await wire.command("remote.public_url", url ? { url } : {})); })} />;
	}
	if (page === "relay") {
		return <PairRelayPage busy={busy} back={toNetwork} where={where} error={problem} onAdd={addRelay} />;
	}
	if (page === "network") {
		return (
			<SettingsPage title="Network" back={toRemote} meta={status?.enabled ? `Listening on ${host === "all" ? "all IPs" : host}` : "Remote access off"} scope={where}>
				<Group title="Listening">
					<Row glyph={hostGone ? <Glyph state="warn" /> : undefined} title="Listen on" detail={hostGone ? `${host} is unavailable` : "The network phones use"} tone={hostGone ? "warn" : undefined}>
						<Picker
							updown
							value={host}
							choices={[
								{ id: "all", name: "All host IPs" },
								...(host !== "all" && !status?.addresses.includes(host) ? [{ id: host, name: `${host} (unavailable)` }] : []),
								...(status?.addresses ?? []).map((address) => ({ id: address, name: address })),
							]}
							placeholder="All host IPs"
							label="Listen on"
							disabled={busy || !status}
							onChange={(id) => void configure(status?.enabled ?? false, id)}
						/>
					</Row>
					{status && <OpenRow title="Public address" detail="For a tunnel or proxy" value={status.publicUrl ? hostOf(status.publicUrl) : "None"} onOpen={() => setPage("public")} />}
				</Group>
				{status?.enabled && status.endpoints.length > 0 && (
					<Group title="Addresses" count={status.endpoints.length}>
						{status.endpoints.map((endpoint) => (
							<AddressRow key={endpoint} address={hostOf(endpoint)} />
						))}
					</Group>
				)}
				<Group title="Relay servers" count={relayOnly.length > 0 ? `${relayOnly.length} paired` : undefined}>
					{(capable.length > 0 || relayOnly.length > 0 || relay) && (
						<Row title="Relay through" detail={relay?.url ? `Also through ${relay.name}` : "A paired server"}>
							<Picker
								updown
								value={relay?.deskId ?? ""}
								choices={[
									...(relay?.linksRelayOnly ? [] : [{ id: "", name: "None" }]),
									...(relay && !capable.some((desk) => desk.id === relay.deskId) && !relayOnly.some((one) => one.deskId === relay.deskId) ? [{ id: relay.deskId, name: relay.name }] : []),
									...capable.map((desk) => ({ id: desk.id, name: desk.name })),
									// Labelled by this desktop's grant there, which pairing fixed;
									// what the server runs can change after it and is not kept.
									...relayOnly.map((one) => ({ id: one.deskId, name: one.name, detail: "Relay" })),
								]}
								placeholder="None"
								label="Relay"
								disabled={busy || !status}
								onChange={(id) => void relayThrough(id || null)}
							/>
						</Row>
					)}
					{relay && <LinkRoute relay={relay} busy={busy} onChange={(linksRelayOnly) => void run("Couldn't change the route", async () => {
						setStatus(await wire.command("remote.relay", { deskId: relay.deskId, linksRelayOnly }));
					})} />}
					{relayOnly.map((one) =>
						asking?.kind === "forget" && asking.id === one.deskId ? (
							<ConfirmRow key={one.deskId} question={`Forget ${one.name}?`} act="Forget" busy={busy} holdCancel={false} onCancel={() => setAsking(null)} onAct={() => { setAsking(null); void forget(one.deskId); }} />
						) : (
							<Row key={one.deskId} title={one.name} detail="Relay only">
								<TextKey danger disabled={busy || (relay?.deskId === one.deskId && relay.linksRelayOnly)} onClick={() => setAsking({ kind: "forget", id: one.deskId })}>
									Forget
								</TextKey>
							</Row>
						),
					)}
					<AddRow label="Pair a relay" disabled={busy} onAdd={() => setPage("relay")} />
					{relay?.error && status?.enabled && <Footnote tone="danger">{`${relay.name}: ${relay.error}`}</Footnote>}
				</Group>
				{refusal}
			</SettingsPage>
		);
	}

	const everyDevice = [...(status?.devices ?? [])].sort((a, b) => Number(!b.publicKey) - Number(!a.publicKey));
	// Desktops are listed apart; a device paired before kinds is listed with the phones.
	const devices = everyDevice.filter((device) => device.kind !== "desktop");
	const desktops = everyDevice.filter((device) => device.kind === "desktop");
	const meta = status === null ? undefined : status.enabled ? `On · ${count(devices.length, "phone")}` : "Off";
	const showing = pairing !== null && !expired && !linked;
	const scopePlan = showing ? issued?.plan : plan;
	// Remote is drawn only for this computer's own desk (a server's says where
	// it pairs instead), so everything here is kept on this computer.
	return (
		<SettingsPage title="Remote" meta={meta} scope={where} docs="phone/away/" onBack={onBack}>
			<section aria-label="Remote access">
				<Group title="Connection">
					{offered && relayDesk && (
						<fieldset className="set-callout m-0 min-w-0 border-0" aria-label="Relay only">
							<Row glyph={<Glyph state="warn" />} title={`Use ${relayDesk.name} as relay?`} detail="Its desk access ends">
								<TextKey disabled={busy} onClick={() => void run("Couldn't keep as desk", () => declineRelay(relayDesk.id))}>
									Keep as desk
								</TextKey>
								<PrimaryButton disabled={busy} onClick={() => void moveToRelay(relayDesk.id)}>
									Use as relay
								</PrimaryButton>
							</Row>
						</fieldset>
					)}
					<SwitchRow
						glyph={hostGone ? <Glyph state="warn" /> : undefined}
						title="Remote access"
						detail={!status?.enabled ? "Phones can't reach this desk" : hostGone ? `${host} is unavailable` : "Off disconnects every phone"}
						tone={hostGone ? "warn" : undefined}
						checked={status?.enabled ?? false}
						disabled={busy || !status}
						onChange={(on) => void configure(on)}
					/>
					<OpenRow
						title="Network"
						detail={[hostWords, relay ? `relay ${relay.name}` : undefined, status?.publicUrl ? hostOf(status.publicUrl) : undefined].filter(Boolean).join(" · ")}
						disabled={!status}
						onOpen={() => setPage("network")}
					/>
				</Group>
			</section>
			{status && (status.enabled || status.devices.length > 0) && (
				<section aria-label="Mobile pairing">
					<Group
						title="Phones"
						count={devices.length}
						action={
							status.enabled && space && showing ? (
								<TextKey disabled={busy} onClick={clearPhone}>Cancel</TextKey>
							) : status.enabled ? (
								<TextKey disabled={busy} onClick={() => void beginPairing()}>
									Link a phone
								</TextKey>
							) : undefined
						}
					>
						{status.enabled && space && (
							<>
								<Row title="Link to" detail={single ? "One desk" : "One scan"}>
									<Picker updown label="Phone access" value={single ? "single" : "space"} disabled={busy || showing}
										choices={[{ id: "space", name: `Space · ${space.name}` }, { id: "single", name: "This desk only" }]}
										placeholder="Space" onChange={(id) => setSingle(id === "single")} />
								</Row>
								<Footnote>Owner access: {[ComputerWord(), ...(scopePlan?.peers.map((desk) => desk.name) ?? [])].join(", ")}</Footnote>
								{scopePlan && <Footnote>On reconnect, your phone automatically gets owner access to new desks this computer owns in the Space.</Footnote>}
								{scopePlan && scopePlan.skipped.length > 0 && <Footnote tone="danger">Not included yet: {scopePlan.skipped.join(", ")}</Footnote>}
							</>
						)}
						{status.enabled && pairing && showing && (
							<section className="set-callout set-pairing" aria-label="Pairing code">
								<img className="set-qr" src={`data:image/svg+xml,${encodeURIComponent(pairing.qrSvg)}`} alt="Pairing QR code" />
								<div className="set-pairing-words">
									<p className="set-row-title">Scan with the phone app</p>
									<p className="set-row-detail">
										Expires in <span className="set-mono">{Math.max(0, Math.ceil((expiresAt - clock) / 1000))}s</span>
									</p>
									<TextKey disabled={busy} onClick={() => void run("Couldn't copy the link", async () => {
										try { await writeClipboard(issued?.plan ? pairing.url : pairing.link); }
										catch { throw new Error("Scan the code instead."); }
										setCopied(true);
									})}>
										{copied ? "Copied" : "Copy link"}
									</TextKey>
								</div>
							</section>
						)}
						{linked && <Footnote tone="accent">Phone linked{issued?.plan?.peers.length ? " · Check the other desks on your phone" : ""}</Footnote>}
						{expired && !linked && <Footnote>Code expired</Footnote>}
						{devices.length === 0 && !pairing && !space && <EmptyRow>No phones yet</EmptyRow>}
						{devices.map((device) =>
							asking?.kind === "revoke" && asking.id === device.id ? (
								<ConfirmRow
									key={device.id}
									question={`Revoke ${device.name}?`}
									detail="It can't reach this desk"
									act="Revoke"
									busy={busy}
									holdCancel={false}
									onCancel={() => setAsking(null)}
									onAct={() => {
										setAsking(null);
										void run("Couldn't revoke the phone", async () => { setStatus(await wire.command("remote.revoke", { deviceId: device.id })); clearPhone(); });
									}}
								/>
							) : (
								<Row
									key={device.id}
									glyph={<Glyph state={device.publicKey ? "on" : "warn"} label={device.publicKey ? "Paired" : "Needs re-pair"} />}
									title={device.name}
									tag={ROLE_LABELS[device.role].toLowerCase()}
									detail={device.publicKey ? <>Paired <span className="set-mono">{shortDate(Number(device.pairedAt))}</span></> : "Needs re-pair · link it again"}
									tone={device.publicKey ? undefined : "warn"}
								>
									<TextKey danger disabled={busy} onClick={() => setAsking({ kind: "revoke", id: device.id })}>
										Revoke
									</TextKey>
								</Row>
							),
						)}
					</Group>
				</section>
			)}
			{desktops.length > 0 && (
				<section aria-label="Paired desktops">
					<Group title="Desktops" count={desktops.length}>
						{desktops.map((device) =>
							asking?.kind === "revoke" && asking.id === device.id ? (
								<ConfirmRow
									key={device.id}
									question={`Revoke ${device.name}?`}
									detail="It can't reach this desk"
									act="Revoke"
									busy={busy}
									holdCancel={false}
									onCancel={() => setAsking(null)}
									onAct={() => {
										setAsking(null);
										void run("Couldn't revoke the desktop", async () => { setStatus(await wire.command("remote.revoke", { deviceId: device.id })); });
									}}
								/>
							) : (
								<Row key={device.id} glyph={<Glyph state="on" label="Paired" />} title={device.name} tag="desktop" detail={<>Paired <span className="set-mono">{shortDate(Number(device.pairedAt))}</span></>}>
									<TextKey danger disabled={busy} onClick={() => setAsking({ kind: "revoke", id: device.id })}>
										Revoke
									</TextKey>
								</Row>
							),
						)}
					</Group>
				</section>
			)}
			{refusal}
		</SettingsPage>
	);
}
