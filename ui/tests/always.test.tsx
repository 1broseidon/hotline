import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test";
import type { Root } from "react-dom/client";
import type { AlwaysGrant, McpPolicy, Persona, PersonaSaved, SessionInfo } from "../src/generated/contract";
import type { RosterEntry } from "../src/wire";
import { installDom } from "./dom";

// Rendering needs the shell's platform and motion preference, not a live desk.
Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false }) } });
const { Teammate } = await import("../src/components/Teammate");
const { asksOnceLine, footingName, toldLine } = await import("../src/components/teammate/Always");
const { newServerLine } = await import("../src/components/settings/Tools");
const { wire } = await import("../src/wire");
const { replaceDesks } = await import("../src/desks");

const backends = [
	{ id: "hotline", name: "Hotline Agent", description: "" },
	{ id: "claude-acp", name: "Claude Code", description: "" },
	{ id: "codex-acp", name: "Codex", description: "" },
];

describe("the words an Always is said in", () => {
	test("a footing is named by its agent, or by Whole machine", () => {
		expect(footingName("claude-acp", backends)).toBe("Claude Code");
		expect(footingName("hotline", backends)).toBe("Hotline Agent");
		expect(footingName("hotline+machine", backends)).toBe("Whole machine");
		expect(footingName("gone-acp", backends)).toBe("gone-acp");
	});

	test("a move where some senders are not allowed names who will ask once, and says nothing otherwise", () => {
		expect(asksOnceLine(["Pork Chop", "Honey"], "On Antigravity", "The Dude")).toBe(
			"On Antigravity, Pork Chop and Honey will ask once before handing The Dude work.",
		);
		expect(asksOnceLine([], "On Antigravity", "The Dude")).toBeNull();
	});

	test("growing access while an Always is in force says who hands the teammate work, and what now", () => {
		const names: Record<string, string> = { pork: "Pork Chop", honey: "Honey" };
		const nameOf = (id: string) => names[id] ?? id;
		expect(toldLine({ senders: ["pork", "honey"], grew: "secret" }, nameOf, "The Dude")).toBe(
			"Pork Chop and Honey hand The Dude work without asking. That now includes this login.",
		);
		expect(toldLine({ senders: ["pork"], grew: "mcpServer" }, nameOf, "The Dude")).toBe(
			"Pork Chop hands The Dude work without asking. That now includes this tool server.",
		);
	});

	test("a desk-wide tool server names each teammate granted all that takes work unasked", () => {
		const always: AlwaysGrant[] = [{ from: "pork", footings: ["hotline"], inForce: true }];
		const paused: AlwaysGrant[] = [{ from: "pork", footings: ["claude-acp"], inForce: false }];
		const all: McpPolicy = { mode: "all", serverIds: [] };
		expect(
			newServerLine([
				{ id: "dude", name: "The Dude", mcpPolicy: all, always },
				{ id: "honey", name: "Honey", mcpPolicy: all, always },
				{ id: "walter", name: "Walter", mcpPolicy: { mode: "some", serverIds: [] }, always },
				{ id: "donny", name: "Donny", mcpPolicy: all, always: paused },
			]),
		).toBe("The Dude and Honey take work from teammates without asking. That now includes this tool server.");
		expect(newServerLine([{ id: "donny", name: "Donny", mcpPolicy: all, always: paused }])).toBeNull();
	});
});

const session: SessionInfo = {
	personaId: "ada", state: "idle", contextRestored: false, models: [], modes: [], configs: [], slashCommands: [],
	capabilities: { activeInput: false, loadSession: false, resume: false, fork: false, mcpHttp: false, image: false, additionalDirectories: false },
};
const persona: Persona = {
	id: "ada", name: "Ada", goal: "", backendId: "hotline", cwd: "/work/ada", reach: "workspace",
	folders: [{ path: "/srv/notes", writable: false }],
	mcpPolicy: { mode: "none", serverIds: [] }, skillPolicy: { mode: "none", names: [] },
	backgroundWork: false, sessionCheckpoints: [], createdAt: 1, updatedAt: 1,
};
const entry = (who: Persona, always?: AlwaysGrant[]): RosterEntry => ({
	persona: who,
	session: { ...session, personaId: who.id },
	waiting: false,
	drawing: false,
	...(always !== undefined ? { always } : {}),
});
const bob: Persona = { ...persona, id: "bob", name: "Bob", folders: [] };
const cy: Persona = { ...persona, id: "cy", name: "Cy", folders: [] };

class NoResize {
	observe() {}
	unobserve() {}
	disconnect() {}
}

type Call = { cmd: string; params: Record<string, unknown> };
let calls: Call[];
let saved: PersonaSaved;
let act: typeof import("react").act;
let root: Root;
let container: HTMLDivElement;
let restores: (() => void)[];
let teardown: () => Promise<void>;

