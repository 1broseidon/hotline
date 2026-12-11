import { useEffect, useRef, useState } from "react";
import { activeDeskId } from "../desks";
import type { HarnessUpdate } from "../generated/contract";
import { appVersion, cancelUpdate, checkUpdate, installUpdate, openLink, restartUpdate, setUpdateTrack, updateStatus, watchUpdates, type UpdateStatus, type UpdateTrack } from "../native";
import { Segmented } from "../ui/Segmented";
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
import { clockTime } from "./settings/format";
import { Group, type Scope } from "./settings/Group";
import { SettingsPage } from "./settings/Page";
import { EmptyRow, Footnote, Glyph, OpenRow, PrimaryButton, Row, TextKey, Value } from "./settings/Rows";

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

export function UpdatesSection({ scope, onBack }: { scope?: Scope; onBack?: (() => void) | undefined } = {}) {
	const [status, setStatus] = useState<UpdateStatus | null>(null);
	const [error, setError] = useState<Refused | null>(null);
	const [pending, setPending] = useState(false);
	// The agents' own check, so one Check now looks for both.
	const checkAgents = useRef<{ check: () => Promise<void>; busy: boolean } | null>(null);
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

	const checkAll = () => {
		if (appCheckable) void run("Update check failed", checkUpdate);
		if (checkAgents.current !== null && !checkAgents.current.busy) void checkAgents.current.check();
	};

	// This app's own updates are this computer's (the shell's updater); the
	// agents under them are the active desk's (`harness.updates`).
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
			<section aria-label="Application updates">
				<Group
					title="App"
					where={scope?.computer}
					action={
						<TextKey disabled={phase === "checking"} onClick={checkAll}>
							{phase === "checking" ? "Checking…" : "Check all"}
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
							<div className="set-update-foot">
								<span className="set-update-count">{notes.length > 0 ? `What's new · ${notes.length}` : "What's new"}</span>
								<TextKey onClick={() => void openLink(notesUrl)}>Release notes ↗</TextKey>
							</div>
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
					{!available && <OpenRow external title="Release notes" detail="Every version, on GitHub" onOpen={() => void openLink(RELEASES)} />}
					{problem && <Refusal {...problem} />}
				</Group>
			</section>
			<HarnessSection
				where={scope?.desk}
				onCheck={(check, agentsBusy) => {
					checkAgents.current = { check, busy: agentsBusy };
				}}
			/>
		</SettingsPage>
	);
}

const HARNESSES_UNREAD = "Couldn't check agent harnesses";

/** What a harness row says of where it stands, from the desk's one state. */
export function harnessValue(harness: HarnessUpdate): string {
	switch (harness.state) {
		case "checking":
			return "Checking…";
		case "upToDate":
			return "Up to date";
		case "available":
			// Another program with its own sign-in, not a newer version: a switch.
			if (harness.switchTo) return `Switch to ${harness.switchTo}`;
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
export function HarnessSection({
	where,
	onCheck,
}: {
	where?: string | undefined;
	/** The page's one Check now looks for these too: told how, and whether it may now. Without it the group has its own key. */
	onCheck?: ((check: () => Promise<void>, busy: boolean) => void) | undefined;
} = {}) {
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
	onCheck?.(check, busy || listing.k === "loading");
	const checkedWords = checking || listing.k === "loading" ? "checking…" : shown?.checkedAt !== undefined ? clockTime(shown.checkedAt) : "not checked";
	// One that waits on the person (behind, or failed) stands first.
	const behind = (harness: HarnessUpdate) => harness.state === "available" || harness.state === "failed";
	const harnesses = [...(shown?.harnesses ?? [])].sort((a, b) => Number(behind(b)) - Number(behind(a)));
	return (
		<section aria-label="Agent updates">
			<Group
				title="Agents"
				where={where}
				aside={checkedWords}
				action={
					onCheck === undefined ? (
						<TextKey disabled={busy || listing.k === "loading"} onClick={() => void check()}>
							Check now
						</TextKey>
					) : undefined
				}
			>
				{harnesses.map((harness) => {
					const on = usersOf(roster, harness.backendId);
					const held = waiting.includes(harness.backendId);
					const outcome = outcomes[harness.backendId];
					const stale = outcome?.kind === "stale" ? outcome.before : null;
					// Update is offered only where there is one to have: behind, failed, unknown, or still stale after one.
					const offered = harness.canUpdate && (harness.state === "available" || harness.state === "failed" || harness.state === "unknown" || stale !== null);
					const versions =
						harness.state === "available" && harness.latest && harness.version ? `${harness.version} → ${harness.latest}` : (harness.version ?? "");
					const users = on.length > 0 ? `Used by ${on.map((entry) => entry.persona.name).join(", ")}` : undefined;
					return (
						<section key={harness.backendId} className="set-unit" aria-label={harness.name}>
							<Row
								glyph={behind(harness) ? <Glyph state={harness.state === "failed" ? "broken" : "on"} label={harnessValue(harness)} /> : undefined}
								title={harness.name}
								detail={
									<>
										{versions !== "" && <span className="set-mono">{versions}</span>}
										{versions !== "" && users !== undefined && " · "}
										{users}
									</>
								}
								tip={[versions, users].filter(Boolean).join(" · ")}
							>
								{held ? (
									<>
										<Value tone="quiet">{whenIdle("Updates", workingNames(on))}</Value>
										<TextKey onClick={() => cancelHarnessWait(deskId, harness.backendId)}>Cancel</TextKey>
									</>
								) : offered ? (
									<>
										{stale !== null && <Value tone="warn">{`Still ${stale} after updating`}</Value>}
										<TextKey disabled={busy} onClick={() => requestHarnessUpdate(deskId, harness)}>
											{stale !== null ? "Retry" : harness.switchTo ? "Switch" : "Update"}
										</TextKey>
									</>
								) : (
									<Value tone="quiet">{harnessValue(harness)}</Value>
								)}
							</Row>
							{harness.state === "failed" && harness.detail && <Refusal message="Update failed" detail={harness.detail} />}
							{harness.state === "updated" && stale === null && harness.detail && <Footnote tone="accent">{harness.detail}</Footnote>}
						</section>
					);
				})}
				{shown !== null && shown.harnesses.length === 0 && shown.checkedAt !== undefined && <EmptyRow>No agents installed</EmptyRow>}
				{listing.k === "refused" && <Refusal {...listing.refusal} />}
			</Group>
		</section>
	);
}
