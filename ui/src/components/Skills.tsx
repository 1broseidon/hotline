import { useCallback, useEffect, useState } from "react";
import type { SkillEntry } from "../generated/contract";
import { chooseFolder, showPath } from "../serverFiles";
import { useRoomSettings } from "../room";
import { Refusal, refused, type Refused } from "../ui/Refusal";
import { wire } from "../wire";
import { Group, type Scope } from "./settings/Group";
import { SettingsPage } from "./settings/Page";
import { AddRow, EmptyRow, Footnote, Glyph, MoreKey, OpenRow, RemoveFoot, Row, SplitRow, Switch, TextKey } from "./settings/Rows";

/** Where the person's own skills are read from when the room does not say. */
const STANDARD_FOLDER = "~/.agents/skills";
const FOLDER_FAILED = "Couldn't change folder";

/** One word for where a skill came from, as the row's second line says it. */
function skillSourceName(entry: SkillEntry): string {
	switch (entry.source) {
		case "builtin":
			return "Built in";
		case "gateway":
			return "Copied in";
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

	const relist = useCallback(() => wire.command("skills.list", {}).then(setEntries), []);
	const refresh = useCallback(() => {
		void relist().catch((error: unknown) => setRefusal(refused("Couldn't list skills", error)));
	}, [relist]);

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
			// Part of the work may have landed before the refusal (Make all
			// available offers one skill at a time), so the list is read again
			// to show it. A list that cannot be read either leaves the refusal
			// said, not its own.
			void relist().catch(() => {});
		} finally {
			setBusy(false);
		}
	};

	const add = async () => {
		const path = await chooseFolder(undefined, "Choose a skill folder");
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
		const path = await chooseFolder(undefined, "Choose the skills folder");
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

	// A skill that is not one needs the person: it stands first.
	const home = entries.filter((one) => one.source === "home").sort((a, b) => Number(b.invalid !== undefined) - Number(a.invalid !== undefined));
	const builtins = entries.filter((one) => one.source === "builtin");
	const gateway = entries.filter((one) => one.source === "gateway");
	const available = entries.filter((one) => one.invalid === undefined && (one.source !== "home" || one.offered === true)).length;
	const broken = entries.filter((one) => one.invalid !== undefined).length;
	const offerable = home.some((one) => one.invalid === undefined && one.offered !== true);

	// The list, the folder and what is offered are the desk's (`skills.*`,
	// `settings.update` on the active desk).
	return (
		<SettingsPage title="Skills" meta={`${available} available${broken > 0 ? ` · ${broken} broken` : ""}`} scope={scope?.desk} onBack={onBack}>
			<Group title="Folder">
				<Row title="Location" detail={<span className="set-mono selectable">{skillsHome ?? STANDARD_FOLDER}</span>} tip={skillsHome ?? STANDARD_FOLDER}>
					{skillsHome !== null ? (
						<MoreKey
							label="Skills folder"
							entries={[
								{ kind: "item", id: "change", text: "Change…", disabled: busy, onSelect: () => void changeFolder() },
								{ kind: "item", id: "default", text: "Use default", disabled: busy, onSelect: () => void standardFolder() },
							]}
						/>
					) : (
						<TextKey disabled={busy} onClick={() => void changeFolder()}>
							Change…
						</TextKey>
					)}
				</Row>
			</Group>
			<Group
				title="Your skills"
				count={home.length}
				action={
					offerable ? (
						<TextKey disabled={busy} onClick={() => void offerAll()}>
							Make all available
						</TextKey>
					) : undefined
				}
			>
				{home.length === 0 ? (
					<EmptyRow>Nothing there yet</EmptyRow>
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
				<Footnote>Allowed per teammate</Footnote>
			</Group>
			<Group title="From other folders" count={gateway.length}>
				{gateway.map((entry) => (
					<SkillRow key={entry.name} entry={entry} onOpen={() => setOpen(`${entry.source}:${entry.name}`)} />
				))}
				<AddRow label="Add a skill folder" disabled={busy} onAdd={() => void add()} />
				<Footnote>Copied in · offered to all</Footnote>
			</Group>
			<Group title="Built in" count={builtins.length}>
				{builtins.map((entry) => (
					<SkillRow key={entry.name} entry={entry} onOpen={() => setOpen(`${entry.source}:${entry.name}`)} />
				))}
				<Footnote>Every teammate has these</Footnote>
			</Group>
			{refusal !== null && <Refusal {...refusal} />}
		</SettingsPage>
	);
}

/** A skill's line: what it is for, without the sentence's period; what is wrong, short. */
function skillLine(entry: SkillEntry): string {
	if (entry.invalid !== undefined) return /SKILL\.md/.test(entry.invalid) ? "Missing skill file" : entry.invalid.replace(/\.$/, "");
	return entry.description.replace(/\.$/, "");
}

function SkillRow({ entry, onOpen }: { entry: SkillEntry; onOpen(): void }) {
	const broken = entry.invalid !== undefined;
	return (
		<OpenRow
			glyph={broken ? <Glyph state="broken" /> : undefined}
			mono
			title={entry.name}
			tag={entry.version}
			detail={skillLine(entry)}
			tip={entry.invalid ?? entry.description}
			tone={broken ? "danger" : undefined}
			onOpen={onOpen}
		/>
	);
}

/** One of the person's own: the words open its page, the switch offers it. An entry that is not a skill has no switch, only its reason. */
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
	if (entry.invalid !== undefined) return <SkillRow entry={entry} onOpen={onOpen} />;
	return (
		<SplitRow mono title={entry.name} detail={skillLine(entry)} tip={entry.description} label={`${entry.name} details`} onOpen={onOpen}>
			<Switch label={`Offer ${entry.name} to teammates`} checked={entry.offered === true} disabled={busy} onChange={onOffer} />
		</SplitRow>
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
	const meta = [
		skillSourceName(entry),
		entry.version,
		entry.invalid !== undefined ? "broken" : entry.source === "home" ? (entry.offered === true ? "available" : "not offered") : undefined,
	]
		.filter(Boolean)
		.join(" · ");
	return (
		<SettingsPage title={entry.name} back={{ label: "Skills", onBack }} meta={meta} scope={where}>
			<Group title="What it does">
				<div className="set-block">
					{entry.invalid !== undefined ? (
						<p className="set-prose text-danger">{entry.invalid}</p>
					) : (
						<p className="set-prose selectable">{entry.description}</p>
					)}
				</div>
			</Group>
			<Group title="Where">
				{/* A path is the row's second line, in mono, under its name; its key at the right, as everywhere a path is shown. */}
				<Row title={entry.source === "builtin" ? "In each workspace" : "Folder"} detail={<span className="set-mono selectable">{entry.path}</span>} tip={entry.path}>
					{onDisk && <TextKey onClick={() => showPath(entry.path)}>Reveal</TextKey>}
				</Row>
			</Group>
			{refusal !== null && <Refusal {...refusal} />}
			{entry.source === "gateway" && (
				<RemoveFoot label="Remove skill" question={`Remove ${entry.name}?`} detail="Teammates lose it" note="Gone at next start" busy={busy} onRemove={onRemove} />
			)}
		</SettingsPage>
	);
}
