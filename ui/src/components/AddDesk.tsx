import { OWNER_NOTICE } from "./WorkConsent";
import { type RefObject, useState } from "react";
import { linkDeskWith } from "../deskLinks";
import { LOCAL_DESK, useDesks, wireFor } from "../desks";
import type { FoundDesk, FoundInvitation } from "../generated/contract";
import { pairDeskByLink, pairDeskOverSsh } from "../native";
import { useSpaceMembers } from "../spaces";
import { Refusal, type Refused } from "../ui/Refusal";
import { DeskInvitations } from "./DeskInvitations";
import { useRemoteAccess } from "./remoteAccess";
import { DiscoveredGroup, foundRefusal, useDiscovered, useFoundLink } from "./DiscoveredDesks";
import { RelayFallback, unreachable } from "./RelayFallback";
import { keepPairedRelay, SPACE_JOIN_NOTICE, spacedCode } from "./ConnectionSection";
import { Group } from "./settings/Group";
import { type Back, SettingsPage } from "./settings/Page";
import { FormFoot, FormRow, Footnote, Glyph, OpenRow, PrimaryButton, Row, TextKey } from "./settings/Rows";

type Method = "link" | "ssh" | null;
type Target = { deskId: string; name: string };
type Confirmation = { code: string; deskId?: string; found?: FoundInvitation };

/**
 * Both kinds of invitation share one field. Read just enough of PairingPayload.link()
 * to name the action before the person presses it. The core checks the original link
 * and its kind; never retry a refused claim as another kind.
 */
function teammatesOnly(link: string): boolean {
	if (!link.startsWith("hotline://pair")) return false;
	try {
		const encoded = new URL(link).searchParams.get("p");
		if (!encoded || encoded.length > 16384) return false;
		const payload = atob(encoded.replaceAll("-", "+").replaceAll("_", "/"));
		return JSON.parse(payload)?.kind === "desk";
	} catch {
		// Leave unreadable invitations to the shell for its usual damaged-link error.
		return false;
	}
}

/**
 * Pair for direct access. Only a teammate invitation or a nearby desk makes a link instead.
 * In a Space with a member list (spaces.ts) pairing is the first half of adding the desk to
 * the Space, and Desks asks the second: a link alone adds nobody, and the page says so.
 */
