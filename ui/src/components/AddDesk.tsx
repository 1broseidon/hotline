import { OWNER_NOTICE } from "./WorkConsent";
import { useState } from "react";
import { linkDeskWith } from "../deskLinks";
import { LOCAL_DESK, useDesks, wireFor } from "../desks";
import type { FoundDesk, FoundInvitation } from "../generated/contract";
import { pairDeskByLink, pairDeskOverSsh } from "../native";
import { useSpaceMembers } from "../spaces";
import { Refusal, type Refused } from "../ui/Refusal";
import { Segmented } from "../ui/Segmented";
import { DiscoveredGroup, foundRefusal, useDiscovered, useFoundLink } from "./DiscoveredDesks";
import { RelayFallback, unreachable } from "./RelayFallback";
import { keepPairedRelay, SPACE_JOIN_NOTICE, spacedCode } from "./ConnectionSection";
import { Group } from "./settings/Group";
import { type Back, SettingsPage } from "./settings/Page";
import { FormFoot, FormRow, Footnote, PrimaryButton, Row, TextKey } from "./settings/Rows";

const METHODS = [{ id: "link", name: "Invitation" }, { id: "ssh", name: "Pair over SSH" }] as const;
type Method = (typeof METHODS)[number]["id"];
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
export function AddDesk({ back, scope, onOpen, finish, onLinked }: { back: Back; onLinked?(): void; scope?: string | undefined; onOpen(deskId: string): void; finish?: Target | undefined }) {
	const [method, setMethod] = useState<Method>("link");
	const [link, setLink] = useState("");
	const [target, setTarget] = useState("");
	const [busy, setBusy] = useState(false);
	const [refusal, setRefusal] = useState<string | null>(null);
	const [addedRelay, setAddedRelay] = useState<string | null>(null);
	const [code, setCode] = useState<Confirmation | null>(null);
	const [foundRefused, setFoundRefused] = useState<Refused | null>(null);
	const space = useSpaceMembers()?.space.name;
	const linkOnly = space ? `This links teammates only. To add the desk to ${space}, choose Add to ${space} in Devices.` : "This links teammates only. For direct access, choose Finish setup in Devices.";

	// The local desk owns discovery, even when the selected teammate lives elsewhere.
	const local = useDesks().some((desk) => desk.id === LOCAL_DESK) ? wireFor(LOCAL_DESK) : null;
	const viaLink = method === "link";
	const nearby = !finish && viaLink && !code;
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
			if (yes && onLinked) onLinked();
			else back.onBack();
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
					: `Added ${kept.relay.name} as a relay. Choose it under Settings › Connection.`,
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
		<SettingsPage title={finish ? (space ? `Add ${finish.name} to ${space}` : `Finish setup for ${finish.name}`) : onLinked ? "Join a Space" : "Add a desk"} back={back} scope={scope}>
			<form onSubmit={(event) => { event.preventDefault(); submit(); }}>
				{code ? (
					<Group title="Code">
						<Row
							title={<span className="set-code selectable" data-spent={(code.found !== undefined && foundLink.taken) || undefined}>{spacedCode(code.code)}</span>}
							detail={!code.found ? "Confirm on the other desk" : foundLink.taken ? `${code.found.name} took the code` : `Type it on ${code.found.name}`}
						/>
						{code.deskId === undefined && (space ? <Footnote>{linkOnly}</Footnote> : <>
							<Footnote>{SPACE_JOIN_NOTICE}</Footnote>
							<Footnote>For direct access, choose Finish setup in Devices.</Footnote>
						</>)}
						{codeProblem && <Refusal message={codeProblem} />}
					</Group>
				) : (
					<Group label="How to connect">
						<Row title="Method">
							<Segmented label="Method" choices={METHODS} value={method} disabled={busy} onChange={(next) => { setMethod(next); clearFeedback(); }} />
						</Row>
						{viaLink ? (
							<FormRow wide label="Paste an invitation" htmlFor="desk-link">
								<input id="desk-link" className="field font-mono text-sm" placeholder="hotline://pair?p=…" value={link} spellCheck={false} autoComplete="off" disabled={busy}
									onChange={(event) => { setLink(event.target.value); clearFeedback(); }} />
								{linking && !finish ? (
									<span className="set-hint">{linkOnly}</span>
								) : (
									<>
										<span className="set-hint selectable">On {finish?.name ?? "the other desk"}: Settings › Devices › Pair a desktop</span>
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
							<Footnote>On the other desk, choose a relay in Settings › Connection, then make a new desktop invitation there.</Footnote>
						)}
					</Group>
				)}
				<FormFoot note={!code && viaLink && "Works once, for two minutes"}>
					{(!code || code.found) && <TextKey disabled={busy} onClick={code ? () => void settleFound(false) : back.onBack}>Cancel</TextKey>}
					<PrimaryButton type="submit" disabled={disabled}>
						{code ? "Done" : linking && !finish ? (busy ? "Linking…" : "Link teammates only") : busy ? "Pairing…" : "Pair"}
					</PrimaryButton>
				</FormFoot>
			</form>
			{nearby && !invitation && <DiscoveredGroup rows={discovered} busy={busy} said={foundRefused && <Refusal {...foundRefused} />} onChoose={(desk) => void linkFound(desk)} />}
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
