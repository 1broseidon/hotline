import { useCallback, useEffect, useState } from "react";
import type { SkillEntry } from "../generated/contract";
import { ChevronRightIcon, PlusIcon } from "../icons";
import { chooseFolder, showPath } from "../serverFiles";
import { useRoomSettings } from "../room";
import { BackKey, Band } from "../ui/Band";
import { Refusal, refused, type Refused } from "../ui/Refusal";
import { Scroll } from "../ui/Scroll";
import { wire } from "../wire";

/** Where the person's own skills are read from when the room does not say. */
const STANDARD_FOLDER = "~/.agents/skills";
const FOLDER_FAILED = "Couldn't change folder";

/** One word for where a skill came from, as the row's second line says it. */
function skillSourceName(entry: SkillEntry): string {
	switch (entry.source) {
		case "builtin":
			return "Built in";
		case "gateway":
			return "Gateway";
		case "home":
			return "Your folder";
		case "workspace":
			return "Workspace";
		case "computer":
			return "Computer";
	}
}

/**
 * Skills: the person's own folder, the gateway and the built-ins, drawn the
 * way Tools is. The person's own skills live where other agents read them
 * too, `~/.agents/skills` unless changed here; the switch on a row offers
 * that skill to teammates, and nothing is copied. The gateway takes a folder
 * picked from anywhere and copies it in. A row opens the skill's page, where
 * a gateway skill is removed at the foot. An invalid entry stays in the list
 * with its reason, so the person can fix the folder rather than wonder
 * where it went. Which teammate may read a skill is a different question,
 * answered on that teammate.
 */
export function SkillsSection({ onBack }: { onBack?: (() => void) | undefined }) {
	const [entries, setEntries] = useState<SkillEntry[]>([]);
	const [refusal, setRefusal] = useState<Refused | null>(null);
	const [open, setOpen] = useState<string | null>(null);
	const [busy, setBusy] = useState(false);
	const { skillsHome } = useRoomSettings();

	const refresh = useCallback(() => {
		void wire
			.command("skills.list", {})
			.then(setEntries)
			.catch((error: unknown) => setRefusal(refused("Couldn't list skills", error)));
	}, []);

	// The folder may change under the list, so a new folder lists again.
	// biome-ignore lint/correctness/useExhaustiveDependencies: a new folder is what lists again.
	useEffect(() => {
		refresh();
	}, [refresh, skillsHome]);

	const run = async (label: string, work: () => Promise<void>) => {
		setBusy(true);
		setRefusal(null);
		try {
			await work();
			refresh();
		} catch (error) {
			setRefusal(refused(label, error));
		} finally {
			setBusy(false);
		}
	};

	const add = async () => {
		const path = await chooseFolder(undefined, "Choose a skill folder on the server");
		if (path === null) return;
		await run("Couldn't add skill", async () => {
			await wire.command("skills.add", { path });
		});
	};
	const remove = (name: string) =>
		run("Couldn't remove skill", async () => {
			await wire.command("skills.remove", { name });
			setOpen(null);
		});
	const offer = (name: string, offered: boolean) =>
		run("Couldn't change skill", async () => {
			await wire.command("skills.offer", { name, offered });
		});
	// One switch at a time, so each lands through the same command a row's
	// switch sends and a refusal stops the rest rather than half-saying yes.
	const offerAll = () =>
		run("Couldn't offer skills", async () => {
			for (const entry of entries) {
				if (entry.source !== "home" || entry.invalid !== undefined || entry.offered === true) continue;
				await wire.command("skills.offer", { name: entry.name, offered: true });
			}
		});
	const changeFolder = async () => {
		const path = await chooseFolder(undefined, "Choose the skills folder on the server");
		if (path === null) return;
		await run(FOLDER_FAILED, async () => {
			await wire.command("settings.update", { patch: { skillsHome: path } });
		});
	};
	const standardFolder = () =>
		run(FOLDER_FAILED, async () => {
			await wire.command("settings.update", { patch: { skillsHome: null } });
		});

	const opened = entries.find((one) => `${one.source}:${one.name}` === open);
	if (opened !== undefined) {
		return (
			<SkillPage
				entry={opened}
				busy={busy}
				refusal={refusal}
				onBack={() => setOpen(null)}
				onRemove={() => void remove(opened.name)}
			/>
		);
	}

	const home = entries.filter((one) => one.source === "home");
	const builtins = entries.filter((one) => one.source === "builtin");
	const gateway = entries.filter((one) => one.source === "gateway");

	return (
		<div className="pane">
			<Band>
				{onBack !== undefined && <BackKey onBack={onBack} />}
				<h2 className="pane-title min-w-0 flex-1 truncate pl-1 text-lg font-semibold">Skills</h2>
			</Band>
			<Scroll>
				<div className="pane-column flex flex-col gap-6">
					<section>
						<div className="flex items-baseline justify-between pr-4">
							<h3 className="group-title">Your skills</h3>
							{home.some((one) => one.invalid === undefined && one.offered !== true) && (
								<button type="button" className="nt-fold-action" disabled={busy} onClick={() => void offerAll()}>
									Make all available
								</button>
							)}
						</div>
						<div className="grouped">
							<div className="nt-fold-row">
								<span className="nt-fold-title">Folder</span>
								<span className="nt-fold-value selectable font-mono">{skillsHome ?? STANDARD_FOLDER}</span>
								{skillsHome !== null && (
									<button type="button" className="nt-fold-action text-ink-2" disabled={busy} onClick={() => void standardFolder()}>
										Use default
									</button>
								)}
								<button type="button" className="nt-fold-action" disabled={busy} onClick={() => void changeFolder()}>
									Change
								</button>
							</div>
							{home.length === 0 ? (
								<p className="group-row text-sm text-ink-3">Nothing there yet.</p>
							) : (
								home.map((entry) => (
									<HomeRow
										key={entry.name}
										entry={entry}
										busy={busy}
										onOpen={() => setOpen(`${entry.source}:${entry.name}`)}
										onOffer={(offered) => void offer(entry.name, offered)}
									/>
								))
							)}
						</div>
						<p className="group-hint">
							Switch one on to make it available. Allow it for a teammate in that teammate's settings.
						</p>
					</section>
					<section>
						<h3 className="group-title">From other folders</h3>
						<div className="grouped">
							<button type="button" className="group-row group-row-add" disabled={busy} onClick={() => void add()}>
								<PlusIcon />
								Add a skill folder
							</button>
							{gateway.length === 0 ? (
								<p className="group-row text-sm text-ink-3">No skills yet.</p>
							) : (
								gateway.map((entry) => <SkillRow key={entry.name} entry={entry} onOpen={() => setOpen(`${entry.source}:${entry.name}`)} />)
							)}
						</div>
						<p className="group-hint">
							Any folder with a SKILL.md, copied in and made available to every teammate.
						</p>
					</section>
					<section>
						<h3 className="group-title">Built in</h3>
						<div className="grouped">
							{builtins.map((entry) => (
								<SkillRow key={entry.name} entry={entry} onOpen={() => setOpen(`${entry.source}:${entry.name}`)} />
							))}
						</div>
						<p className="group-hint">Every teammate has these.</p>
					</section>
					{refusal !== null && <Refusal {...refusal} />}
				</div>
			</Scroll>
		</div>
	);
}

