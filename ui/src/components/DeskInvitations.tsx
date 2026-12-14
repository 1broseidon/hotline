import { useEffect, useRef, useState } from "react";
import { useDesks, wireFor } from "../desks";
import type { PairingClaim, SealedPairing } from "../generated/contract";
import { writeClipboard } from "../native";
import { cancelPairing } from "../phonePairing";
import { refreshSpaces } from "../spaces";
import { Refusal, refused, type Refused } from "../ui/Refusal";
import type { Wire } from "../wire";
import { SPACE_JOIN_NOTICE, spacedCode } from "./ConnectionSection";
import { Group } from "./settings/Group";
import { Footnote, Glyph, PrimaryButton, Row, TextKey } from "./settings/Rows";

type Invite = { pairing: SealedPairing; kind: "desktop" | "desk" };

/** Always this computer's listener, even while the person is talking to a teammate elsewhere. */
export function DeskInvitations() {
	const local = useDesks().find((desk) => desk.kind === "local");
	const wire = local && wireFor(local.id);
	const [allowed, setAllowed] = useState(false);
	const [enabled, setEnabled] = useState<boolean | null>(null);
	const [relayOnly, setRelayOnly] = useState(false);
	const [problem, setProblem] = useState<Refused | null>(null);
	// A seat paired before 0.53 keeps its existing links, but can't issue invitations.
	useEffect(() => wire?.onConnection(() => setAllowed(wire.can("deskInvitations"))), [wire]);
	useEffect(() => {
		if (!wire || !allowed) return;
		let active = true;
		let reading = false;
		const refresh = async () => {
			if (reading) return;
			reading = true;
			try {
				const status = await wire.command("remote.status", {});
				if (!active) return;
				setEnabled(status.enabled);
				setRelayOnly(status.relay?.linksRelayOnly === true);
				setProblem(status.enabled && status.error ? { message: "Check Remote access", detail: status.error } : null);
			} catch (e) {
				if (active) setProblem(refused("Couldn't read remote access", e));
			} finally { reading = false; }
		};
		void refresh();
		const timer = setInterval(() => void refresh(), 2000);
		return () => { active = false; clearInterval(timer); };
	}, [allowed, wire]);
	if (!wire || !allowed || (enabled === null && !problem)) return null;
	return (
		<Group title="Invite from this desk">
			{problem ? <Refusal {...problem} /> : !enabled ? (
				<Footnote>Turn on Remote access in Settings › Connection to invite another computer.</Footnote>
			) : <InviteActions wire={wire} relayOnly={relayOnly} />}
		</Group>
	);
}

