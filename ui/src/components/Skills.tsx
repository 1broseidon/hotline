import { useCallback, useEffect, useState } from "react";
import type { SkillEntry } from "../generated/contract";
import { ChevronRightIcon } from "../icons";
import { chooseFolder, showPath } from "../serverFiles";
import { useRoomSettings } from "../room";
import { Refusal, refused, type Refused } from "../ui/Refusal";
import { wire } from "../wire";
import { FlatGroup, type Scope } from "./settings/Group";
import { FlatPage } from "./settings/Page";
import { AddRow, EmptyRow, ListRow, OpenRow, RowKey } from "./settings/Rows";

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
export function SkillsSection({ onBack, scope }: { onBack?: (() => void) | undefined; scope?: Scope } = {}) {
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
				where={scope?.desk}
				onBack={() => setOpen(null)}
				onRemove={() => void remove(opened.name)}
			/>
		);
	}

	const home = entries.filter((one) => one.source === "home");
	const builtins = entries.filter((one) => one.source === "builtin");
	const gateway = entries.filter((one) => one.source === "gateway");

	// The list, the folder and what is offered are the desk's (`skills.*`,
	// `settings.update` on the active desk).
	const where = scope?.desk;
	return (
		<FlatPage title="Skills" onBack={onBack}>
			<FlatGroup title="Your skills" where={where}>
				<ListRow title="Folder" detail={<span className="selectable font-mono">{skillsHome ?? STANDARD_FOLDER}</span>}>
					{skillsHome !== null && (
						<RowKey disabled={busy} onClick={() => void standardFolder()}>
							Use default
						</RowKey>
					)}
					<RowKey disabled={busy} onClick={() => void changeFolder()}>
						Change
					</RowKey>
				</ListRow>
				{home.length === 0 ? (
					<EmptyRow>Nothing there yet.</EmptyRow>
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
				{home.some((one) => one.invalid === undefined && one.offered !== true) && (
					<div className="group-row">
						<RowKey disabled={busy} onClick={() => void offerAll()}>
							Make all available
						</RowKey>
					</div>
				)}
				<p className="group-hint">Switch one on to make it available. Allow it for a teammate in that teammate's settings.</p>
			</FlatGroup>
			<FlatGroup title="From other folders" where={where}>
				{gateway.length === 0 ? (
					<EmptyRow>No skills yet.</EmptyRow>
				) : (
					gateway.map((entry) => <SkillRow key={entry.name} entry={entry} onOpen={() => setOpen(`${entry.source}:${entry.name}`)} />)
				)}
				<AddRow label="Add a skill folder" disabled={busy} onAdd={() => void add()} />
				<p className="group-hint">Any folder with a SKILL.md, copied in and made available to every teammate.</p>
			</FlatGroup>
			<FlatGroup title="Built in" where={where}>
				{builtins.map((entry) => (
					<SkillRow key={entry.name} entry={entry} onOpen={() => setOpen(`${entry.source}:${entry.name}`)} />
				))}
				<p className="group-hint">Every teammate has these.</p>
			</FlatGroup>
			{refusal !== null && <Refusal {...refusal} />}
		</FlatPage>
	);
}

function SkillRow({ entry, onOpen }: { entry: SkillEntry; onOpen(): void }) {
	return <OpenRow title={entry.name} detail={entry.invalid ?? entry.description} danger={entry.invalid !== undefined} onOpen={onOpen} />;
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
		<div className="group-row flat-split">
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
				<ChevronRightIcon className="flat-chevron" />
			)}
		</div>
	);
}

/** One skill's page: what it is for, where it is, and for a gateway skill the way out at the foot. */
function SkillPage({
	entry,
	busy,
	refusal,
	where,
	onBack,
	onRemove,
}: {
	entry: SkillEntry;
	busy: boolean;
	refusal: Refused | null;
	where: string | undefined;
	onBack(): void;
	onRemove(): void;
}) {
	const onDisk = entry.source === "gateway" || entry.source === "home";
	const facts = [entry.version !== undefined ? `release ${entry.version}` : undefined, entry.source === "home" ? (entry.offered === true ? "Available to teammates" : "Not available") : undefined].filter(Boolean);
	return (
		<FlatPage title={entry.name} onBack={onBack}>
			{/* Where it came from names the group, as its badge did. */}
			<FlatGroup title={skillSourceName(entry)} where={where}>
				{entry.invalid !== undefined ? (
					<p className="flat-prose text-danger">{entry.invalid}</p>
				) : (
					<p className="flat-prose selectable">{entry.description}</p>
				)}
				{facts.length > 0 && <p className="group-hint">{facts.join(" · ")}</p>}
				<ListRow title={entry.source === "builtin" ? "In each workspace" : "Folder"} detail={<span className="selectable font-mono">{entry.path}</span>}>
					{onDisk && <RowKey onClick={() => showPath(entry.path)}>Reveal</RowKey>}
				</ListRow>
				{entry.source === "gateway" && (
					<ListRow title="Remove" detail="Teammates given it lose it at their next start.">
						<RowKey danger disabled={busy} onClick={onRemove}>
							Remove
						</RowKey>
					</ListRow>
				)}
			</FlatGroup>
			{refusal !== null && <Refusal {...refusal} />}
		</FlatPage>
	);
}