function SkillRow({ entry, onOpen }: { entry: SkillEntry; onOpen(): void }) {
	return (
		<button type="button" className="group-row group-row-choice group-row-page w-full text-left" onClick={onOpen}>
			<span className="group-row-text">
				<span className="group-row-title">{entry.name}</span>
				<span className={entry.invalid !== undefined ? "group-row-detail text-danger" : "group-row-detail"}>
					{entry.invalid ?? entry.description}
				</span>
			</span>
			<ChevronRightIcon className="shrink-0 text-ink-3" />
		</button>
	);
}

/** One of the person's own: the row opens its page, the switch offers it. An entry that is not a skill has no switch, only its reason. */
function HomeRow({
	entry,
	busy,
	onOpen,
	onOffer,
}: {
	entry: SkillEntry;
	busy: boolean;
	onOpen(): void;
	onOffer(offered: boolean): void;
}) {
	return (
		<div className="group-row group-row-choice">
			<button type="button" className="group-row-text min-w-0 flex-1 text-left" onClick={onOpen}>
				<span className="group-row-title">{entry.name}</span>
				<span className={entry.invalid !== undefined ? "group-row-detail text-danger" : "group-row-detail"}>
					{entry.invalid ?? entry.description}
				</span>
			</button>
			{entry.invalid === undefined ? (
				<input
					type="checkbox"
					className="switch"
					aria-label={`Offer ${entry.name} to teammates`}
					checked={entry.offered === true}
					disabled={busy}
					onChange={(event) => onOffer(event.target.checked)}
				/>
			) : (
				<ChevronRightIcon className="shrink-0 text-ink-3" />
			)}
		</div>
	);
}

/** One skill's page: what it is for, where it is, and for a gateway skill the way out at the foot. */
function SkillPage({
	entry,
	busy,
	refusal,
	onBack,
	onRemove,
}: {
	entry: SkillEntry;
	busy: boolean;
	refusal: Refused | null;
	onBack(): void;
	onRemove(): void;
}) {
	const onDisk = entry.source === "gateway" || entry.source === "home";
	return (
		<div className="pane">
			<Band>
				<BackKey onBack={onBack} />
				<h2 className="pane-title min-w-0 flex-1 truncate pl-1 text-lg font-semibold">{entry.name}</h2>
			</Band>
			<Scroll>
				<div className="pane-column flex flex-col gap-6">
					<section className="nt-card">
						<div className="flex flex-wrap items-center gap-2">
							<span className="welcome-card-title">{entry.name}</span>
							<span className="welcome-badge">{skillSourceName(entry)}</span>
							{entry.version !== undefined && <span className="text-sm text-ink-3">release {entry.version}</span>}
							{entry.source === "home" && <span className="text-sm text-ink-3">{entry.offered === true ? "Available to teammates" : "Not available"}</span>}
						</div>
						{entry.invalid !== undefined ? (
							<p className="text-sm text-danger">{entry.invalid}</p>
						) : (
							<p className="selectable text-sm leading-relaxed text-ink-2">{entry.description}</p>
						)}
					</section>
					<section>
						<div className="grouped">
							<div className="nt-fold-row">
								<span className="nt-fold-title">{entry.source === "builtin" ? "In each workspace" : "Folder"}</span>
								<span className="nt-fold-value selectable font-mono">{entry.path}</span>
								{onDisk && (
									<button type="button" className="nt-fold-action" onClick={() => showPath(entry.path)}>
										Reveal
									</button>
								)}
							</div>
							{entry.source === "gateway" && (
								<div className="nt-fold-row">
									<span className="nt-fold-title">Remove</span>
									<span className="nt-fold-value">Teammates given it lose it at their next start.</span>
									<button type="button" className="nt-fold-action text-danger" disabled={busy} onClick={onRemove}>
										Remove
									</button>
								</div>
							)}
						</div>
					</section>
					{refusal !== null && <Refusal {...refusal} />}
				</div>
			</Scroll>
		</div>
	);
}
