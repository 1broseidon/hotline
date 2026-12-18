import { OWNER_NOTICE } from "./WorkConsent";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { useConnectedRemotes, useDesks } from "../desks";
import type { DeviceRole, RemoteDevice, SpaceDevice } from "../generated/contract";
import { writeClipboard } from "../native";
import { type PhoneCode, phonePlan, startPhone } from "../phonePairing";
import type { Space } from "../spaces";
import { Picker } from "../ui/Menu";
import { Refusal } from "../ui/Refusal";
import type { RemoteAccess } from "./remoteAccess";
import { ComputerWord, shortDate } from "./settings/format";
import { Group } from "./settings/Group";
import { ConfirmRow, EmptyRow, Footnote, Glyph, MoreKey, Row, TextKey, Value } from "./settings/Rows";

// Match whole, fixed host messages only. A refusal can quote a private invitation URL.
const SPACE_REFUSALS = [
	"Check the desks in this Space and start pairing again.",
	"The Space changed. Start pairing again.",
	"Too many addresses for one scan.",
	"Enable remote access first.",
];

/** A relay device may only stand in on this desk's relay (ADR 0006). */
const ROLE_LABELS: Record<DeviceRole, string> = { owner: "Owner", companion: "Companion", relay: "Relay only" };

/** The Space's side of the phones: who its member list names, and the one way a phone leaves it. */
export type SpacePhones = {
	/** The Space's name. */
	space: string;
	phones: readonly SpaceDevice[];
	/** The removal being asked in this phone's place, when it is the one being asked. */
	asking(phone: SpaceDevice): ReactNode;
	onRemove(phone: SpaceDevice): void;
};

/**
 * A phone paired with this desk and a phone in the Space are one phone when
 * the pairing's key is the member's key: the key is what the Space admitted.
 * A pairing from before keys has none, so it is matched by its id. Anything
 * else is two phones, and each keeps its own row.
 */
function samePhone(paired: RemoteDevice, member: SpaceDevice): boolean {
	return paired.publicKey ? paired.publicKey === member.key : paired.id === member.id;
}

type PhoneRow = { paired?: RemoteDevice | undefined; member?: SpaceDevice | undefined };

/** The phones as the page lists them: each once, the ones paired with this desk first. */
export function phoneRows(devices: readonly RemoteDevice[], inSpace: readonly SpaceDevice[]): PhoneRow[] {
	const paired = devices.filter((device) => device.kind !== "desktop").sort((a, b) => Number(!b.publicKey) - Number(!a.publicKey));
	return [
		...paired.map((device) => ({ paired: device, member: inSpace.find((member) => samePhone(device, member)) })),
		...inSpace.filter((member) => !paired.some((device) => samePhone(device, member))).map((member) => ({ member })),
	];
}

/**
 * Every phone, once: the ones paired with this desk and the ones in the
 * Space, a phone that is both on one row. At rest the group is only phones.
 * Linking a phone is the group's key: it opens the code, and what the code
 * links to (the Space or this desk alone) is chosen there, beside it. With
 * remote access off the group says so in one row and turns it on there, and
 * a code that is showing when remote access goes off is cancelled at once.
 */
