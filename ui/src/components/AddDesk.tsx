import { useState } from "react";
import { PaneClose } from "../ui/PaneClose";
import { setActiveDesk } from "../desks";
import { pairDeskByLink, pairDeskOverSsh } from "../native";
import { keepPairedRelay } from "./RemoteSection";
import { Band } from "../ui/Band";
import { onTablistKey } from "../ui/Menu";
import { Refusal } from "../ui/Refusal";
import { Scroll } from "../ui/Scroll";

type Way = "link" | "ssh";

/**
 * Links this window to a desk on another computer (BRO-145), as its owner:
 * a server, or another desktop app (task-608). Two ways, both carrying the
 * same one-time payload the phone's QR does:
 *
 * - a link: on a server, run `hotline pair --link` and paste what it prints;
 *   in a desktop app, Settings › Remote › Link a phone, then Copy link;
 * - SSH, a server's only: the window runs `hotline pair --json` there
 *   through the person's own `ssh`, so nothing is copied and the trust is
 *   the SSH access they already have.
 *
 * Either way the invitation lasts two minutes and pairs one device. A relay's
 * invitation pairs a relay, not a desk (ADR 0006): the pane says so and stays,
 * since there is no desk to switch to.
 */
export function AddDesk({ onClose }: { onClose(): void }) {
	const [way, setWay] = useState<Way>("link");
	const [link, setLink] = useState("");
	const [target, setTarget] = useState("");
	const [busy, setBusy] = useState(false);
	const [refusal, setRefusal] = useState<string | null>(null);
	const [addedRelay, setAddedRelay] = useState<string | null>(null);

	const ready = way === "link" ? link.trim().startsWith("hotline://pair") : sshTarget(target.trim());

	const pair = async () => {
		setBusy(true);
		setRefusal(null);
		setAddedRelay(null);
		try {
			const deskId = way === "link" ? await pairDeskByLink(link.trim()) : await pairDeskOverSsh(target.trim());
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
				<h2 className="pane-title min-w-0 flex-1 truncate pl-1 text-lg font-semibold">Add a desk</h2>
				<PaneClose onClose={onClose} />
			</Band>
			<Scroll>
				<div className="pane-column flex flex-col gap-6">
					<p className="text-ink-2">Use another desk's team</p>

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
							<h3 className="group-title">On the other desk</h3>
							<p className="group-hint">On a server</p>
							<p className="selectable rounded-md bg-well px-3 py-2 font-mono text-sm">hotline pair --link</p>
							<p className="group-hint">On a desktop app</p>
							<p className="selectable rounded-md bg-well px-3 py-2 text-sm">Settings › Remote › Link a phone</p>
							<p className="group-hint">Works once, for two minutes</p>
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
								Servers only, over <code>ssh</code>
							</p>
							<p className="group-hint">Needs passwordless SSH access</p>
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

					<div className="flex justify-end">
						<button type="button" className="control btn btn-primary" disabled={!ready || busy} onClick={() => void pair()}>
							{busy ? "Pairing…" : "Pair"}
						</button>
					</div>
					{addedRelay !== null && <p role="status" className="text-sm text-accent-ink">{addedRelay}</p>}
					{refusal !== null && <Refusal message={refusal} />}
				</div>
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
