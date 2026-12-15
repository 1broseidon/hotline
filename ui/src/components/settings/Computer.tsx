import { Fragment, type ReactNode, useEffect, useRef, useState } from "react";
import type { ComputerReleases, ComputerRuntime, RuntimeReport, RuntimeState } from "../../generated/contract";
import { openLink, pinnedComputerImage } from "../../native";
import { useCommitOnLeave } from "../../commitOnLeave";
import { Picker } from "../../ui/Menu";
import { wire } from "../../wire";
import { useActiveDesk, useDesks } from "../../desks";
import { deskTagName, useLinkNames } from "../../deskLinks";
import { useSpaceMembers } from "../../spaces";
import { HostRows, SpaceDesks, useSpaceComputers } from "../SpaceMachines";
import { clockTime, ComputerWord } from "./format";
import { Group, type Scope } from "./Group";
import { SettingsPage } from "./Page";
import { EmptyRow, FormRow, Glyph, OpenRow, Row, TextKey, Value } from "./Rows";

const RUNTIME_NAMES: Record<ComputerRuntime, string> = {
	docker: "Docker",
	podman: "Podman",
	container: "Apple container",
};

/** Two words per state; the runtime's own words go behind the info key. */
const STATE_NAMES: Record<Exclude<RuntimeState, "ready">, string> = {
	not_installed: "Not installed",
	not_running: "Not running",
	not_responding: "Not responding",
	failed: "Failed",
	unsupported: "macOS only",
};

/** What to do about a runtime that is not ready, and where it is written up. */
const RUNTIME_HELP: Record<ComputerRuntime, { install: string; start: string; docs: string }> = {
	docker: { install: "Install Docker Desktop or OrbStack.", start: "Start Docker Desktop or OrbStack.", docs: "https://docs.docker.com/get-started/get-docker/" },
	podman: { install: "Install Podman.", start: "Run podman machine start.", docs: "https://podman.io/docs/installation" },
	container: { install: "Install Apple container.", start: "Run container system start.", docs: "https://github.com/apple/container" },
};

function runtimeAdvice(report: RuntimeReport): string | null {
	const help = RUNTIME_HELP[report.runtime];
	switch (report.state) {
		case "not_installed":
			return help.install;
		case "not_running":
			return help.start;
		case "not_responding":
		case "failed":
			return `Run ${report.runtime} version`;
		default:
			return null;
	}
}

/** The Release picker's entry that opens the free-text image field. */
const CUSTOM_IMAGE = "custom";


/**
 * Computers: what a desk needs to run teammates' isolated computers, and
 * nothing about any one teammate (where a teammate's computer runs is its
 * own settings). The desk's own group: in a Space of several desks, the
 * switch that lets teammates on the other desks run their computers here
 * (SpaceMachines.tsx), then which container runtime wakes a teammate's
 * desktop, and which image it wakes. After it, the Space's other desks,
 * each as a row that says how it stands. Every runtime this machine could have is a row, the
 * missing ones greyed with two words for how, and an info key that opens
 * what the runtime said and what to do about it, so "no computer" is never
 * a mystery and never a paragraph. Automatic is the room's default and
 * leaves the pick to the desk, rootless first.
 */