export function Phones({ remote, space, members }: { remote: RemoteAccess; space?: Space | undefined; members?: SpacePhones | undefined }) {
	const { wire, status, setStatus, busy, run, clock, setClock, revision, pending } = remote;
	const desks = useDesks();
	const connected = useConnectedRemotes(desks);
	const [single, setSingle] = useState(false);
	const planFor = (one: boolean) => (space && !one ? phonePlan(space, desks, connected) : undefined);
	const phone = useRef<ReturnType<typeof startPhone> | null>(null);
	const [issued, setIssued] = useState<PhoneCode | null>(null);
	const pairing = issued?.code ?? null;
	const [copied, setCopied] = useState(false);
	const [linked, setLinked] = useState(false);
	/** A code is being asked for: its place is held open, so choosing what it links to does not close it. */
	const [opening, setOpening] = useState(false);
	const [revoking, setRevoking] = useState<string | null>(null);
	const mounted = useRef(false);
	const clearPhone = () => {
		void phone.current?.cancel();
		phone.current = null;
		setIssued(null);
	};
	useEffect(() => {
		mounted.current = true;
		return () => { mounted.current = false; void phone.current?.cancel(); };
	}, []);
	// Off, however it came to be (Connection, another window): no invitation outlives the listener.
	const off = status?.enabled === false;
	useEffect(() => {
		if (!off) return;
		void phone.current?.cancel();
		phone.current = null;
		setIssued(null);
		setOpening(false);
	}, [off]);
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
				if (active && started === revision.current) remote.setError({ message: "Couldn't check the pairing" });
			} finally { polling = false; }
		};
		const timer = setInterval(() => void poll(), 2000);
		return () => {
			active = false;
			clearInterval(timer);
		};
	}, [pairing, pending, revision, remote.setError]);

	const inSpace = members?.phones ?? [];
	const rows = phoneRows(status?.devices ?? [], inSpace);
	const phoneRow = ({ paired: device, member }: PhoneRow): ReactNode => {
		const name = device?.name ?? member?.name ?? "";
		const key = device ? `paired:${device.id}` : `member:${member?.key}`;
		const removal = member && members?.asking(member);
		if (removal) return removal;
		if (device && revoking === device.id)
			return (
				<ConfirmRow
					key={key}
					question={`Revoke ${device.name}?`}
					detail="It can't reach this desk"
					act="Revoke"
					busy={busy}
					holdCancel={false}
					onCancel={() => setRevoking(null)}
					onAct={() => {
						setRevoking(null);
						void run("Couldn't revoke the phone", async () => {
							if (!wire) return;
							setStatus(await wire.command("remote.revoke", { deviceId: device.id }));
							clearPhone();
						});
					}}
				/>
			);
		const code = member?.key.slice(0, 8);
		// Two members under one id are told apart by their keys.
		const twin = member !== undefined && inSpace.some((other) => other.id === member.id && other.key !== member.key);
		// In the Space and not paired here, once this desk has said who is: said on the row, as every phone's standing is.
		const apart = !device && status ? "Not linked to this desk" : undefined;
		const revoke = device && (() => setRevoking(device.id));
		const remove = member && members && (() => members.onRemove(member));
		return (
			<Row
				key={key}
				glyph={device ? <Glyph state={device.publicKey ? "on" : "warn"} label={device.publicKey ? "Paired" : "Needs re-pair"} /> : apart ? <Glyph state="off" label={apart} /> : undefined}
				title={name}
				tag={device ? ROLE_LABELS[device.role].toLowerCase() : undefined}
				detail={device ? (device.publicKey ? <>Paired <span className="set-mono">{shortDate(Number(device.pairedAt))}</span></> : "Needs re-pair · link it again") : [twin ? code : undefined, apart].filter(Boolean).join(" · ") || undefined}
				tip={device ? undefined : code}
				tone={device && !device.publicKey ? "warn" : undefined}
			>
				{revoke && remove ? (
					<MoreKey label={`More for ${name}`} entries={[
						{ kind: "item", id: "revoke", text: "Revoke on this desk…", danger: true, disabled: busy, onSelect: revoke },
						{ kind: "item", id: "remove", text: `Remove from ${members?.space}…`, danger: true, onSelect: remove },
					]} />
				) : revoke ? (
					<TextKey danger disabled={busy} onClick={revoke}>Revoke</TextKey>
				) : remove && (
					<TextKey danger label={`Remove ${name} from ${members?.space}`} onClick={remove}>Remove…</TextKey>
				)}
			</Row>
		);
	};
	if (rows.length === 0 && !status && !remote.problem) return null;
	if (!wire) return rows.length === 0 ? null : <Group title="Phones" count={rows.length}>{rows.map((row) => phoneRow(row))}</Group>;

	const turnOn = () => run("Couldn't change remote access", async () => {
		setStatus(await wire.command("remote.configure", { enabled: true, host: status?.host ?? "all" }));
	});
	const expiresAt = pairing ? Number(pairing.expiresAt) : 0;
	const expired = pairing !== null && expiresAt <= clock;
	const beginPairing = (one = single) => run("Couldn't link a phone", async () => {
		// A replacement invalidates the displayed invitation, even while its reply is pending.
		clearPhone();
		const plan = planFor(one);
		const current = startPhone(wire, plan);
		phone.current = current;
		setOpening(true);
		try {
			const next = await current.issue();
			if (!next || !mounted.current || phone.current !== current) return;
			setIssued(next);
		} catch (error) {
			void current.cancel();
			if (!plan) throw error;
			const reason = SPACE_REFUSALS.find((text) => error instanceof Error && error.message === text);
			throw new Error(reason ?? "This computer couldn’t create a Space code. Try again.");
		} finally {
			if (mounted.current) setOpening(false);
		}
		setClock(Date.now());
		setCopied(false);
	});
	const showing = pairing !== null && !expired && !linked;
	const scopePlan = showing ? issued?.plan : planFor(single);
	const on = status?.enabled === true;
	/** Choosing what the code links to asks for a new code: the one showing was for the other choice. */
	const linkTo = (one: boolean) => {
		setSingle(one);
		void beginPairing(one);
	};

	return (
		<section aria-label="Mobile pairing">
			<Group
				title="Phones"
				count={rows.length}
				action={
					on && space && showing ? (
						<TextKey disabled={busy} onClick={clearPhone}>Cancel</TextKey>
					) : on ? (
						<TextKey disabled={busy} onClick={() => void beginPairing()}>
							Link a phone
						</TextKey>
					) : undefined
				}
			>
				{status && !on && (
					<Row title="Remote access is off" detail="Phones can't reach this desk">
						<TextKey disabled={busy} onClick={() => void turnOn()}>Turn on</TextKey>
					</Row>
				)}
				{on && (showing || opening) && (
					<section className="set-callout" aria-label="Pairing code">
						<div className="set-pairing">
							{pairing && showing && <img className="set-qr" src={`data:image/svg+xml,${encodeURIComponent(pairing.qrSvg)}`} alt="Pairing QR code" />}
							{pairing && showing ? (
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
							) : (
								<div className="set-pairing-words">
									<p className="set-row-detail">Preparing the code…</p>
								</div>
							)}
						</div>
						{space && (
							<>
								<Row title="Link to" detail={single ? "One desk" : "One scan"}>
									<Picker updown label="Phone access" value={single ? "single" : "space"} disabled={busy}
										choices={[{ id: "space", name: `Space · ${space.name}` }, { id: "single", name: "This desk only" }]}
										placeholder="Space" onChange={(id) => linkTo(id === "single")} />
								</Row>
								{scopePlan && members
									? <Footnote>Your phone gets owner access to every desk in {members.space}, including desks added later.</Footnote>
									: <Footnote>Owner access: {[ComputerWord(), ...(scopePlan?.peers.map((desk) => desk.name) ?? [])].join(", ")}</Footnote>}
								{!single && <Footnote>{OWNER_NOTICE}</Footnote>}
								{scopePlan && !members && <Footnote>On reconnect, your phone automatically gets owner access to new desks this computer owns in the Space.</Footnote>}
								{scopePlan && !members && scopePlan.skipped.length > 0 && <Footnote>Not included yet: {scopePlan.skipped.join(", ")}</Footnote>}
							</>
						)}
					</section>
				)}
				{linked && <Footnote tone="accent">Phone linked{issued?.plan?.peers.length ? " · Check the other desks on your phone" : ""}</Footnote>}
				{expired && !linked && <Footnote>Code expired</Footnote>}
				{on && rows.length === 0 && !pairing && !space && <EmptyRow>No phones yet</EmptyRow>}
				{rows.map((row) => phoneRow(row))}
				{remote.problem && <Refusal {...remote.problem} />}
			</Group>
		</section>
	);
}

