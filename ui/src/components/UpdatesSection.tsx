import { useEffect, useState } from "react";
import { activeDeskId } from "../desks";
import type { HarnessUpdate } from "../generated/contract";
import { appVersion, cancelUpdate, checkUpdate, installUpdate, openLink, restartUpdate, setUpdateTrack, updateStatus, watchUpdates, type UpdateStatus, type UpdateTrack } from "../native";
import { Chips } from "../ui/Chips";
import { Refusal, refused, type Refused } from "../ui/Refusal";
import {
	cancelHarnessWait,
	checkHarnesses,
	readHarnesses,
	requestHarnessUpdate,
	useHarnesses,
	usersOf,
	whenIdle,
	workingNames,
} from "../updates";
import { Markdown } from "./Markdown";

const RELEASES = "https://github.com/1Broseidon/hotline/releases/latest";
/**
 * The updater's own commands refuse with a label and its detail already
 * apart; anything else (a refusal from the shell, a plain sentence) is
 * labelled here.
 */
function refusal(label: string, error: unknown): Refused {
	if (typeof error === "object" && error !== null && !(error instanceof Error) && "message" in error && typeof error.message === "string") {
		return "detail" in error && typeof error.detail === "string" ? { message: error.message, detail: error.detail } : { message: error.message };
	}
	return refused(label, error);
}
const STATUS_UNREAD = "Couldn't read update status";
const TRACKS: readonly { id: UpdateTrack; name: string; title: string }[] = [
	{ id: "stable", name: "Stable", title: "Final releases" },
	{ id: "beta", name: "Beta", title: "Betas and finals" },
];

/**
 * What the track row says. A desk is never moved to an older version, so one
 * that left Beta on a beta keeps it until a final release is newer, and the
 * row says which build that is.
 */
export function trackValue(track: UpdateTrack, current: string): string {
	if (track === "beta") return "Final releases and betas";
	return current.includes("-") ? `Keeps ${current} until a newer final release` : "Final releases";
}
const mb = (bytes: number) => `${(bytes / 1_000_000).toFixed(1)} MB`;

