import { type ReactNode, useState } from "react";
import { linkDeskWith } from "../deskLinks";
import type { FoundDesk } from "../generated/contract";
import { wire } from "../wire";
import { DiscoveredGroup, foundRefusal, useDiscovered, useFoundLink } from "./DiscoveredDesks";
import { pairDeskByLink, pairDeskOverSsh } from "../native";
import { RelayFallback, unreachable } from "./RelayFallback";
import { keepPairedRelay, SPACE_JOIN_NOTICE, spacedCode } from "./RemoteSection";
import { Refusal, type Refused } from "../ui/Refusal";
import { Group } from "./settings/Group";
import { type Back, SettingsPage } from "./settings/Page";
import { FormFoot, FormRow, Footnote, PrimaryButton, Row, TextKey } from "./settings/Rows";

type Way = "link" | "ssh";

/**
 * The two things a desk can be to this one, and neither implies the other
 * (task-606 P1): linked, so teammates on each can message the other's,
 * which is the default between two desktops; or opened here, so this
 * window operates it as its owner, as for a server.
 */
type Route = "linked" | "open";

/**
 * Adds a desk, one of two ways (task-606): linked with this computer's desk
 * by the other desk's link invitation (`desks.link_with`), the default
 * between two desktops, which shows the code both desks show until the
 * other confirms; or opened here as its owner (BRO-145), for a server. That
 * pairs with a desktop invitation, two ways, both carrying the same one-time
 * payload:
 *
 * - a link: on a server, run `hotline pair --desktop --link` and paste what
 *   it prints; in a desktop app (task-608), Settings › Remote › Pair a
 *   desktop; then confirm the code there;
 * - SSH, a server's only: the window runs `hotline pair --desktop --json` on the server
 *   through the person's own `ssh`, so nothing is copied and the trust is
 *   the SSH access they already have, and types the code back for them.
 *
 * Either way the invitation lasts two minutes and pairs one device. A relay's
 * invitation pairs a relay, not a desk (ADR 0006): the page says so and stays,
 * since there is no desk to switch to.
 *
 * A page under Settings › Desks (task-606), drawn as Remote's Pair a relay is:
 * its way back is to Desks, and so is Cancel. A desk opened here is handed to
 * `onOpen`, which moves the window to it.
 */
