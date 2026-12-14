import { HOTLINE } from "../../agents";
import type { Persona, ScheduledJob } from "../../generated/contract";
import type { McpServer } from "../../mcp";
import { repeatsText } from "../Schedules";
import { mcpValue, skillValue } from "./GrantRows";

/*
 * The one line under each row of Settings' first page that opens a page:
 * what is set there, so the page rarely needs opening. Each is read from
 * what the window already holds, the teammate's roster record and the
 * room's jobs, and never asks the desk for more: opening Settings costs no
 * reads of its own for them. So the computer's line says whether it has
 * one, not whether it runs, and the secrets' line counts what is given,
 * not the cookies shared.
 */

/** The last segment of a path: the name a person knows the folder by. */
function folderName(path: string): string {
	const parts = path.split(/[\\/]+/).filter((part) => part !== "");
	return parts[parts.length - 1] ?? path;
}

/** The working folder by its name, or "Main workspace" for the one the desk made for it. */
export const workspaceName = (persona: Pick<Persona, "id" | "cwd">): string => (folderName(persona.cwd) === persona.id ? "Main workspace" : folderName(persona.cwd));

/** "Main workspace · 1 more": the working folder, and how many more it may read. */
export function foldersSummary(persona: Pick<Persona, "id" | "cwd" | "folders">): string {
	const more = persona.folders?.length ?? 0;
	return more > 0 ? `${workspaceName(persona)} · ${more} more` : workspaceName(persona);
}

/**
 * How far the teammate reaches, for the menu's profile: "Whole machine" for
 * Hotline Agent with that switch on (Permissions' words), else the folders
 * it works in as Folders' row says them ("Main workspace · 1 more"). Reach is
 * Hotline Agent's alone; a harness keeps its own access, and its folders are
 * still the ones it is handed. None when the record names no workspace.
 */
export function reachSummary(persona: Pick<Persona, "id" | "cwd" | "folders" | "reach" | "backendId">): string | undefined {
	if (persona.backendId === HOTLINE && persona.reach === "machine") return "Whole machine";
	if (persona.cwd.trim() === "") return undefined;
	return foldersSummary(persona);
}

/** "On" or "Off": whether it has a computer of its own. */
export const computerSummary = (persona: Pick<Persona, "computer">): string => (persona.computer?.enabled === true ? (persona.computer.workload ? "Space" : "On") : "Off");

/** "2 given", or "None given": the stored secrets it may use. */
export function secretsSummary(persona: Pick<Persona, "secretGrants" | "secrets">): string {
	const given = (persona.secretGrants ?? persona.secrets ?? []).length;
	return given === 0 ? "None given" : `${given} given`;
}

/** "MCP all · Skills none", in the words its Tools page's grants use; "MCP servers" in full ran past a 300px pane. */
export const toolsSummary = (persona: Pick<Persona, "mcpPolicy" | "skillPolicy">, servers: McpServer[]): string =>
	`MCP ${mcpValue(persona.mcpPolicy, servers)} · Skills ${skillValue(persona.skillPolicy)}`;

/** "Weekdays at 9:00 AM · 1 more": how often its first job runs, and how many others it has. */
export function schedulesSummary(jobs: readonly ScheduledJob[]): string {
	const [first, ...rest] = jobs;
	if (first === undefined) return "Nothing scheduled";
	return rest.length > 0 ? `${repeatsText(first)} · ${rest.length} more` : repeatsText(first);
}