export function AddDesk({ back, scope, onOpen, finish, onLinked, showOnce }: { back: Back; showOnce?: RefObject<boolean>; onLinked?(): void; scope?: string | undefined; onOpen(deskId: string): void; finish?: Target | undefined }) {
	const [method, setMethod] = useState<Method>(finish ? "link" : null);
	const [link, setLink] = useState("");
	const [target, setTarget] = useState("");
	const [busy, setBusy] = useState(false);
	const [refusal, setRefusal] = useState<string | null>(null);
	const [addedRelay, setAddedRelay] = useState<string | null>(null);
	const [code, setCode] = useState<Confirmation | null>(null);
	const [foundRefused, setFoundRefused] = useState<Refused | null>(null);
	const space = useSpaceMembers()?.space.name;
	const linkOnly = space ? `This links teammates only. To add the desk to ${space}, choose Add to ${space} in Space.` : "This links teammates only. For direct access, add it in Space.";

	// The local desk owns discovery, even when the selected teammate lives elsewhere.
	const local = useDesks().some((desk) => desk.id === LOCAL_DESK) ? wireFor(LOCAL_DESK) : null;
	const remote = useRemoteAccess(local !== null);
	const viaLink = method !== "ssh";
	const nearby = !onLinked && !finish && !method && !code;
	const discovered = useDiscovered(nearby ? local : null);
	const foundLink = useFoundLink(local, code?.found ?? null);
	const codeProblem = refusal ?? foundLink.problem;
	const invitation = link.trim();
	const linking = viaLink && teammatesOnly(invitation);
	const ready = viaLink ? invitation.startsWith("hotline://pair") && !(finish && linking) : sshTarget(target.trim());
	const disabled = busy || (code ? !!code.found && !foundLink.taken : !ready);

	const clearFeedback = () => {
		setRefusal(null);
		setFoundRefused(null);
		setAddedRelay(null);
	};

	const linkFound = async (desk: FoundDesk) => {
		if (!nearby || !local || busy) return;
		setBusy(true);
		clearFeedback();
		try {
			const invited = await local.command("desks.link_found", { desk });
			setLink("");
			if (!invited.claimId || invited.key !== desk.key) throw new Error("Couldn't verify that desk");
			setCode({ code: invited.code, found: invited });
		} catch (error) {
			setFoundRefused(foundRefusal(desk.name, error));
		} finally {
			setBusy(false);
		}
	};

	const settleFound = async (yes: boolean) => {
		setBusy(true);
		setRefusal(null);
		try {
			await foundLink.settle(yes);
			if (yes) back.onBack();
			else { setCode(null); setBusy(false); }
		} catch (error) {
			setRefusal(error instanceof Error ? error.message : String(error));
			setBusy(false);
		}
	};

	const connect = async () => {
		setBusy(true);
		clearFeedback();
		try {
			if (linking) {
				const invited = await linkDeskWith(invitation);
				setLink("");
				setCode({ code: invited.code });
				return;
			}
			const paired = viaLink ? await pairDeskByLink(invitation, finish?.deskId) : await pairDeskOverSsh(target.trim(), finish?.deskId);
			const deskId = paired.deskId;
			// Over SSH the code is typed into the server for the person.
			if (viaLink && paired.code !== undefined) {
				setLink("");
				setCode({ code: paired.code, deskId });
				return;
			}
			const kept = await keepPairedRelay(deskId);
			if (kept.relay === undefined) {
				onOpen(deskId);
				return;
			}
			setLink("");
			setTarget("");
			setAddedRelay(
				kept.status?.relay?.deskId === deskId
					? `Added ${kept.relay.name} as a relay. Desks and phones can try it after a direct connection fails.`
					: `Added ${kept.relay.name} as a relay. Choose it under Settings › Space › Advanced.`,
			);
		} catch (error) {
			setRefusal(error instanceof Error ? error.message : String(error));
		} finally {
			setBusy(false);
		}
	};

	const submit = () => {
		if (disabled) return;
		if (!code) void connect();
		else if (code.found) void settleFound(true);
		else if (code.deskId !== undefined) onOpen(code.deskId);
		else if (onLinked) onLinked();
		else back.onBack();
	};

	return (
		<SettingsPage title={finish ? (space ? `Add ${finish.name} to ${space}` : `Add ${finish.name}`) : onLinked ? "Join a Space" : "Add a computer or server"} back={back} scope={scope} meta={space && !finish ? `Joins ${space} · Your phone picks it up automatically` : undefined}>
			{nearby && <DiscoveredGroup rows={discovered} busy={busy} said={foundRefused && <Refusal {...foundRefused} />} onChoose={(desk) => void linkFound(desk)} />}
			{code?.found && <Group title="Nearby on Wi-Fi">
				<Row title={code.found.name} tag="Desktop" glyph={<Glyph state="on" />} detail="Ready to join · On this network">
					<TextKey disabled>Waiting…</TextKey>
				</Row>
				<form className="set-callout" onSubmit={(event) => { event.preventDefault(); submit(); }}>
					<Row title={<span className="set-code selectable" data-spent={foundLink.taken || undefined}>{spacedCode(code.code)}</span>}
						detail={foundLink.taken ? `${code.found.name} took the code` : `Type it on ${code.found.name}`}>
						<TextKey disabled={busy} onClick={() => void settleFound(false)}>Cancel</TextKey>
						<PrimaryButton type="submit" disabled={disabled}>Confirm</PrimaryButton>
					</Row>
					<Footnote>Confirm only your own computer. Both computers get full access to each other and the Space.</Footnote>
					{codeProblem && <Refusal message={codeProblem} />}
				</form>
			</Group>}
			{(!code || code.found) && !method && <div className="space-add-options" inert={!!code?.found}>
				<DeskInvitations key={code?.found?.claimId ?? "invite"} remote={remote} nearby={!!onLinked} showOnce={showOnce} />
				<Group title={onLinked ? "On another network" : undefined}>
					<Row title="Already have an invite link?" detail="Paste it here to connect the two computers.">
						<TextKey onClick={() => setMethod("link")}>Paste link</TextKey>
					</Row>
				</Group>
				{!onLinked && <Group title="Always-on server">
					<OpenRow title="Connect a Linux or cloud server" detail="Pair over SSH or paste a server link" onOpen={() => setMethod("ssh")} />
				</Group>}
			</div>}
			{!code?.found && (code || method) &&
			<form onSubmit={(event) => { event.preventDefault(); submit(); }}>
				{code ? (
					<Group title="Code">
						<Row title={<span className="set-code selectable">{spacedCode(code.code)}</span>} detail="Confirm on the other desk" />
						{code.deskId === undefined && (space ? <Footnote>{linkOnly}</Footnote> : (
							<Footnote>{SPACE_JOIN_NOTICE}</Footnote>
						))}
						{codeProblem && <Refusal message={codeProblem} />}
					</Group>
				) : (
					<Group label="How to connect">
						{!onLinked && <Row title={viaLink ? "Invitation" : "Pair over SSH"}>
							<TextKey disabled={busy} onClick={() => { setMethod(viaLink ? "ssh" : "link"); clearFeedback(); }}>{viaLink ? "Pair over SSH" : "Paste link"}</TextKey>
						</Row>}
						{viaLink ? (
							<FormRow wide label="Paste an invitation" htmlFor="desk-link">
								<input id="desk-link" className="field font-mono text-sm" placeholder="hotline://pair?p=…" value={link} spellCheck={false} autoComplete="off" disabled={busy}
									onChange={(event) => { setLink(event.target.value); clearFeedback(); }} />
								{linking && !finish ? (
									<span className="set-hint">{linkOnly}</span>
								) : (
									<>
										<span className="set-hint selectable">On {finish?.name ?? "the other desk"}: Settings › Space › + Add › Copy invite</span>
										<span className="set-hint selectable">On a server: <span className="set-mono">hotline pair --desktop --link</span></span>
									</>
								)}
							</FormRow>
						) : (
							<FormRow wide label="Server" htmlFor="desk-ssh">
								<input id="desk-ssh" className="field font-mono text-sm" placeholder="you@server.example" value={target} spellCheck={false} autoComplete="off" disabled={busy}
									onChange={(event) => { setTarget(event.target.value); clearFeedback(); }} />
								<span className="set-hint">Needs passwordless SSH access</span>
							</FormRow>
						)}
						{linking && (finish ? <Refusal message={space ? `Use a desktop invitation from ${finish.name} to add it to ${space}.` : `Use a desktop invitation from ${finish.name} for direct access.`} /> : !space && <Footnote>{SPACE_JOIN_NOTICE}</Footnote>)}
						{viaLink && !linking && <Footnote>{OWNER_NOTICE}</Footnote>}
						{addedRelay && <Footnote tone="accent">{addedRelay}</Footnote>}
						{refusal && <Refusal message={refusal} />}
						{viaLink && !linking && unreachable(refusal ?? undefined) && (
							<Footnote>On the other desk, choose a relay in Settings › Space › Advanced, then make a new desktop invitation there.</Footnote>
						)}
					</Group>
				)}
				<FormFoot note={!code && viaLink && "Works once, for two minutes"}>
					{!code && <TextKey disabled={busy} onClick={finish ? back.onBack : () => { setMethod(null); clearFeedback(); }}>Cancel</TextKey>}
					<PrimaryButton type="submit" disabled={disabled}>
						{code ? "Done" : linking && !finish ? (busy ? "Linking…" : "Link teammates only") : busy ? "Pairing…" : "Pair"}
					</PrimaryButton>
				</FormFoot>
			</form>}
			{!code && ((linking && unreachable(refusal ?? undefined)) || unreachable(foundRefused?.detail)) && <RelayFallback inviting />}
		</SettingsPage>
	);
}

/**
 * What the shell will run ssh against: user@host or a host from the SSH
 * config, never empty, never with whitespace, and never starting with "-",
 * which ssh would read as an option (the same rule as desks.rs).
 */
export function sshTarget(target: string): boolean {
	return target !== "" && !target.startsWith("-") && !/\s/.test(target);
}
