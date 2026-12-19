import { Fragment, useState } from "react";
import { activeDeskId } from "../../desks";
import type { LocalTool, SharedTool } from "../../generated/contract";
import type { McpServer } from "../../mcp";
import { toolStates, useSpaceTools } from "../../spaceTools";
import { wire } from "../../wire";
import { visibleWords } from "../deskWords";
import { Group } from "./Group";
import { EmptyRow, Footnote, Glyph, type GlyphState, Row, SwitchRow } from "./Rows";

const glyphs: Record<SharedTool["state"], GlyphState> = { ready: "on", offline: "off", signIn: "warn", needsUpdate: "warn" };

/**
 * Settings → Tools, the Space's part: each local MCP server has a single
 * "Share with Space" switch (`spaces.shareTool`), and each teammate's local
 * `mcpPolicy` decides access. Servers other desks share are listed below.
 * Not drawn outside a Space.
 */
export function SpaceToolsGroups({ servers }: { servers: McpServer[] }) {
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
		const detail = !shareId ? undefined : signIn ? `${toolStates[tool.state]} on this desk` : "Shared with Space";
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
			</Fragment>
		);
	};
	const other = (tool: SharedTool) => {
		const detail = tool.state !== "ready" ? toolStates[tool.state] : "Governed by MCP policy";
		return (
			<Row key={`${tool.host}/${tool.id}`} glyph={<Glyph state={glyphs[tool.state]} label={toolStates[tool.state]} />}
				title={visibleWords(tool.name)} tag={visibleWords(tool.hostName)} detail={detail}
				tone={tool.state === "signIn" || tool.state === "needsUpdate" ? "warn" : undefined} />
		);
	};
	return (
		<>
			<Group title={`Shared in ${space}`} count={sharedCount || undefined}>
				{problem && <Footnote tone="danger">{problem}</Footnote>}
				{view.local.length === 0 ? <EmptyRow>No servers to share</EmptyRow> : view.local.map(local)}
				<Footnote>Shared servers run on this desk, with its sign-ins. Each teammate’s MCP policy decides access</Footnote>
			</Group>
			{view.shared.length > 0 && (
				<Group title="From other desks" count={view.shared.length}>
					{view.shared.map(other)}
				</Group>
			)}
		</>
	);
}
