import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import { act } from "react";
import type { Root } from "react-dom/client";
import type { DeskTeammate, SpaceTools } from "../src/generated/contract";
import type { McpServer } from "../src/mcp";
import { installDom } from "./dom";

const observer = { ResizeObserver: class { observe() {} unobserve() {} disconnect() {} } };
const boot = installDom(observer);
const { createRoot } = await import("react-dom/client");
const { ToolsSection } = await import("../src/components/settings/Tools");
const { SharedServerRows } = await import("../src/components/teammate/GrantRows");
const { wire } = await import("../src/wire");
await boot.teardown();

const linear: McpServer = { id: "linear", type: "http", name: "Linear", url: "https://mcp.linear.app/mcp", auth: { mode: "none" } };
const cleo: DeskTeammate = { deskId: "beastie", deskName: "Beastie", personaId: "cleo", name: "Cleo", stamp: "first" };
const SHARED = "4f7f2a9e-3c55-4a43-9e0b-6f0a3e1d2c11";

let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;
let restore: () => void;
let sent: { cmd: string; params: unknown }[];
let view: SpaceTools | null;

/** The desk's side of the four commands, as the core answers them. */
function desk(cmd: string, params: Record<string, unknown>) {
	if (cmd === "websearch.status") return { providers: [] };
	if (cmd.startsWith("spaces.") && cmd !== "spaces.tools") sent.push({ cmd, params });
	if (!view) throw new Error("Join a Space to share tools.");
	const tool = view.local[0]!;
	if (cmd === "spaces.shareTool") {
		tool.id = params["shared"] ? SHARED : null;
		if (!params["shared"]) tool.grants = [];
	}
	if (cmd === "spaces.grantTool") {
		const grant = { id: "grant", deskId: cleo.deskId, personaId: cleo.personaId, name: cleo.name, deskName: cleo.deskName, live: true };
		tool.grants = [grant];
		return grant;
	}
	if (cmd === "spaces.revokeTool") tool.grants = [];
	return cmd === "spaces.tools" ? structuredClone(view) : null;
}

beforeEach(() => {
	({ teardown } = installDom(observer));
	sent = [];
	view = {
		space: "dfam", root: "root", here: "studio",
		local: [{ server: "linear", name: "Linear", state: "ready", grants: [] }],
		shared: [], choices: [cleo],
	};
	const command = spyOn(wire, "command").mockImplementation((async (cmd: string, params: Record<string, unknown>) => desk(cmd, params)) as unknown as typeof wire.command);
	restore = () => command.mockRestore();
	container = document.createElement("div");
	document.body.append(container);
	root = createRoot(container);
});

afterEach(async () => {
	await act(async () => root.unmount());
	restore();
	await teardown();
});

const settle = () => act(async () => { await new Promise((resolve) => setTimeout(resolve, 0)); });

async function show() {
	await act(async () => root.render(<ToolsSection servers={[linear]} team={[{ id: "cleo", name: "Cleo" }, { id: "ada", name: "Ada" }]} />));
	await settle();
}

/** A row of the Space's groups, by its name. */
function row(name: string): HTMLElement | undefined {
	return [...container.querySelectorAll<HTMLElement>('section[aria-label="Shared in dfam"] .set-row, section[aria-label="From other desks"] .set-row')].find((one) => one.querySelector(".set-row-name")?.textContent === name);
}

async function press(label: string) {
	const button = [...document.querySelectorAll("button")].find((b) => b.getAttribute("aria-label") === label || (b.getAttribute("role") === "menuitem" && b.textContent?.includes(label)));
	if (!button) throw new Error(`Missing ${label} in ${document.body.textContent}`);
	await act(async () => button.click());
	await settle();
}

const share = () => container.querySelector<HTMLInputElement>('input[aria-label="Share Linear with dfam"]')!;

test("sharing shows a server to the Space and chooses nobody; each teammate is added and removed by name", async () => {
	await show();
	expect(container.textContent).toContain("Shared in dfam");
	expect(share().checked).toBe(false);
	expect(container.textContent).not.toContain("Add teammate");
	await act(async () => share().click());
	await settle();
	expect(sent).toEqual([{ cmd: "spaces.shareTool", params: { server: "linear", shared: true } }]);
	expect(share().checked).toBe(true);
	expect(container.textContent).toContain("Choose teammates");
	await press("Add a teammate to Linear");
	await press("Cleo");
	expect(sent.at(-1)).toEqual({ cmd: "spaces.grantTool", params: { tool: SHARED, teammate: cleo } });
	expect(container.textContent).toContain("For Cleo");
	expect(row("Cleo")?.dataset["kid"]).toBe("true");
	await press("Stop sharing Linear with Cleo");
	expect(sent.at(-1)).toEqual({ cmd: "spaces.revokeTool", params: { grant: "grant" } });
	expect(row("Cleo")).toBeUndefined();
});

test("a refusal is said under the group, and a server signed out here says so on its row", async () => {
	view!.local[0] = { ...view!.local[0]!, id: SHARED, state: "signIn" };
	await show();
	expect(row("Linear")?.querySelector(".set-row-detail")?.textContent).toBe("Sign in on this desk");
	const command = wire.command as unknown as { mockImplementationOnce(f: unknown): void };
	command.mockImplementationOnce(async () => { throw new Error("Share this desktop’s servers from the desktop itself."); });
	await act(async () => share().click());
	await settle();
	expect(container.textContent).toContain("Share this desktop’s servers from the desktop itself.");
	expect(share().checked).toBe(true);
});

test("other desks' servers name their desk and say one state, and who here they are for", async () => {
	view!.shared = [
		{ id: SHARED, name: "Search", host: "studio", hostName: "Studio", state: "ready", teammates: ["cleo", "ada"] },
		{ id: "b", name: "Search", host: "mini", hostName: "Mini", state: "offline", teammates: ["cleo"] },
		{ id: "c", name: "Figma", host: "mini", hostName: "Mini", state: "needsUpdate", teammates: [] },
	];
	await show();
	const rows = [...container.querySelectorAll<HTMLElement>('section[aria-label="From other desks"] .set-row')];
	expect(rows.map((one) => [one.querySelector(".set-row-name")?.textContent, one.querySelector(".set-tag")?.textContent, one.querySelector(".set-row-detail")?.textContent])).toEqual([
		["Search", "Studio", "For Cleo and Ada"],
		["Search", "Mini", "Offline"],
		["Figma", "Mini", "Needs update"],
	]);
});

test("outside a Space the Space's part of Tools is not drawn", async () => {
	view = null;
	await show();
	expect(container.textContent).toContain("MCP servers");
	expect(container.textContent).not.toContain("Shared in");
	expect(container.textContent).not.toContain("From other desks");
});

test("a teammate's page lists what other desks share with it, off while its MCP servers are None", async () => {
	view!.shared = [
		{ id: SHARED, name: "Search", host: "studio", hostName: "Studio", state: "ready", teammates: ["cleo"] },
		{ id: "b", name: "Figma", host: "mini", hostName: "Mini", state: "ready", teammates: ["ada"] },
	];
	await act(async () => root.render(<div className="grouped"><SharedServerRows personaId="cleo" off={false} /></div>));
	await settle();
	expect(container.textContent).toBe("Search · Studio · Ready");
	await act(async () => root.render(<div className="grouped"><SharedServerRows personaId="cleo" off /></div>));
	await settle();
	expect(container.textContent).toBe("Search · Off while None");
});
