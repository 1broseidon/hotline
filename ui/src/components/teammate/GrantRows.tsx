import { useEffect, useState } from "react";
import type { McpPolicy, PolicyMode, SharedTool, SkillEntry, SkillPolicy } from "../../generated/contract";
import type { McpServer } from "../../mcp";
import { toolStates, useSpaceTools } from "../../spaceTools";
import { Picker } from "../../ui/Menu";
import { visibleWords } from "../deskWords";
import { wire } from "../../wire";
import { RowText } from "./rows";

/** The MCP servers it is given, as Settings' Tools row says them: "all", "none", or the servers ticked by name. */
export function mcpValue(policy: McpPolicy, servers: McpServer[], shared: SharedTool[] = []): string {
	const picked = servers.filter((server) => policy.serverIds.includes(server.id)).map((server) => server.name);
	const pickedShared = shared
		.filter((tool) => tool.policyId !== undefined && policy.serverIds.includes(tool.policyId))
		.map((tool) => visibleWords(tool.name));
	const names = [...picked, ...pickedShared];
	if (policy.mode === "all") return "all";
	if (policy.mode === "none") return "none";
	if (names.length > 0) return names.join(", ");
	return policy.serverIds.some((id) => id.startsWith("space:")) ? "selected" : "none picked";
}

/** The skills it is given, in the same words as the servers'. */
export function skillValue(policy: SkillPolicy): string {
	return policy.mode === "all" ? "all" : policy.mode === "none" ? "none" : policy.names.length === 0 ? "none picked" : policy.names.join(", ");
}

const GRANT_MODES: { id: PolicyMode; name: string; detail: string }[] = [
	{ id: "none", name: "None", detail: "Default for new teammates" },
	{ id: "some", name: "Selected", detail: "Only the servers ticked below" },
	{ id: "all", name: "All", detail: "Every gateway server, including ones added later" },
];

/**
 * Which of the app's servers this teammate is given: its Tools page's
 * first group, under the MCP servers label, the grant and then the ticks.
 * The list is kept when the mode is not `some`, so toggling back does not
 * lose the ticks.
 */
export function McpRows({
	personaId,
	policy,
	servers,
	disabled,
	onChange,
}: {
	personaId?: string;
	policy: McpPolicy;
	servers: McpServer[];
	disabled: boolean;
	onChange(policy: McpPolicy): void;
}) {
	const { view } = useSpaceTools(personaId ?? "");
	const shared =
		personaId !== undefined
			? (view?.shared.filter(
					(tool): tool is SharedTool & { policyId: string } =>
						tool.teammates.includes(personaId) && tool.policyId !== undefined,
				) ?? [])
			: [];
	const toggle = (id: string) => {
		const serverIds = policy.serverIds.includes(id)
			? policy.serverIds.filter((item) => item !== id)
			: [...policy.serverIds, id];
		onChange({ ...policy, serverIds });
	};

	// With no local or shared servers there is nothing to choose among: the list says so, and how to add one.
	if (servers.length === 0 && shared.length === 0)
		return (
			<p className="menu-empty">
				No servers yet
				<span className="menu-empty-more">Add one in Settings</span>
			</p>
		);
	return (
		<>
			<div className="group-row">
				<RowText title="Allowed" />
				<Picker
					value={policy.mode}
					choices={GRANT_MODES}
					placeholder="Allowed"
					label="Which MCP servers this teammate gets"
					disabled={disabled}
					onChange={(mode) => {
						if (mode !== policy.mode) onChange({ ...policy, mode: mode as PolicyMode });
					}}
				/>
			</div>
			{policy.mode === "some" && (
				<>
					{servers.map((server) => (
						<label key={server.id} className="group-row group-row-choice">
							<input
								type="checkbox"
								className="check"
								checked={policy.serverIds.includes(server.id)}
								disabled={disabled}
								onChange={() => toggle(server.id)}
							/>
							<RowText title={server.name} />
						</label>
					))}
					{shared.map((tool) => (
						<label key={tool.policyId} className="group-row group-row-choice">
							<input
								type="checkbox"
								className="check"
								checked={policy.serverIds.includes(tool.policyId)}
								disabled={disabled}
								onChange={() => toggle(tool.policyId)}
							/>
							<RowText
								title={visibleWords(tool.name)}
								value={`${visibleWords(tool.hostName)} · ${toolStates[tool.state]}`}
							/>
						</label>
					))}
				</>
			)}
		</>
	);
}

