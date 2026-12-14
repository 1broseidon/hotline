import { Fragment, useState } from "react";
import { activeDeskId } from "../../desks";
import type { DeskTeammate, LocalTool, SharedTool, SpaceToolGrant } from "../../generated/contract";
import type { McpServer } from "../../mcp";
import { toolStates, useSpaceTools } from "../../spaceTools";
import { Picker } from "../../ui/Menu";
import { wire } from "../../wire";
import { visibleWords } from "../deskWords";
import { Group } from "./Group";
import { EmptyRow, Footnote, Glyph, type GlyphState, Row, SwitchRow, TextKey } from "./Rows";
import type { TeamMember } from "./Tools";

const glyphs: Record<SharedTool["state"], GlyphState> = { ready: "on", offline: "off", signIn: "warn", needsUpdate: "warn" };

const who = (row: SpaceToolGrant | DeskTeammate) => JSON.stringify([row.deskId, row.personaId]);
const identity = (row: DeskTeammate) => JSON.stringify([who(row), row.stamp]);

function names(list: string[]): string {
	return list.length <= 2 ? list.join(" and ") : `${list.slice(0, -1).join(", ")} and ${list.at(-1)}`;
}

/**
 * Settings → Tools, the Space's part: this desk's servers, each shared or
 * not, and under a shared one the teammates on other desks chosen for it;
 * then the servers other desks share with teammates here. Sharing shows a
 * server to the Space and chooses nobody. Not drawn outside a Space.
 */
export function SpaceToolsGroups({ servers, team }: { servers: McpServer[]; team: readonly TeamMember[] }) {
	const standing = JSON.stringify([activeDeskId(), servers.map((one) => [one.id, one.name])]);
	const { view, refresh } = useSpaceTools(standing);
	const [busy, setBusy] = useState(false);
	const [problem, setProblem] = useState("");
	if (!view) return null;
	const space = visibleWords(view.space);
	const change = async (save: () => Promise<unknown>) => {
		if (busy) return;
		setBusy(true);
		try {
			await save();
			setProblem("");
		} catch (error) {
			setProblem(error instanceof Error ? error.message : String(error));
		} finally {
			await refresh();
			setBusy(false);
		}
	};
	const sharedCount = view.local.filter((tool) => tool.id).length;
	const local = (tool: LocalTool) => {
		const name = visibleWords(tool.name);
		const shareId = tool.id;
		const signIn = shareId && tool.state !== "ready";
		const chosen = tool.grants.map((grant) => visibleWords(grant.name));
		const detail = !shareId ? undefined : signIn ? `${toolStates[tool.state]} on this desk` : chosen.length ? `For ${names(chosen)}` : "Choose teammates";
		const open = view.choices.filter((choice) => !tool.grants.some((grant) => who(grant) === who(choice)));
		return (
			<Fragment key={tool.server}>
				<SwitchRow
					glyph={signIn ? <Glyph state="warn" label={toolStates[tool.state]} /> : undefined}
					title={name}
					detail={detail}
					tone={signIn ? "warn" : undefined}
					label={`Share ${name} with ${space}`}
					checked={!!shareId}
					disabled={busy}
					onChange={(shared) => void change(() => wire.command("spaces.shareTool", { server: tool.server, shared }))}
				/>
				{shareId && tool.grants.map((grant) => {
					const person = visibleWords(grant.name);
					return (
						<Row kid key={grant.id} title={person} tag={visibleWords(grant.deskName)} detail={grant.live ? undefined : "Unavailable"} dim={!grant.live}>
							<TextKey danger label={`Stop sharing ${name} with ${person}`} disabled={busy}
								onClick={() => void change(() => wire.command("spaces.revokeTool", { grant: grant.id }))}>Remove</TextKey>
						</Row>
					);
				})}
				{shareId && (
					<Row kid title="Add teammate">
						<Picker updown label={`Add a teammate to ${name}`} placeholder={open.length ? "Choose" : "None available"}
							disabled={busy || !open.length} value=""
							choices={open.map((choice) => ({ id: identity(choice), name: visibleWords(choice.name), group: visibleWords(choice.deskName) }))}
							onChange={(id) => {
								const teammate = open.find((choice) => identity(choice) === id);
								if (teammate) void change(() => wire.command("spaces.grantTool", { tool: shareId, teammate }));
							}} />
					</Row>
				)}
			</Fragment>
		);
	};
	const nameOf = (id: string) => visibleWords(team.find((one) => one.id === id)?.name ?? id);
	const other = (tool: SharedTool) => {
		const chosen = tool.teammates.map(nameOf);
		const detail = tool.state !== "ready" ? toolStates[tool.state] : chosen.length ? `For ${names(chosen)}` : "Not shared with teammates here";
		return (
			<Row key={`${tool.host}/${tool.id}`} glyph={<Glyph state={glyphs[tool.state]} label={toolStates[tool.state]} />}
				title={visibleWords(tool.name)} tag={visibleWords(tool.hostName)} detail={detail}
				tone={tool.state === "signIn" || tool.state === "needsUpdate" ? "warn" : undefined} dim={!chosen.length} />
		);
	};
	return (
		<>
			<Group title={`Shared in ${space}`} count={sharedCount || undefined}>
				{problem && <Footnote tone="danger">{problem}</Footnote>}
				{view.local.length === 0 ? <EmptyRow>No servers to share</EmptyRow> : view.local.map(local)}
				<Footnote>Shared servers run on this desk, with its sign-ins. Only teammates you add can use them.</Footnote>
			</Group>
			{view.shared.length > 0 && (
				<Group title="From other desks" count={view.shared.length}>
					{view.shared.map(other)}
				</Group>
			)}
		</>
	);
}
