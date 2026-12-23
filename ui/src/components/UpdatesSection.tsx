import { useEffect, useState } from "react";
import { appVersion, cancelUpdate, checkUpdate, installUpdate, openLink, restartUpdate, setUpdateTrack, updateStatus, watchUpdates, type UpdateStatus, type UpdateTrack } from "../native";
import { Segmented } from "../ui/Segmented";
import { Refusal, refused, type Refused } from "../ui/Refusal";
import { clockTime } from "./settings/format";
import { Group, type Scope } from "./settings/Group";
import { SettingsPage } from "./settings/Page";
import { Glyph, OpenRow, PrimaryButton, Row, TextKey } from "./settings/Rows";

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
	if (track === "beta") return "Finals and betas";
	return current.includes("-") ? `Keeps ${current} until final` : "Final releases";
}
const mb = (bytes: number) => `${(bytes / 1_000_000).toFixed(1)} MB`;

/**
 * The notes' lines, one a row: each bullet of the changelog's markdown, its
 * marks and its period gone. Headings are left out; a note with no bullets
 * is its lines.
 */
export function noteLines(notes: string): string[] {
	const lines = notes.split("\n").map((line) => line.trim());
	const bullets = lines.filter((line) => /^[-*+] /.test(line));
	const chosen = bullets.length > 0 ? bullets.map((line) => line.slice(2)) : lines.filter((line) => line !== "" && !line.startsWith("#"));
	return chosen.map((line) => line.replace(/[*_`]/g, "").replace(/\[([^\]]+)\]\([^)]+\)/g, "$1").replace(/\.$/, "").trim()).filter((line) => line !== "");
}

/**
 * The app's own updates: the version installed, one that is ready, the
 * track and the release notes. `embedded` is the group alone, as About
 * holds it under the app's name; without it, the group on a page of its
 * own.
 */
export function UpdatesSection({ scope, onBack, embedded = false }: { scope?: Scope; onBack?: (() => void) | undefined; embedded?: boolean } = {}) {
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
	const current = status?.current || appVersion();
	const appCheckable = !busy && status !== null && !status.disabledReason;

	const checked = status?.checkedAt ? clockTime(status.checkedAt * 1000) : null;
	const state =
		phase === "checking"
			? "Checking…"
			: (status?.disabledReason ?? (available ? `${available.version} is ready` : checked !== null && !problem ? `Up to date · checked ${checked}` : "Checks every six hours"));
	const notes = available?.notes ? noteLines(available.notes) : [];
	const notesUrl = available ? `https://github.com/1Broseidon/hotline/releases/tag/desktop-v${encodeURIComponent(available.version)}` : RELEASES;
	const updateLine = downloading
		? `Downloading ${mb(status?.downloaded ?? 0)}${status?.total ? ` of ${mb(status.total)}` : ""}`
		: installing
			? phase === "restarting"
				? "Restarting Hotline…"
				: "Installing · approve any prompt"
			: waiting
				? "Restarts when teammates are idle"
				: "Waits for idle teammates";

	// This app's own updates are this computer's (the shell's updater); a
	// desk's agents are updated on its Agents page.
	const group = (
		<section aria-label="Application updates">
			<Group
				title={embedded ? "Updates" : "App"}
				where={scope?.computer}
				action={
					<TextKey disabled={!appCheckable} onClick={() => void run("Update check failed", checkUpdate)}>
						{phase === "checking" ? "Checking…" : "Check now"}
					</TextKey>
				}
			>
				{available && (
					<section className="set-callout set-update" aria-label={`Hotline ${available.version}`}>
						<Row glyph={<Glyph state="on" label="Update ready" />} title={`Hotline ${available.version}`} detail={updateLine}>
							{(downloading || waiting) && <TextKey onClick={() => void cancelUpdate().catch((error) => setError(refusal("Couldn't cancel", error)))}>Cancel</TextKey>}
							{ready ? (
								<PrimaryButton disabled={pending || !!status?.disabledReason} onClick={() => void run("Update failed", restartUpdate)}>
									Restart
								</PrimaryButton>
							) : (
								<PrimaryButton disabled={busy || !!status?.disabledReason} onClick={() => void run("Update failed", () => installUpdate(available.version))}>
									{installing || waiting ? "Updating…" : downloading ? "Downloading…" : "Update"}
								</PrimaryButton>
							)}
							{downloading && (
								<span role="progressbar" aria-label="Update download" aria-valuemin={0} aria-valuemax={100} aria-valuenow={status?.total ? Math.round(((status.downloaded ?? 0) / status.total) * 100) : undefined} className="set-progress">
									<span style={{ width: status?.total ? `${((status.downloaded ?? 0) / status.total) * 100}%` : "30%" }} />
								</span>
							)}
						</Row>
						{notes.length > 0 && (
							<ul className="set-notes" aria-label="Release notes">
								{notes.map((line) => (
									<li key={line} className="set-note" title={line}>
										<span>{line}</span>
									</li>
								))}
							</ul>
						)}
					</section>
				)}
				<Row title={`Hotline ${current}`} detail={available && phase !== "checking" && !status?.disabledReason ? "Installed now" : state} />
				{status && (
					<Row title="Track" detail={trackValue(status.track, status.current)}>
						<Segmented
							value={status.track}
							choices={TRACKS}
							label="Update track"
							disabled={busy || !!status.disabledReason}
							onChange={(track) => track !== status.track && void run("Couldn't change track", () => setUpdateTrack(track))}
						/>
					</Row>
				)}
				<OpenRow external title="Release notes" detail={available ? `What's new in ${available.version}` : "Every version, on GitHub"} onOpen={() => void openLink(notesUrl)} />
				{problem && <Refusal {...problem} />}
			</Group>
		</section>
	);
	if (embedded) return group;
	return (
		<SettingsPage
			title="Updates"
			meta={
				available ? (
					<>
						{current} · <span data-tone="accent">{available.version} ready</span>
					</>
				) : (
					current
				)
			}
			scope={scope?.computer}
			onBack={onBack}
		>
			{group}
		</SettingsPage>
	);
}