beforeEach(async () => {
	restores = [];
	({ teardown } = installDom({ ResizeObserver: NoResize }));
	replaceDesks([{ id: "local", name: "This computer", kind: "local", origin: "", token: "" }]);
	calls = [];
	saved = { ...persona, allowedSenders: [] };
	const command = spyOn(wire, "command").mockImplementation((async (cmd: string, params: Record<string, unknown>) => {
		calls.push({ cmd, params });
		if (cmd === "persona.update") return saved;
		if (cmd === "collaboration.revoke") return null;
		if (cmd === "backends.list") return backends;
		if (cmd === "secrets.list") return [];
		if (cmd === "secrets.services") return [];
		if (cmd === "computer.status") return { state: "absent" };
		return [];
	}) as typeof wire.command);
	restores.push(() => command.mockRestore());
	act = (await import("react")).act;
	const { createRoot } = await import("react-dom/client");
	container = document.createElement("div");
	document.body.append(container);
	root = createRoot(container);
});

afterEach(async () => {
	await act(async () => root.unmount());
	replaceDesks([]);
	for (const restore of restores.reverse()) restore();
	await teardown();
});

async function mount(who: Persona, always: AlwaysGrant[]) {
	const roster = [entry(who, always), entry(bob), entry(cy)];
	await act(async () => {
		root.render(<Teammate persona={who} session={session} jobs={[]} roster={roster} focusSchedules={false} onOpenInbox={() => {}} onDeleted={() => {}} />);
	});
}

const section = (heading: string) => [...container.querySelectorAll("section")].find((node) => node.querySelector("h3")?.textContent === heading);
const button = (within: Element, label: string) => [...within.querySelectorAll("button")].filter((node) => node.textContent === label);

test("Collaboration lists each Always with what it covers, marks a paused one, and Revoke takes one direction away", async () => {
	await mount(persona, [
		{ from: "bob", footings: ["hotline", "hotline+machine"], inForce: true },
		{ from: "cy", footings: ["hotline+machine"], inForce: false },
	]);
	const permissions = section("Permissions")!;
	expect(permissions.textContent).toContain("Collaboration · Bob, Cy");
	const fold = [...permissions.querySelectorAll<HTMLButtonElement>("[aria-expanded]")].find((node) => node.textContent?.includes("Collaboration"))!;
	await act(async () => fold.click());
	expect(permissions.textContent).toContain("Bob · On Hotline Agent, Whole machine");
	expect(permissions.textContent).toContain("Cy · On Whole machine · paused on Hotline Agent");
	const revokes = button(permissions, "Revoke");
	expect(revokes.length).toBe(2);
	await act(async () => revokes[1]!.click());
	expect(calls.at(-1)).toEqual({ cmd: "collaboration.revoke", params: { from: "cy", to: "ada" } });
	expect(calls.some((call) => call.cmd === "persona.update"), "Revoke never writes a list").toBe(false);
});

test("a change that grows access while an Always is in force says so under the change, with the way to Collaboration", async () => {
	saved = { ...persona, allowedSenders: [], folders: [{ path: "/srv/notes", writable: true }], told: { senders: ["bob"], grew: "folder" } };
	await mount(persona, [{ from: "bob", footings: ["hotline"], inForce: true }]);
	const folders = section("Folders")!;
	const canEdit = [...folders.querySelectorAll("label")].find((node) => node.textContent?.includes("Can edit"))!.querySelector("input")!;
	await act(async () => canEdit.click());
	expect(calls.at(-1)?.cmd).toBe("persona.update");
	expect(folders.textContent).toContain("Bob hands Ada work without asking. That now includes this folder.");
	await act(async () => button(folders, "Collaboration")[0]!.click());
	expect(section("Permissions")!.textContent).toContain("Bob · On Hotline Agent");

	// Nothing told, nothing said.
	saved = { ...persona, allowedSenders: [] };
	await act(async () => canEdit.click());
	expect(folders.textContent).not.toContain("without asking");
});

test("Whole machine turned on names who will ask once there, and nothing when every Always covers it", async () => {
	await mount(persona, [{ from: "bob", footings: ["hotline"], inForce: true }]);
	const permissions = section("Permissions")!;
	const machine = [...permissions.querySelectorAll("label, .group-row")].find((node) => node.textContent?.includes("Whole machine"))!.querySelector("input")!;
	await act(async () => machine.click());
	expect(calls.at(-1)).toEqual({ cmd: "persona.update", params: { id: "ada", patch: { reach: "machine" } } });
	await mount({ ...persona, reach: "machine" }, [{ from: "bob", footings: ["hotline"], inForce: false }]);
	expect(section("Permissions")!.textContent).toContain("With Whole machine on, Bob will ask once before handing Ada work.");
	await mount({ ...persona, reach: "machine" }, [{ from: "bob", footings: ["hotline", "hotline+machine"], inForce: true }]);
	expect(section("Permissions")!.textContent).not.toContain("will ask once");
});
