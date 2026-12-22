import { type ReactNode, useEffect, useRef, useState } from "react";
import { bringPhones } from "../coming";
import type { RemoteDevice, SpaceDevice, SpacePhoneComing } from "../generated/contract";
import { writeClipboard } from "../native";
import { type PhoneCode, startPhone } from "../phonePairing";
import type { Space } from "../spaces";
import { HoldButton } from "../ui/HoldButton";
import { Refusal } from "../ui/Refusal";
import type { RemoteAccess } from "./remoteAccess";
import { shortDate } from "./settings/format";
import { Group } from "./settings/Group";
import { SettingsPage } from "./settings/Page";
import { ConfirmRow, DeviceMark, EmptyRow, Footnote, OpenRow, Row, TextKey, Value } from "./settings/Rows";

// Match whole, fixed host messages only. A refusal can quote a private invitation URL.
const SPACE_REFUSALS = [
	"Check the desks in this Space and start pairing again.",
	"The Space changed. Start pairing again.",
	"Too many addresses for one scan.",
	"Enable remote access first.",
];

/** The Space's side of the phones: who its member list names, and the one way a phone leaves it. */
export type SpacePhones = {
	/** The Space's name. */
	space: string;
	phones: readonly SpaceDevice[];
	/** The removal being asked in this phone's place, when it is the one being asked. */
	asking(phone: SpaceDevice): ReactNode;
	/** Asks, in the phone's place: the keyboard's way to remove it. */
	onRemove(phone: SpaceDevice): void;
	/** Removes it now: the way out held to the end. */
	remove(phone: SpaceDevice): void;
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

/** A phone row's key: the pairing's, or the member's. */
function phoneKey({ paired, member }: PhoneRow): string {
	return paired ? JSON.stringify(["paired", paired.id, paired.publicKey]) : `member:${member?.key}`;
}

/**
 * Whether a pairing is a desktop's. One made before 0.53 does not say what it
 * is for, but the desktop app of then named itself, as no phone did.
 */
function isDesktop({ kind, name }: RemoteDevice): boolean {
	return kind === "desktop" || (kind === undefined && (name === "Hotline desktop" || name.startsWith("Hotline on ")));
}

/** The phones as the page lists them: each once, the ones paired with this desk first. */
export function phoneRows(devices: readonly RemoteDevice[], inSpace: readonly SpaceDevice[]): PhoneRow[] {
	const paired = devices.filter((device) => !isDesktop(device)).sort((a, b) => Number(!b.publicKey) - Number(!a.publicKey));
	return [
		...paired.map((device) => ({ paired: device, member: inSpace.find((member) => samePhone(device, member)) })),
		...inSpace.filter((member) => !paired.some((device) => samePhone(device, member))).map((member) => ({ member })),
	];
}

/**
 * Every phone, once: the ones paired with this desk and the ones in the
 * Space, a phone that is both on one row. At rest the group is only phones.
 * Adding a phone in a Space always creates a single Space QR. Adding enables
 * connections if necessary. A code
 * that is showing when remote access goes off is cancelled at once.
 */
export function Phones({ remote, space, members, onOpen }: { remote: RemoteAccess; space?: Space | undefined; members?: SpacePhones | undefined; onOpen(key: string): void }) {
	const { wire, status, setStatus, busy, run, clock, setClock, revision, pending } = remote;
	const phone = useRef<ReturnType<typeof startPhone> | null>(null);
	const [issued, setIssued] = useState<PhoneCode | null>(null);
	const pairing = issued?.code ?? null;
	const [copied, setCopied] = useState(false);
	const [linked, setLinked] = useState(false);
	/** A code is being asked for: its place is held open while the desk prepares it. */
	const [opening, setOpening] = useState(false);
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
	/* A phone's name and the way to its page, where it is taken away. Whether
	   its app is open this minute is nothing to act on, so no row says it; only
	   a phone that must be linked again has a state. */
	const phoneRow = (row: PhoneRow): ReactNode => {
		const { paired: device, member } = row;
		const name = device?.name ?? member?.name ?? "";
		const stale = device !== undefined && !device.publicKey;
		return (
			<OpenRow
				key={phoneKey(row)}
				glyph={<DeviceMark kind="phone" state={stale ? "warn" : undefined} label={stale ? "Needs re-pair" : undefined} />}
				title={name}
				label={`Settings for ${name}`}
				detail={stale ? "Needs re-pair · link it again" : undefined}
				tone={stale ? "warn" : undefined}
				onOpen={() => onOpen(phoneKey(row))}
			/>
		);
	};
	if (rows.length === 0 && !status && !remote.problem) return null;
	if (!wire) return rows.length === 0 ? null : <Group title="Phones">{rows.map((row) => phoneRow(row))}</Group>;

	const expiresAt = pairing ? Number(pairing.expiresAt) : 0;
	const expired = pairing !== null && expiresAt <= clock;
	const beginPairing = () => run("Couldn't link a phone", async () => {
		// A replacement invalidates the displayed invitation, even while its reply is pending.
		clearPhone();
		if (!status) return;
		if (!status.enabled) {
			const next = await wire.command("remote.configure", { enabled: true, host: status.host });
			if (!mounted.current) return;
			setStatus(next);
			if (!next.enabled || next.error) throw new Error(next.error ?? "Couldn’t enable connections.");
		}
		const spaceId = space?.id;
		const current = startPhone(wire, spaceId);
		phone.current = current;
		setOpening(true);
		try {
			const next = await current.issue();
			if (!next || !mounted.current || phone.current !== current) return;
			setIssued(next);
		} catch (error) {
			void current.cancel();
			if (!spaceId) throw error;
			const reason = SPACE_REFUSALS.find((text) => error instanceof Error && error.message === text);
			throw new Error(reason ?? "This computer couldn’t create a Space code. Try again.");
		} finally {
			if (mounted.current) setOpening(false);
		}
		setClock(Date.now());
		setCopied(false);
	});
	const seconds = Math.max(0, Math.ceil((expiresAt - clock) / 1000));
	const showing = pairing !== null && !expired && !linked;
	const on = status?.enabled === true;

	return (
		<section aria-label="Mobile pairing">
			<Group
				title="Phones"
				action={
					space && showing ? (
						<TextKey disabled={busy} onClick={clearPhone}>Cancel</TextKey>
					) : status ? (
						<TextKey disabled={busy} onClick={() => void beginPairing()}>
							Add phone
						</TextKey>
					) : undefined
				}
			>
				{on && (showing || opening) && (
					<section className="set-callout" aria-label="Pairing code">
						<div className="set-pairing">
							{pairing && showing && <img className="set-qr" src={`data:image/svg+xml,${encodeURIComponent(pairing.qrSvg)}`} alt="Pairing QR code" />}
							{pairing && showing ? (
								<div className="set-pairing-words">
									<p className="set-row-title">Scan with Hotline on your phone</p>
									{space && <p className="set-row-detail">Connects to all desks and servers in <strong>{space.name}</strong> automatically.</p>}
									<p className="set-row-detail">
										Expires in <span className="set-mono">{Math.floor(seconds / 60)}:{String(seconds % 60).padStart(2, "0")}</span>
									</p>
									<TextKey disabled={busy} onClick={() => void run("Couldn't copy the link", async () => {
										try { await writeClipboard(issued?.spaceId ? pairing.url : pairing.link); }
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
					</section>
				)}
				{linked && <Footnote tone="accent">Phone linked</Footnote>}
				{expired && !linked && <Footnote>Code expired</Footnote>}
				{rows.length === 0 && !pairing && !opening && <EmptyRow>No phones yet</EmptyRow>}
				{rows.map((row) => phoneRow(row))}
				{remote.problem && <Refusal {...remote.problem} />}
			</Group>
		</section>
	);
}

/**
 * A phone's own page: when it was added and what it opens, and the one
 * way it leaves, as its own last group. A phone in the Space leaves the
 * Space; one paired only with this desk stops reaching it, and can be added
 * to the Space here with nothing to scan. When it is gone the page goes back
 * to the list.
 */
export function PhoneDetail({ id, remote, space, joinable, members, back, onBack }: { id: string; remote: RemoteAccess; space?: Space | undefined; joinable: readonly SpacePhoneComing[]; members?: SpacePhones | undefined; back: string; onBack(): void }) {
	const { wire, status, setStatus, busy, run } = remote;
	const [revoking, setRevoking] = useState(false);
	const row = phoneRows(status?.devices ?? [], members?.phones ?? []).find((one) => phoneKey(one) === id);
	const gone = row === undefined && status !== null;
	useEffect(() => {
		if (gone) onBack();
	}, [gone, onBack]);
	if (row === undefined) return null;
	const { paired: device, member } = row;
	const name = device?.name ?? member?.name ?? "";
	const removal = member && members?.asking(member);
	const joins = member || !space ? undefined : joinable.find((one) => one.id === device?.id);
	/** Every phone that waits to join, once this one's key is pressed: the desk takes them as one choice. */
	const waiting = joinable.filter((one) => (one === joins ? !one.coming : one.coming)).map((one) => one.id);
	const revoke = (one: RemoteDevice) =>
		void run("Couldn't revoke the phone", async () => {
			if (!wire) return;
			setStatus(await wire.command("remote.revoke", { deviceId: one.id }));
		});
	return (
		<SettingsPage title={name} back={{ label: back, onBack }}
			meta="Phone">
			<Group label="About this phone">
				{device && <Row title="Added"><Value>{shortDate(Number(device.pairedAt))}</Value></Row>}
				{device && !device.publicKey && <Row title="Needs re-pair" detail="Link it again" tone="warn" />}
				<Row title="Can open"><Value>{member && members ? `Every desk in ${members.space}` : "This desk"}</Value></Row>
				{space && joins && (joins.coming || space.deskIds.length > 1) && (
					<Row title={`Add to ${space.name}`} detail={joins.coming ? "Joins once another desk is in it" : joins.sure ? "It opens every desk there. Nothing to scan" : "Only if it’s a phone. It opens every desk there"}>
						<TextKey disabled={busy} label={`${joins.coming ? "Don’t add" : "Add"} ${name} to ${space.name}`} onClick={() => void run("Couldn't change that", () => bringPhones(space.id, waiting))}>{joins.coming ? "Don’t add" : "Add"}</TextKey>
					</Row>
				)}
			</Group>
			{remote.problem && <Refusal {...remote.problem} />}
			<Group removal label={`Remove ${name}`}>
				{removal ? removal : device && !member && revoking ? (
					<ConfirmRow
						question={`Remove ${device.name}?`}
						detail="It can't reach this desk"
						act="Remove"
						busy={busy}
						holdCancel={false}
						onCancel={() => setRevoking(false)}
						onAct={() => {
							setRevoking(false);
							revoke(device);
						}}
					/>
				) : (
					<Row title={`Remove ${name}`} detail={member && members ? `It can no longer open any desk in ${members.space}.` : "It can no longer reach this desk."} whole>
						{member && members ? (
							<HoldButton done="Removed" label={`Remove ${name} from ${members.space}`} onHeld={() => members.remove(member)} onAsk={() => members.onRemove(member)}>
								Remove
							</HoldButton>
						) : (
							<HoldButton done="Removed" disabled={busy || !device} onHeld={() => device && revoke(device)} onAsk={() => setRevoking(true)}>
								Remove
							</HoldButton>
						)}
					</Row>
				)}
			</Group>
		</SettingsPage>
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
	const desktops = (status?.devices ?? []).filter(isDesktop);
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
						<HoldButton
							done="Revoked"
							disabled={busy}
							onHeld={() => void run("Couldn't revoke the desktop", async () => { setStatus(await wire.command("remote.revoke", { deviceId: device.id })); })}
							onAsk={() => setRevoking(device.id)}
						>
							Revoke
						</HoldButton>
					</Row>
				),
			)}
		</>
	);
}