/**
 * The servers other desks in the Space share with this teammate, said
 * read-only: each teammate's local MCP policy decides which shared servers it
 * gets, so with MCP servers set to None it gets none of them either.
 */
export function SharedServerRows({ personaId, off }: { personaId: string; off: boolean }) {
	const { view } = useSpaceTools(personaId);
	const shared = view?.shared.filter((tool) => tool.teammates.includes(personaId)) ?? [];
	return shared.map((tool) => (
		<div key={`${tool.host}/${tool.id}`} className="group-row">
			<RowText title={visibleWords(tool.name)}
				value={off ? "Off while None" : `${visibleWords(tool.hostName)} · ${toolStates[tool.state]}`} />
		</div>
	));
}

const SKILL_GRANT_MODES: { id: PolicyMode; name: string; detail: string }[] = [
	{ id: "none", name: "None", detail: "Default for new teammates" },
	{ id: "some", name: "Selected", detail: "Only the skills ticked below" },
	{ id: "all", name: "All", detail: "Every available skill, including ones made available later" },
];

/**
 * Which of the offered skills — the gateway's, and the person's own that are
 * switched on under Settings → Skills — this teammate is given, drawn like
 * the MCP rows: the grant, then the ticks. Under them, what the teammate has
 * of its own: the built-ins every teammate carries and the skills it wrote
 * itself, read from its workspace when the Tools page opens, so a skill it
 * saved during the last turn is there.
 */
export function SkillRows({
	personaId,
	policy,
	disabled,
	onChange,
}: {
	personaId: string;
	policy: SkillPolicy;
	disabled: boolean;
	onChange(policy: SkillPolicy): void;
}) {
	const [entries, setEntries] = useState<SkillEntry[]>([]);

	useEffect(() => {
		let cancelled = false;
		void wire
			.command("skills.list", { personaId })
			.then((listed) => {
				if (!cancelled) setEntries(listed);
			})
			.catch(() => {});
		return () => {
			cancelled = true;
		};
	}, [personaId]);

	// The gateway's valid entries and the person's own switched on, one per
	// name: the gateway lists first, and a name it has is its own.
	const offered = entries
		.filter((one) => one.invalid === undefined && (one.source === "gateway" || (one.source === "home" && one.offered === true)))
		.filter((one, index, all) => all.findIndex((other) => other.name === one.name) === index);
	const own = entries.filter((one) => one.source === "workspace");
	const computer = entries.find((one) => one.source === "computer");
	const toggle = (name: string) => {
		const names = policy.names.includes(name) ? policy.names.filter((item) => item !== name) : [...policy.names, name];
		onChange({ ...policy, names });
	};

	return (
		<>
			<div className="group-row">
				<RowText title="Allowed" />
				<Picker
					value={policy.mode}
					choices={SKILL_GRANT_MODES}
					placeholder="Allowed"
					label="Which available skills this teammate may use"
					disabled={disabled}
					onChange={(mode) => {
						if (mode !== policy.mode) onChange({ ...policy, mode: mode as PolicyMode });
					}}
				/>
			</div>
			{policy.mode === "some" &&
				(offered.length === 0 ? (
					<p className="menu-empty">
						No skills available yet
						<span className="menu-empty-more">Switch one on in Settings</span>
					</p>
				) : (
					offered.map((entry) => (
						<label key={entry.name} className="group-row group-row-choice">
							<input
								type="checkbox"
								className="check"
								checked={policy.names.includes(entry.name)}
								disabled={disabled}
								onChange={() => toggle(entry.name)}
							/>
							<RowText title={entry.name} />
						</label>
					))
				))}
			{own.map((entry) => (
				<div key={entry.name} className="group-row">
					<span className="group-row-text">
						<span className="group-row-title">
							Its own<span className="text-ink-3"> · {entry.name}</span>
						</span>
						<span className={`group-row-detail${entry.invalid !== undefined ? " text-danger" : ""}`} style={{ whiteSpace: "normal" }}>
							{entry.invalid ?? entry.description}
						</span>
					</span>
				</div>
			))}
			{computer !== undefined && (
				<div className="group-row">
					<RowText title="Its computer" value={`${computer.name}, release ${computer.version ?? "unknown"}`} />
				</div>
			)}
		</>
	);
}