export function UpdatesSection() {
	const [status, setStatus] = useState<UpdateStatus | null>(null);
	const [error, setError] = useState<Refused | null>(null);
	const [pending, setPending] = useState(false);
	useEffect(() => watchUpdates(setStatus, (error) => setError(refusal(STATUS_UNREAD, error))), []);

	const run = async (label: string, action: () => Promise<void>) => {
		setPending(true);
		setError(null);
		try { await action(); }
		catch (error) { setError(refusal(label, error)); }
		finally {
			try { setStatus(await updateStatus()); } catch (error) { setError(refusal(STATUS_UNREAD, error)); }
			setPending(false);
		}
	};

	const phase = status?.phase ?? "idle";
	const busy = pending || phase !== "idle";
	const available = status?.available;
	const downloading = phase === "downloading";
	const installing = phase === "installing" || phase === "restarting";
	// Downloaded from the rail and held for Restart, or a restart waiting on teammates.
	const ready = phase === "ready";
	const waiting = phase === "waiting";
	const problem = error ?? status?.error;

	const checked = status?.checkedAt ? new Date(status.checkedAt * 1000).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" }) : null;
	const state =
		phase === "checking"
			? "Checking…"
			: available
				? `${available.version} is available`
				: (status?.disabledReason ?? (checked !== null && !problem ? `Up to date · checked ${checked}` : "Checks every six hours"));

	return (
		<section aria-label="Application updates">
			<div className="grouped">
				<div className="nt-fold-row">
					<span className="nt-fold-title">Hotline {status?.current || appVersion()}</span>
					<span className="nt-fold-value">{state}</span>
					<button type="button" className="nt-fold-action" disabled={busy || !status || !!status.disabledReason} onClick={() => void run("Update check failed", checkUpdate)}>
						{phase === "checking" ? "Checking…" : "Check now"}
					</button>
				</div>
				{available && (
					<div className="nt-fold-body pt-3">
						{available.notes && <div className="update-notes" aria-label="Release notes"><Markdown text={available.notes} /></div>}
						{downloading && <div className="flex flex-col gap-2">
							<progress className="w-full accent-[var(--accent)]" aria-label="Update download" max={status?.total ?? undefined} value={status?.total ? status.downloaded : undefined} />
							<p className="text-sm text-ink-2" role="status">Downloading {mb(status?.downloaded ?? 0)}{status?.total ? ` of ${mb(status.total)}` : ""}…</p>
						</div>}
						{installing && <p className="text-sm text-ink-2" role="status">{phase === "restarting" ? "Restarting Hotline…" : "Installing… Complete any system permission prompt to continue."}</p>}
						{waiting && <p className="text-sm text-ink-2" role="status">Restarts when teammates are idle.</p>}
						<div className="flex items-center gap-3">
							{ready ? (
								<button type="button" className="control btn btn-primary nt-submit" disabled={pending || !!status?.disabledReason} onClick={() => void run("Update failed", restartUpdate)}>
									Restart
								</button>
							) : (
								<button type="button" className="control btn btn-primary nt-submit" disabled={busy || !!status?.disabledReason} onClick={() => void run("Update failed", () => installUpdate(available.version))}>
									{installing || waiting ? "Updating…" : downloading ? "Downloading…" : "Update and restart"}
								</button>
							)}
							{(downloading || waiting) && <button type="button" className="control btn-quiet" onClick={() => void cancelUpdate().catch((error) => setError(refusal("Couldn't cancel", error)))}>Cancel</button>}
							<span className="min-w-0 flex-1 text-sm text-ink-3">Waits for teammates to finish. Nothing is lost.</span>
						</div>
					</div>
				)}
				{status && (
					<div className="nt-fold-row">
						<span className="nt-fold-title">Track</span>
						<span className="nt-fold-value">{trackValue(status.track, status.current)}</span>
						<Chips
							value={status.track}
							choices={TRACKS}
							label="Update track"
							disabled={busy || !!status.disabledReason}
							onChange={(track) => track !== status.track && void run("Couldn't change track", () => setUpdateTrack(track))}
						/>
					</div>
				)}
				<div className="nt-fold-row">
					<span className="nt-fold-title">Release notes</span>
					<span className="nt-fold-value">{available ? `For ${available.version}, on GitHub` : "Every version, on GitHub"}</span>
					<button
						type="button"
						className="nt-fold-action"
						onClick={() => void openLink(available ? `https://github.com/1Broseidon/hotline/releases/tag/desktop-v${encodeURIComponent(available.version)}` : RELEASES)}
					>
						Open ↗
					</button>
				</div>
			</div>
			{problem && <Refusal {...problem} />}
			<HarnessSection />
		</section>
	);
}

const HARNESSES_UNREAD = "Couldn't check agent harnesses";
const at = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });

/** What a harness row says of where it stands, from the desk's one state. */
export function harnessValue(harness: HarnessUpdate): string {
	switch (harness.state) {
		case "checking":
			return "Checking…";
		case "upToDate":
			return "Up to date";
		case "available":
			// Behind, with no way to update it here: it is updated outside Hotline.
			if (!harness.canUpdate) return harness.latest ? `Update to ${harness.latest} outside Hotline` : "Update outside Hotline";
			return harness.latest ? `${harness.latest} is available` : "Update available";
		case "unknown":
			return "Can't tell if it's current";
		case "updating":
			return "Updating…";
		case "updated":
			return "Updated";
		case "failed":
			return "Update failed";
	}
}

/** Where the list stands: whether it has arrived. Each harness's own state is the desk's (`HarnessUpdate.state`). */
type Listing = { k: "loading" } | { k: "ready" } | { k: "refused"; refusal: Refused };

/**
 * The agent harnesses this desk runs, one row each, whether the CLI, the
 * adapter that speaks ACP for it, or both are what is behind, and which
 * teammates use it. Update runs on the desk once those teammates are idle;
 * a teammate on the harness gets it at its next start. The rows are the
 * rail's too (updates.ts), so an update started there shows here.
 */