/** One invitation at a time. Losing the listener or leaving Desks closes any unanswered claim. */
function InviteActions({ wire, relayOnly }: { wire: Wire; relayOnly: boolean }) {
	const [invite, setInvite] = useState<Invite | null>(null);
	const [claim, setClaim] = useState<PairingClaim | null>(null);
	const [seconds, setSeconds] = useState(0);
	const [copied, setCopied] = useState(false);
	const [busy, setBusy] = useState(false);
	const [error, setError] = useState<Refused | null>(null);
	const [answered, setAnswered] = useState<string | null>(null);
	const pending = useRef(false);
	const mounted = useRef(false);
	const invitationId = useRef<string | null>(null);
	useEffect(() => {
		mounted.current = true;
		return () => {
			mounted.current = false;
			if (invitationId.current) void cancelPairing(wire, invitationId.current);
		};
	}, [wire]);
	useEffect(() => {
		if (!invite) return;
		const { id, expiresAt } = invite.pairing;
		let active = true;
		let polling = false;
		const poll = async () => {
			const left = Math.ceil((expiresAt - Date.now()) / 1000);
			if (left <= 0) {
				clearInterval(timer);
				invitationId.current = null;
				void cancelPairing(wire, id);
				setInvite(null);
				setError({ message: "Invitation expired" });
				return;
			}
			setSeconds(left);
			if (polling) return;
			polling = true;
			try {
				const result = await wire.command("remote.pairing", { id, cancel: false });
				if (!active || invitationId.current !== id || !result || !("kind" in result) || "pairedAt" in result) return;
				clearInterval(timer);
				setError(null);
				setClaim(result);
			} catch (e) {
				if (active && invitationId.current === id) setError(refused("Couldn't check the invitation", e));
			} finally { polling = false; }
		};
		const timer = setInterval(() => void poll(), 2000);
		return () => { active = false; clearInterval(timer); };
	}, [invite, wire]);

	const run = async (message: string, action: () => Promise<void>) => {
		if (pending.current) return;
		pending.current = true;
		setBusy(true);
		setError(null);
		setAnswered(null);
		try {
			await action();
		} catch (e) {
			setError(refused(message, e));
		} finally {
			pending.current = false;
			setBusy(false);
		}
	};
	const begin = (kind: Invite["kind"]) => run("Couldn't create the invitation", async () => {
		const pairing = await wire.command("remote.pairing", kind === "desk" ? { kind, cancel: false } : { kind, role: "owner", cancel: false });
		if (!pairing || !("link" in pairing)) throw new Error("No invitation returned");
		if (!mounted.current) {
			void cancelPairing(wire, pairing.id);
			return;
		}
		invitationId.current = pairing.id;
		setInvite({ pairing, kind });
		setSeconds(Math.ceil((pairing.expiresAt - Date.now()) / 1000));
		setCopied(false);
	});
	const answer = (yes: boolean, code?: string) => run("Couldn't answer", async () => {
		if (!invite || !claim) return;
		const id = invite.pairing.id;
		try {
			await wire.command("remote.confirm", code === undefined ? { id, yes } : { id, yes, code });
			invitationId.current = null;
			if (!yes) setAnswered("Nothing was added");
			else if (invite.kind === "desktop") setAnswered("Desktop paired · Owner access granted");
			else {
				setAnswered(claim.found ? "Teammate link approved · Finish on the other desk" : "Teammate link approved");
				refreshSpaces();
			}
		} catch (e) {
			// A wrong code spends the claim on the first try (remote/found.rs).
			void cancelPairing(wire, id);
			invitationId.current = null;
			if (code === undefined || !(e instanceof Error) || !e.message.startsWith("That code doesn't match")) throw e;
			setError({ message: "Wrong code. Nothing linked" });
		} finally {
			setClaim(null);
			setInvite(null);
		}
	});
	return (
		<>
			{error && <Refusal {...error} />}
			{answered && <Footnote tone="accent">{answered}</Footnote>}
			{!invite ? (
				<>
					<Row title="Owner access" detail="Use this desk remotely">
						<TextKey disabled={busy} onClick={() => void begin("desktop")}>Pair a desktop</TextKey>
					</Row>
					<Row title="Teammate messages" detail="No owner access" tip={relayOnly ? "By link · no owner access" : "Nearby or by link · no owner access"}>
						<TextKey disabled={busy} onClick={() => void begin("desk")}>Link teammates only</TextKey>
					</Row>
				</>
			) : (
				<>
					{claim ? <ClaimRow claim={claim} busy={busy} answer={answer} /> : (
						<Row title={invite.kind === "desktop" || relayOnly ? "Paste on the other computer" : "Choose this desk nearby or paste the link"} detail={<>Expires in <span className="set-mono">{seconds}s</span></>}>
							<TextKey disabled={busy} onClick={() => {
								void cancelPairing(wire, invite.pairing.id);
								invitationId.current = null;
								setInvite(null);
								setError(null);
							}}>Cancel</TextKey>
							<TextKey disabled={busy} onClick={() => void run("Couldn't copy the link", async () => {
								try { await writeClipboard(invite.pairing.link); }
								catch { throw new Error("Check clipboard access and try again."); }
								setCopied(true);
							})}>{copied ? "Copied" : "Copy link"}</TextKey>
						</Row>
					)}
					<Footnote>{invite.kind === "desk" ? SPACE_JOIN_NOTICE : "Confirming gives the other computer owner access to this desk."}</Footnote>
				</>
			)}
		</>
	);
}

/** A nearby claim never exposes the code here. Type the six digits the other desk shows. */
function ClaimRow({ claim, busy, answer }: { claim: PairingClaim; busy: boolean; answer(yes: boolean, code?: string): void }) {
	const [digits, setDigits] = useState("");
	const found = claim.found === true;
	const ready = found ? digits.length === 6 : claim.code !== undefined;
	const confirm = () => { if (ready && !busy) answer(true, found ? digits : undefined); };
	return (
		<Row glyph={<Glyph state="warn" />} title={`${claim.name} wants to ${claim.kind === "desk" ? "link" : "pair"}`}
			detail={found ? "Type its code here" : <>Same code there? <span className="set-mono">{spacedCode(claim.code ?? "")}</span></>}
			htmlFor={found ? "found-code" : undefined}>
			<span className={found ? "set-found" : "contents"}>
				{found && <input id="found-code" className="field set-found-code" inputMode="numeric" autoComplete="one-time-code"
					spellCheck={false} placeholder="000 000" maxLength={7} disabled={busy}
					value={digits.length > 3 ? `${digits.slice(0, 3)} ${digits.slice(3)}` : digits}
					onChange={(event) => setDigits(event.target.value.replace(/[^0-9]/g, "").slice(0, 6))}
					onKeyDown={(event) => { if (event.key === "Enter") confirm(); }} />}
				<TextKey disabled={busy} onClick={() => answer(false)}>Deny</TextKey>
				<PrimaryButton disabled={busy || !ready} onClick={confirm}>Confirm</PrimaryButton>
			</span>
		</Row>
	);
}