export function ComputerSection({
	runtime,
	image,
	onRuntime,
	onImage,
	scope,
	onBack,
	refusal,
}: {
	runtime: string | null;
	image: string | null;
	onRuntime(id: string | null): void;
	/** Answers whether the desk took the image, so the field can put back the room's own. */
	onImage(image: string | null): Promise<boolean>;
	scope?: Scope;
	onBack?: (() => void) | undefined;
	/** What the desk refused of the last change. */
	refusal?: ReactNode;
}) {
	const [reports, setReports] = useState<RuntimeReport[] | undefined>(undefined);
	const [releases, setReleases] = useState<ComputerReleases | null>(null);
	const [draft, setShownDraft] = useState(image ?? "");
	// The field's words as last set, ahead of the render that shows them, for a refusal that lands before it.
	const typed = useRef(draft);
	const setDraft = (text: string) => {
		typed.current = text;
		setShownDraft(text);
	};
	const [shown, setShown] = useState<ComputerRuntime | null>(null);
	// The Release picker: Newest, a published release, or a custom image
	// typed in. Custom stays open while the field is being written in, even
	// though the room still says Newest until it is committed.
	const [custom, setCustom] = useState(false);
	const [checking, setChecking] = useState(false);

	useEffect(() => {
		typed.current = image ?? "";
		setShownDraft(image ?? "");
	}, [image]);
	// The room's image now, for a refusal that lands after later renders.
	const room = useRef(image);
	room.current = image;
	/**
	 * Sends an image the field already shows. Refused, the picker and the
	 * field show the room's image again, so neither reads as if it took and
	 * leaving cannot send it once more; words typed on since are kept.
	 */
	const sendImage = (next: string | null, words: string) =>
		void onImage(next).then((taken) => {
			if (taken || typed.current !== words) return;
			setCustom(false);
			setDraft(room.current ?? "");
		});

	const checkReleases = async () => {
		if (checking) return;
		setChecking(true);
		try {
			setReleases(await wire.command("computer.releases.check", {}));
		} catch (error) {
			setReleases((known) => ({
				floor: known?.floor ?? "",
				repository: known?.repository ?? "",
				releases: known?.releases ?? [],
				...(known?.newest !== undefined ? { newest: known.newest } : {}),
				checkedAt: Date.now(),
				error: error instanceof Error ? error.message : String(error),
			}));
		} finally {
			setChecking(false);
		}
	};

	// What the picker says the room is on: a release tag when the image is
	// one of the repository's, Newest when blank, else the custom image.
	const pickedRelease = (() => {
		if (custom) return CUSTOM_IMAGE;
		if (image === null) return "";
		const prefix = releases !== null ? `${releases.repository}:` : null;
		if (prefix !== null && image.startsWith(prefix) && releases?.releases.includes(image.slice(prefix.length))) {
			return image.slice(prefix.length);
		}
		return CUSTOM_IMAGE;
	})();
	const releaseChoices = [
		{ id: "", name: "Newest", ...(releases?.newest !== undefined ? { detail: releases.newest } : {}) },
		...(releases?.releases ?? []).map((tag) => ({ id: tag, name: tag })),
		{ id: CUSTOM_IMAGE, name: "Custom image" },
	];
	const pickRelease = (id: string) => {
		if (id === CUSTOM_IMAGE) {
			setCustom(true);
			return;
		}
		setCustom(false);
		if (id === "") {
			setDraft("");
			if (image !== null) sendImage(null, "");
			return;
		}
		const next = `${releases?.repository ?? ""}:${id}`;
		setDraft(next);
		if (next !== image) sendImage(next, next);
	};
	const checkedWords = (() => {
		if (releases === null) return "";
		if (checking) return "Checking…";
		if (releases.error !== undefined) return releases.error;
		return releases.checkedAt !== undefined ? `Checked ${clockTime(releases.checkedAt)}` : "Not checked yet";
	})();

	useEffect(() => {
		void wire
			.command("computer.runtimes", {})
			.then(setReports)
			.catch(() => setReports([]));
		void wire
			.command("computer.releases", {})
			.then(setReleases)
			.catch(() => setReleases(null));
	}, []);

	const commitImage = () => {
		const trimmed = draft.trim();
		setDraft(trimmed);
		const next = trimmed === "" ? null : trimmed;
		if (next !== image) sendImage(next, trimmed);
	};
	// Only a custom image is typed; otherwise the draft is not the person's words.
	useCommitOnLeave(() => {
		if (pickedRelease === CUSTOM_IMAGE) commitImage();
	});

	const chosen = runtime ?? "";
	const rows: { id: string; name: string; detail: string; off: boolean; report?: RuntimeReport }[] = [
		{ id: "", name: "Automatic", detail: "First one that answers", off: false },
		...(reports ?? []).map((one) => ({
			id: one.runtime,
			name: RUNTIME_NAMES[one.runtime],
			detail: one.state === "ready" ? (one.rootless ? "Ready · rootless" : "Ready") : STATE_NAMES[one.state],
			off: one.state !== "ready",
			report: one,
		})),
	];

	const [choosing, setChoosing] = useState(false);
	const ready = (reports ?? []).filter((one) => one.state === "ready");
	const readyName = ready[0]?.runtime;
	const chosenReport = reports?.find((one) => one.runtime === chosen);
	const runsOn = chosen === "" ? (readyName !== undefined ? RUNTIME_NAMES[readyName] : "Automatic") : (RUNTIME_NAMES[chosen as ComputerRuntime] ?? chosen);
	// The page's state: what will wake a desktop now, or that nothing can.
	const meta =
		reports === undefined
			? undefined
			: chosen === ""
				? readyName !== undefined
					? `${RUNTIME_NAMES[readyName]} · ready`
					: "No runtime ready"
				: chosenReport === undefined || chosenReport.state === "ready"
					? `${runsOn} · ready`
					: `${runsOn} · ${STATE_NAMES[chosenReport.state as Exclude<RuntimeState, "ready">].toLowerCase()}`;
	const blocked = reports !== undefined && (chosen === "" ? readyName === undefined : chosenReport !== undefined && chosenReport.state !== "ready");
	const where = scope?.desk;
	const desks = useDesks();
	const active = useActiveDesk();
	const names = useLinkNames();
	// Computers across desks are the Space's, as this computer's desk keeps its list. After the
	// last peer leaves, keep a path to turn off an existing computer; a new laptop needs none.
	const list = useSpaceMembers();
	const self = list?.desks.find((desk) => desk.self);
	const across = list !== null && self !== undefined
		&& (list.desks.length > 1 || list.records.some((record) => record.type === "desk" && record.subject.key !== self.key));
	const hosts = useSpaceComputers(across ? list : null, desks);
	// The switch is this computer's desk's own, so it stands in that desk's group.
	const own = active?.kind !== "remote";

	if (choosing) {
		return (
			<SettingsPage title="Runtime" back={{ label: "Computers", onBack: () => setChoosing(false) }} meta={meta} scope={where} docs="setup/computer/">
				<Group title="Runtimes" count={reports === undefined ? undefined : `${ready.length} ready`}>
					{reports === undefined ? (
						<EmptyRow>Looking for a container runtime…</EmptyRow>
					) : (
						<div role="radiogroup" aria-label="Runtime" className="contents">
							{rows.map((row) => {
								const advice = row.report === undefined ? null : runtimeAdvice(row.report);
								const more = row.report !== undefined && (row.report.detail !== undefined || advice !== null);
								const open = more && shown === row.report?.runtime;
								return (
									<Fragment key={row.id}>
										<label className="set-row set-choice set-radio-row" data-dim={row.off || undefined}>
											<input
												type="radio"
												className="radio"
												name="setting-computer-runtime"
												checked={chosen === row.id}
												aria-disabled={row.off ? true : undefined}
												onChange={() => {
													if (row.off) return;
													onRuntime(row.id === "" ? null : row.id);
												}}
											/>
											<span className="set-row-text">
												<span className="set-row-title">
													<span className="set-row-name">{row.name}</span>
												</span>
												<span className="set-row-detail" data-tone={row.off ? undefined : undefined}>
													{row.detail}
												</span>
											</span>
											{more && (
												<span className="set-end">
													<TextKey
														label={`Why ${row.name} is ${row.detail.toLowerCase()}`}
														expanded={open}
														onClick={() => setShown(open ? null : (row.report?.runtime ?? null))}
													>
														Why
													</TextKey>
												</span>
											)}
										</label>
										{open && row.report !== undefined && (
											<div className="set-block set-why">
												{advice !== null && <p className="set-prose">{advice}</p>}
												{row.report.detail !== undefined && <pre className="refusal-detail selectable">{row.report.detail}</pre>}
												<TextKey onClick={() => void openLink(RUNTIME_HELP[row.report?.runtime ?? "docker"].docs)}>{row.name} docs ↗</TextKey>
											</div>
										)}
									</Fragment>
								);
							})}
						</div>
					)}
				</Group>
				{refusal}
			</SettingsPage>
		);
	}

	// The runtime and the image are the room's (`settings.update` on the
	// active desk), and the runtimes and releases are the desk's to read.
	return (
		<SettingsPage title="Computers" meta={meta} scope={where} docs="setup/computer/" onBack={onBack}>
			{/* The runtime and the image are one desk's: the one whose settings are open. */}
			<Group title={!across ? "Teammate computers" : own ? ComputerWord() : deskTagName(active, names)}>
				{across && own && <HostRows hosts={hosts} />}
				<OpenRow
					glyph={blocked ? <Glyph state="warn" label="No runtime ready" /> : undefined}
					title="Runtime"
					detail={chosen === "" ? "Automatic · starts computers" : "Starts teammate computers"}
					tone={blocked ? "warn" : undefined}
					value={runsOn}
					label={`Runtime: ${runsOn}`}
					onOpen={() => setChoosing(true)}
				/>
				<Row title="Image" detail="The computer's system">
					<Picker updown value={pickedRelease} choices={releaseChoices} placeholder="Newest" label="Release" onChange={pickRelease} />
				</Row>
				{pickedRelease === CUSTOM_IMAGE && (
					<FormRow wide label="Custom image" htmlFor="setting-computer-image">
						<input
							id="setting-computer-image"
							aria-label="Desktop image"
							className="field font-mono text-sm"
							placeholder={pinnedComputerImage() || "registry/name:tag"}
							autoComplete="off"
							spellCheck={false}
							// biome-ignore lint/a11y/noAutofocus: it is only on when the field appears because Custom image was just picked.
							autoFocus={custom}
							value={draft}
							onChange={(event) => setDraft(event.target.value)}
							onBlur={commitImage}
							onKeyDown={(event) => {
								if (event.key !== "Enter") return;
								event.preventDefault();
								commitImage();
							}}
						/>
					</FormRow>
				)}
				<Row title="Releases" detail={checkedWords} tone={releases?.error !== undefined ? "danger" : undefined}>
					{releases?.newest !== undefined && <Value mono>{releases.newest}</Value>}
					<TextKey disabled={checking} onClick={() => void checkReleases()}>
						{checking ? "Checking…" : "Check now"}
					</TextKey>
				</Row>
			</Group>
			{across && !own && <Group title={ComputerWord()}><HostRows hosts={hosts} /></Group>}
			{across && <SpaceDesks hosts={hosts} list={list} />}
			{refusal}
		</SettingsPage>
	);
}