export function AddDesk({ back, scope, onOpen, initialRoute = "linked" }: { initialRoute?: Route; back: Back; scope?: string | undefined; onOpen(deskId: string): void }) {
	const [route, setRoute] = useState<Route>(initialRoute);
	const [way, setWay] = useState<Way>("link");
	const [link, setLink] = useState("");
	const [target, setTarget] = useState("");
	const [busy, setBusy] = useState(false);
	const [refusal, setRefusal] = useState<string | null>(null);
	const [addedRelay, setAddedRelay] = useState<string | null>(null);
	// The code a desktop or desk claim shows here until the other computer confirms it. A link
	// claimed from a found desk (`found`) is the other way round: its code is typed there, and
	// Done here opens it once that desk took it (task-606, discovery D.4).
	const [code, setCode] = useState<{ code: string; deskId?: string; found?: { deskId: string; name: string } } | null>(null);
	// Desks found on this network, while the page is open on Link desks.
	const discovered = useDiscovered(route === "linked" && code === null);
	const foundLink = useFoundLink(code?.found?.deskId ?? null);
	// What refused a found desk's row, said under the Discovered list, by that desk's name.
	const [foundRefused, setFoundRefused] = useState<Refused | null>(null);

	const pasted = link.trim().startsWith("hotline://pair");
	const ready = route === "linked" || way === "link" ? pasted : sshTarget(target.trim());

	const linkDesks = async () => {
		setBusy(true);
		setRefusal(null);
		setFoundRefused(null);
		try {
			const invited = await linkDeskWith(link.trim());
			setLink("");
			setCode({ code: invited.code });
		} catch (error) {
			setRefusal(error instanceof Error ? error.message : String(error));
		} finally {
			setBusy(false);
		}
	};

	const linkFound = async (desk: FoundDesk) => {
		setBusy(true);
		setRefusal(null);
		setFoundRefused(null);
		try {
			const invited = await wire.command("desks.link_found", { desk });
			setLink("");
			setCode({ code: invited.code, found: { deskId: invited.deskId, name: invited.name } });
		} catch (error) {
			setFoundRefused(foundRefusal(desk.name, error));
		} finally {
			setBusy(false);
		}
	};

	/** Done, or Cancel, on a link claimed from a found desk: the person's answer, then back to Desks. */
	const settleFound = async (yes: boolean) => {
		setBusy(true);
		setRefusal(null);
		try {
			await foundLink.settle(yes);
			back.onBack();
		} catch (error) {
			setRefusal(error instanceof Error ? error.message : String(error));
			setBusy(false);
		}
	};

	const pair = async () => {
		setBusy(true);
		setRefusal(null);
		setAddedRelay(null);
		try {
			const viaLink = way === "link";
			const paired = viaLink ? await pairDeskByLink(link.trim()) : await pairDeskOverSsh(target.trim());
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
					: `Added ${kept.relay.name} as a relay. Choose it under Settings › Remote › Network.`,
			);
		} catch (error) {
			setRefusal(error instanceof Error ? error.message : String(error));
		} finally {
			setBusy(false);
		}
	};

	const chooseRoute = (next: Route) => {
		setRoute(next);
		setRefusal(null);
		setFoundRefused(null);
		setAddedRelay(null);
	};

	const done = () => {
		if (code?.found !== undefined) void settleFound(true);
		else if (code?.deskId !== undefined) onOpen(code.deskId);
		else back.onBack();
	};

	// What came of the last press, under the field it was about and above the keys.
	const said = (
		<>
			{addedRelay !== null && <Footnote tone="accent">{addedRelay}</Footnote>}
			{refusal !== null && <Refusal message={refusal} />}
			{route === "open" && way === "link" && unreachable(refusal ?? undefined) && (
				<Footnote>For another desktop, choose a relay in its Settings › Remote › Network, then make a new desktop invitation there.</Footnote>
			)}
		</>
	);

	/* One form in every step, so the page's elements stay what they were as
	 * it moves on: Enter does the step's one thing, as its primary key does. */
	return (
		<SettingsPage title="Add a desk" back={back} scope={scope}>
			<form
				onSubmit={(event) => {
					event.preventDefault();
					if (code?.found !== undefined && (!foundLink.taken || busy)) return;
					if (code !== null) done();
					else if (!ready || busy) return;
					else if (route === "linked") void linkDesks();
					else void pair();
				}}
			>
				{code !== null ? (
					<Group title="Code">
						<Row
							title={
								<span className="set-code selectable" data-spent={(code.found !== undefined && foundLink.taken) || undefined}>
									{spacedCode(code.code)}
								</span>
							}
							detail={code.found === undefined ? "Confirm on the other desk" : foundLink.taken ? `${code.found.name} took the code` : `Type it on ${code.found.name}`}
						/>
						{route === "linked" && <Footnote>{SPACE_JOIN_NOTICE}</Footnote>}
						{code.found !== undefined && said}
					</Group>
				) : (
					<>
						<Group title="How to connect">
							<div role="radiogroup" aria-label="How to connect" className="contents">
								<Choice name="add-desk-route" checked={route === "linked"} title="Link desks" detail="Join one Space and share teammate lists" onChoose={() => chooseRoute("linked")} />
								<Choice name="add-desk-route" checked={route === "open"} title="Open a desk here" detail="Use its team without linking teammates" onChoose={() => chooseRoute("open")} />
							</div>
							{route === "linked" && <Footnote>{SPACE_JOIN_NOTICE}</Footnote>}
						</Group>
						{route === "open" && (
							<Group title="How to pair">
								<div role="radiogroup" aria-label="How to pair" className="contents">
									<Choice name="add-desk-way" checked={way === "link"} title="Paste a link" detail="Servers and desktop apps" onChoose={() => setWay("link")} />
									<Choice name="add-desk-way" checked={way === "ssh"} title="Pair over SSH" detail="Servers with SSH access" onChoose={() => setWay("ssh")} />
								</div>
							</Group>
						)}
						{route === "linked" && <DiscoveredGroup rows={discovered} busy={busy} said={foundRefused !== null && <Refusal {...foundRefused} />} onChoose={(desk) => void linkFound(desk)} />}
						{route === "open" && way === "ssh" ? (
							<Group title="Your SSH access">
								<FormRow wide label="Server" htmlFor="desk-ssh">
									<input
										id="desk-ssh"
										className="field font-mono text-sm"
										placeholder="you@server.example"
										value={target}
										spellCheck={false}
										autoComplete="off"
										disabled={busy}
										onChange={(event) => setTarget(event.target.value)}
									/>
									<span className="set-hint">Needs passwordless SSH access</span>
								</FormRow>
								{said}
							</Group>
						) : (
							<Group title={route === "linked" && discovered.length > 0 ? "Or paste a link" : "On the other desk"}>
								{/* Where the other desk makes the link, as Pair a relay says it: quiet lines
								 * under the field they fill, the command in the instrument face. */}
								<FormRow wide label="Link" htmlFor={route === "linked" ? "desk-invitation" : "desk-link"}>
									<input
										id={route === "linked" ? "desk-invitation" : "desk-link"}
										className="field font-mono text-sm"
										placeholder="hotline://pair?p=…"
										value={link}
										spellCheck={false}
										autoComplete="off"
										disabled={busy}
										onChange={(event) => setLink(event.target.value)}
									/>
									{route === "linked" ? (
										<span className="set-hint selectable">From Settings › Remote › Link a desk</span>
									) : (
										<>
											<span className="set-hint selectable">
												On a server: <span className="set-mono">hotline pair --desktop --link</span>
											</span>
											<span className="set-hint selectable">On a desktop app: Settings › Remote › Pair a desktop</span>
										</>
									)}
									{/* Both invitations, a link's and a desktop's, run out two minutes after they are made (remote/v2.rs). */}
									<span className="set-hint set-hint-after">Works once, for two minutes</span>
								</FormRow>
								{said}
							</Group>
						)}
						{route === "linked" && unreachable(refusal ?? foundRefused?.detail) && <RelayFallback inviting />}
					</>
				)}
				<FormFoot>
					{/* Cancel on a found link's code says no to it, which deletes it. */}
					{(code === null || code.found !== undefined) && (
						<TextKey disabled={code !== null && busy} onClick={code === null ? back.onBack : () => void settleFound(false)}>
							Cancel
						</TextKey>
					)}
					<PrimaryButton type="submit" disabled={code === null ? !ready || busy : code.found !== undefined && (!foundLink.taken || busy)}>
						{code !== null ? "Done" : route === "linked" ? (busy ? "Linking…" : "Link") : busy ? "Pairing…" : "Pair"}
					</PrimaryButton>
				</FormFoot>
			</form>
		</SettingsPage>
	);
}

/** One choice of a few, as Computer's runtimes are: its radio in the gutter, its words, one line under them. */
function Choice({ name, checked, title, detail, onChoose }: { name: string; checked: boolean; title: string; detail: ReactNode; onChoose(): void }) {
	return (
		<label className="set-row set-choice set-radio-row">
			<input type="radio" className="radio" name={name} checked={checked} onChange={onChoose} />
			<span className="set-row-text">
				<span className="set-row-title">
					<span className="set-row-name">{title}</span>
				</span>
				<span className="set-row-detail">{detail}</span>
			</span>
		</label>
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