/**
 * The desktops paired to open this desk, as rows folded at the foot of the
 * desks: they are desks the person already sees above, here only so each
 * one's access to this desk can be taken away.
 */
export function PairedDesktops({ remote }: { remote: RemoteAccess }) {
	const { wire, status, setStatus, busy, run } = remote;
	const [open, setOpen] = useState(false);
	const [revoking, setRevoking] = useState<string | null>(null);
	const desktops = (status?.devices ?? []).filter((device) => device.kind === "desktop");
	if (!wire || desktops.length === 0) return null;
	return (
		<>
			<Row title="Paired desktops" detail="Desktops that can open this desk">
				<Value mono>{desktops.length}</Value>
				<TextKey label={`${open ? "Hide" : "Show"} paired desktops`} expanded={open} onClick={() => setOpen(!open)}>
					{open ? "Hide" : "Show"}
				</TextKey>
			</Row>
			{open && desktops.map((device) =>
				revoking === device.id ? (
					<ConfirmRow
						key={device.id}
						question={`Revoke ${device.name}?`}
						detail="It can't reach this desk"
						act="Revoke"
						busy={busy}
						holdCancel={false}
						onCancel={() => setRevoking(null)}
						onAct={() => {
							setRevoking(null);
							void run("Couldn't revoke the desktop", async () => { setStatus(await wire.command("remote.revoke", { deviceId: device.id })); });
						}}
					/>
				) : (
					<Row key={device.id} title={device.name} detail={<>Paired <span className="set-mono">{shortDate(Number(device.pairedAt))}</span></>}>
						<TextKey danger disabled={busy} onClick={() => setRevoking(device.id)}>
							Revoke
						</TextKey>
					</Row>
				),
			)}
		</>
	);
}