export function HarnessSection() {
	const deskId = activeDeskId() ?? "";
	const { updates, waiting, roster, outcomes } = useHarnesses(deskId);
	const [listing, setListing] = useState<Listing>({ k: "loading" });
	const [checking, setChecking] = useState(false);

	const check = async () => {
		setChecking(true);
		try {
			await checkHarnesses(deskId);
			setListing({ k: "ready" });
		} catch (error) {
			setListing({ k: "refused", refusal: refused(HARNESSES_UNREAD, error) });
		} finally {
			setChecking(false);
		}
	};

	// biome-ignore lint/correctness/useExhaustiveDependencies: read once, when the screen opens.
	useEffect(() => {
		let gone = false;
		void readHarnesses(deskId)
			.then((read) => {
				if (gone) return;
				setListing({ k: "ready" });
				// Never looked at yet: look now rather than show an empty list.
				if (read.checkedAt === undefined) void check();
			})
			.catch((error) => !gone && setListing({ k: "refused", refusal: refused(HARNESSES_UNREAD, error) }));
		return () => {
			gone = true;
		};
	}, []);

	const shown = listing.k === "ready" ? updates : null;
	const busy = checking || shown?.harnesses.some((one) => one.state === "updating" || one.state === "checking") === true;
	return (
		<section className="grouped mt-4" aria-label="Agent harness updates">
			<div className="nt-fold-row">
				<span className="nt-fold-title">Agent harnesses</span>
				<span className="nt-fold-value">
					{checking || listing.k === "loading" ? "Checking…" : shown?.checkedAt !== undefined ? `Checked ${at(shown.checkedAt)}` : ""}
				</span>
				<button type="button" className="nt-fold-action" disabled={busy || listing.k === "loading"} onClick={() => void check()}>
					{checking ? "Checking…" : "Check now"}
				</button>
			</div>
			{shown?.harnesses.map((harness) => {
				const on = usersOf(roster, harness.backendId);
				const held = waiting.includes(harness.backendId);
				const outcome = outcomes[harness.backendId];
				const stale = outcome?.kind === "stale" ? outcome.before : null;
				// A finished update asks nothing more; a stale one says so and offers Retry.
				const offered = harness.canUpdate && (harness.state !== "updated" || stale !== null);
				return (
					<section key={harness.backendId} className="flex flex-col" aria-label={harness.name}>
						<div className="nt-fold-row">
							<span className="nt-fold-title">
								{harness.name}
								{harness.version ? ` ${harness.version}` : ""}
								{on.length > 0 && <span className="block text-sm text-ink-3">Used by {on.map((entry) => entry.persona.name).join(", ")}</span>}
							</span>
							<span className="nt-fold-value">
								{held ? whenIdle("Updates", workingNames(on)) : stale !== null ? `Still ${stale} after updating` : harnessValue(harness)}
							</span>
							{held ? (
								<button type="button" className="nt-fold-action" onClick={() => cancelHarnessWait(deskId, harness.backendId)}>
									Cancel
								</button>
							) : (
								offered && (
									<button type="button" className="nt-fold-action" disabled={busy} onClick={() => requestHarnessUpdate(deskId, harness)}>
										{stale !== null ? "Retry" : "Update"}
									</button>
								)
							)}
						</div>
						{harness.state === "failed" && harness.detail && <Refusal message="Update failed" detail={harness.detail} />}
						{harness.state === "updated" && stale === null && harness.detail && (
							<p className="px-3 pb-2 text-sm text-ink-3" role="status">
								{harness.detail}
							</p>
						)}
					</section>
				);
			})}
			{shown !== null && shown.harnesses.length === 0 && shown.checkedAt !== undefined && (
				<p className="px-3 py-2 text-sm text-ink-3">No agent harnesses are installed on this desk.</p>
			)}
			{listing.k === "refused" && <Refusal {...listing.refusal} />}
		</section>
	);
}
