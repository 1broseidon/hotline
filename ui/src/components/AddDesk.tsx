import { useState } from "react";
import { PaneClose } from "../ui/PaneClose";
import { setActiveDesk } from "../desks";
import { linkDeskWith } from "../deskLinks";
import { pairDeskByLink, pairDeskOverSsh } from "../native";
import { keepPairedRelay, spacedCode } from "./RemoteSection";
import { Band } from "../ui/Band";
import { onTablistKey } from "../ui/Menu";
import { Refusal } from "../ui/Refusal";
import { Scroll } from "../ui/Scroll";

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
 * - a link: run `hotline pair --desktop --link` on the server and paste what
 *   it prints, then confirm the code there;
 * - SSH: the window runs `hotline pair --desktop --json` on the server
 *   through the person's own `ssh`, so nothing is copied and the trust is
 *   the SSH access they already have, and types the code back for them.
 *
 * Either way the invitation lasts two minutes and pairs one device. A relay's
 * invitation pairs a relay, not a desk (ADR 0006): the pane says so and stays,
 * since there is no desk to switch to.
 */
export function AddDesk({ onClose }: { onClose(): void }) {
	const [route, setRoute] = useState<Route>("linked");
	const [way, setWay] = useState<Way>("link");
	const [link, setLink] = useState("");
	const [target, setTarget] = useState("");
	const [busy, setBusy] = useState(false);
	const [refusal, setRefusal] = useState<string | null>(null);
	const [addedRelay, setAddedRelay] = useState<string | null>(null);
	// The code a desktop or desk claim shows here until the other computer confirms it.
	const [code, setCode] = useState<{ code: string; deskId?: string } | null>(null);

	const pasted = link.trim().startsWith("hotline://pair");
	const ready = route === "linked" || way === "link" ? pasted : sshTarget(target.trim());

	const linkDesks = async () => {
		setBusy(true);
		setRefusal(null);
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
				setActiveDesk(deskId);
				onClose();
				return;
			}
			setLink("");
			setTarget("");
			setAddedRelay(
				kept.status?.relay?.deskId === deskId
					? `Added ${kept.relay.name} as a relay. Phones also reach this desk through it.`
					: `Added ${kept.relay.name} as a relay. Choose it under Settings › Remote › Relay.`,
			);
		} catch (error) {
			setRefusal(error instanceof Error ? error.message : String(error));
		} finally {
			setBusy(false);
		}
	};

	return (
		<div className="pane">
			<Band>
				<h2 className="pane-title min-w-0 flex-1 truncate pl-1 text-lg font-semibold">Add a server</h2>
				<PaneClose onClose={onClose} />
			</Band>
			<Scroll>
				{code !== null ? (
					<div className="pane-column flex flex-col gap-6">
						<section aria-label="Code">
							<h3 className="group-title">Code</h3>
							<p className="selectable font-mono text-2xl tabular-nums">{spacedCode(code.code)}</p>
							<p className="group-hint">Confirm on the other computer</p>
						</section>
						<div className="flex justify-end">
							<button
								type="button"
								className="control btn btn-primary"
								onClick={() => {
									if (code.deskId !== undefined) setActiveDesk(code.deskId);
									onClose();
								}}
							>
								Done
							</button>
						</div>
					</div>
				) : (
				<div className="pane-column flex flex-col gap-6">
					<div className="segmented self-start" role="tablist" aria-label="What to add" onKeyDown={onTablistKey}>
						<button type="button" role="tab" className="segment" aria-selected={route === "linked"} onClick={() => setRoute("linked")}>
							Link desks
						</button>
						<button type="button" role="tab" className="segment" aria-selected={route === "open"} onClick={() => setRoute("open")}>
							Open that desk here
						</button>
					</div>

					{route === "linked" ? (
						<section>
							<h3 className="group-title">On the other desk</h3>
							<p className="group-hint">Teammates message across desks</p>
							<p className="selectable rounded-md bg-well px-3 py-2 text-sm">Settings › Remote › Link a desk</p>
							<label className="label mt-4" htmlFor="desk-invitation">
								Link
							</label>
							<textarea
								id="desk-invitation"
								className="field h-20 w-full font-mono text-sm"
								placeholder="hotline://pair?p=…"
								value={link}
								spellCheck={false}
								onChange={(event) => setLink(event.target.value)}
							/>
						</section>
					) : (
					<>
					<p className="text-ink-2">
						Link this computer to a Hotline desk running on a server, as its owner. Its teammates, schedules and
						computers keep running there; this window becomes one of the ways you reach them, alongside your phone.
					</p>

					<div className="segmented self-start" role="tablist" aria-label="How to pair" onKeyDown={onTablistKey}>
						<button type="button" role="tab" className="segment" aria-selected={way === "link"} onClick={() => setWay("link")}>
							Paste a link
						</button>
						<button type="button" role="tab" className="segment" aria-selected={way === "ssh"} onClick={() => setWay("ssh")}>
							Pair over SSH
						</button>
					</div>

					{way === "link" ? (
						<section>
							<h3 className="group-title">On the server</h3>
							<p className="selectable rounded-md bg-well px-3 py-2 font-mono text-sm">hotline pair --desktop --link</p>
							<p className="group-hint">It prints a link that works once, for two minutes. Paste it here.</p>
							<label className="label mt-4" htmlFor="desk-link">
								Link
							</label>
							<textarea
								id="desk-link"
								className="field h-20 w-full font-mono text-sm"
								placeholder="hotline://pair?p=…"
								value={link}
								spellCheck={false}
								onChange={(event) => setLink(event.target.value)}
							/>
						</section>
					) : (
						<section>
							<h3 className="group-title">Your SSH access</h3>
							<p className="group-hint">
								Hotline runs <code>hotline pair --desktop --json</code> on the server with your own <code>ssh</code>, and reads the
								answer back. Use a host you can already reach without a password prompt, or one in your SSH config.
							</p>
							<label className="label mt-4" htmlFor="desk-ssh">
								Server
							</label>
							<input
								id="desk-ssh"
								className="field w-full font-mono text-sm"
								placeholder="you@server.example"
								value={target}
								spellCheck={false}
								onChange={(event) => setTarget(event.target.value)}
								onKeyDown={(event) => {
									if (event.key === "Enter" && ready && !busy) void pair();
								}}
							/>
						</section>
					)}
					</>
					)}

					<div className="flex justify-end">
						{route === "linked" ? (
							<button type="button" className="control btn btn-primary" disabled={!ready || busy} onClick={() => void linkDesks()}>
								{busy ? "Linking…" : "Link"}
							</button>
						) : (
							<button type="button" className="control btn btn-primary" disabled={!ready || busy} onClick={() => void pair()}>
								{busy ? "Pairing…" : "Pair"}
							</button>
						)}
					</div>
					{addedRelay !== null && <p role="status" className="text-sm text-accent-ink">{addedRelay}</p>}
					{refusal !== null && <Refusal message={refusal} />}
				</div>
				)}
			</Scroll>
		</div>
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
