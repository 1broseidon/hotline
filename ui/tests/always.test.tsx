import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test";
import { useState } from "react";
import type { Root } from "react-dom/client";
import type { AlwaysGrant, McpPolicy, Persona, PersonaSaved, SessionInfo } from "../src/generated/contract";
import type { MenuPage } from "../src/menu";
import type { RosterEntry } from "../src/wire";
import { installDom } from "./dom";

// Rendering needs the shell's platform and motion preference, not a live desk.
Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false }) } });
const { Teammate } = await import("../src/components/Teammate");
const { MenuPageView } = await import("../src/components/MenuPages");
const { pageBack } = await import("../src/menu");
const { asksOnceLine, footingName, namesSaid, sendersListed, toldLine } = await import("../src/components/teammate/Always");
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

	test("the fold counts past two senders, and one no longer on its desk reads in lower case inside a sentence", () => {
		expect(sendersListed(["Goldie", "Huck"])).toBe("Goldie, Huck");
		expect(sendersListed(["Goldie", "Huck", "Lou on grizzly", "A teammate no longer on grizzly"])).toBe("Goldie, Huck +2");
		expect(namesSaid(["Goldie", "A teammate no longer on grizzly"])).toBe("Goldie and a teammate no longer on grizzly");
		expect(namesSaid(["A teammate no longer on grizzly"])).toBe("A teammate no longer on grizzly");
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
		).toBe("Also reached unasked via The Dude and Honey");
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
/** What the desk says of its links: none, unless a test links grizzly. */
let linksAnswer: unknown[];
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
	linksAnswer = [];
	saved = { ...persona, allowedSenders: [] };
	const command = spyOn(wire, "command").mockImplementation((async (cmd: string, params: Record<string, unknown>) => {
		calls.push({ cmd, params });
		if (cmd === "persona.update") return saved;
		if (cmd === "collaboration.revoke") return null;
		if (cmd === "desks.links") return linksAnswer;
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
		root.render(<Teammate persona={who} jobs={[]} roster={roster} onSection={() => {}} onOpenInbox={() => {}} onDeleted={() => {}} />);
	});
}

/** A page of the menu as the window holds it: the page in its state, Back as `pageBack` says, the first roster row its teammate. */
function Pane({ roster, first }: { roster: RosterEntry[]; first: MenuPage }) {
	const [page, setPage] = useState<MenuPage | null>(first);
	if (page === null) return null;
	return (
		<MenuPageView page={page} entry={roster[0]!} roster={roster} jobs={[]} models={[]} onPage={(next) => next.kind === "settings" && setPage(next)} onBack={() => setPage(pageBack(page))}
			onSaid={() => {}} onProviders={() => {}} onOpenThread={() => {}} onOpenTeammateThread={() => {}} onFollowUp={() => {}} onGoToCard={() => {}} onAskLoop={() => {}} onDeleted={() => {}} />
	);
}
async function mountPage(who: Persona, always: AlwaysGrant[], first: MenuPage) {
	await act(async () => root.render(<Pane roster={[entry(who, always), entry(bob), entry(cy)]} first={first} />));
}
const page = () => container.querySelector(".menu-page")!;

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
	// Paused says so first, so the narrowest pane never cuts it off the end.
	expect(permissions.textContent).toContain("Cy · Paused · given on Whole machine");
	expect(permissions.querySelectorAll(".always-row")).toHaveLength(2);
	const revokes = button(permissions, "Revoke");
	expect(revokes.length).toBe(2);
	await act(async () => revokes[1]!.click());
	expect(calls.at(-1)).toEqual({ cmd: "collaboration.revoke", params: { from: "cy", to: "ada" } });
	expect(calls.some((call) => call.cmd === "persona.update"), "Revoke never writes a list").toBe(false);
	// One quiet line says what the Revoke did.
	expect(permissions.querySelector(".group-hint")?.textContent).toBe("Cy will ask before handing Ada work.");
});

test("a change that grows access while an Always is in force says so under the change, with the way to Collaboration", async () => {
	saved = { ...persona, allowedSenders: [], folders: [{ path: "/srv/notes", writable: true }], told: { senders: ["bob"], grew: "folder" } };
	// Folders is a page of its own under Settings: the line is said there, under the list it changed.
	await mountPage(persona, [{ from: "bob", footings: ["hotline"], inForce: true }], { kind: "settings", section: "folders" });
	const canEdit = () => [...page().querySelectorAll("label")].find((node) => node.textContent?.includes("Can edit"))!.querySelector("input")!;
	await act(async () => canEdit().click());
	expect(calls.at(-1)?.cmd).toBe("persona.update");
	expect(page().getAttribute("aria-label")).toBe("Ada's folders");
	expect(page().textContent).toContain("Bob hands Ada work without asking. That now includes this folder.");
	// Its key opens Settings' first page on Permissions › Collaboration, open and with the focus.
	await act(async () => button(page(), "Collaboration")[0]!.click());
	expect(page().getAttribute("aria-label")).toBe("Ada's settings");
	expect(section("Permissions")!.textContent).toContain("Bob · On Hotline Agent");
	expect(document.activeElement?.textContent).toContain("Collaboration");
	expect(document.activeElement?.getAttribute("aria-expanded")).toBe("true");

	// Nothing told, nothing said.
	await act(async () => [...page().querySelectorAll<HTMLButtonElement>("button.menu-row")].find((row) => row.textContent?.includes("Folders"))!.click());
	saved = { ...persona, allowedSenders: [] };
	await act(async () => canEdit().click());
	expect(calls.at(-1)?.cmd).toBe("persona.update");
	expect(page().textContent).not.toContain("without asking");
});

test("a sender on a linked desk is named by its desk in the line under a change, never by its id", async () => {
	linksAnswer = [{ deskId: "grizzly-desk", name: "grizzly", dials: false, state: "connecting", teammates: [{ personaId: "lou", name: "Lou", state: "idle", workingOn: { title: "" } }], takesMessages: true }];
	const { wireFor, LOCAL_DESK } = await import("../src/desks");
	const own = wireFor(LOCAL_DESK);
	if (own !== wire) {
		const links = spyOn(own, "command").mockImplementation((async (cmd: string) => (cmd === "desks.links" ? linksAnswer : [])) as typeof own.command);
		restores.push(() => links.mockRestore());
	}
	saved = { ...persona, allowedSenders: [], folders: [{ path: "/srv/notes", writable: true }], told: { senders: ["bob", "grizzly-desk/lou"], grew: "folder" } };
	await mountPage(persona, [{ from: "bob", footings: ["hotline"], inForce: true }, { from: "grizzly-desk/lou", footings: ["hotline"], inForce: true }], { kind: "settings", section: "folders" });
	await act(async () => {
		await new Promise((resolve) => setTimeout(resolve, 0));
	});
	const canEdit = [...page().querySelectorAll("label")].find((node) => node.textContent?.includes("Can edit"))!.querySelector("input")!;
	await act(async () => canEdit.click());
	expect(page().textContent).toContain("Bob and Lou on grizzly hand Ada work without asking. That now includes this folder.");
	expect(page().textContent).not.toContain("grizzly-desk/");
});

test("each page under Settings says the line under its own change: a computer turned on says so on the Computer page", async () => {
	saved = { ...persona, allowedSenders: [], computer: { enabled: true }, told: { senders: ["bob", "cy"], grew: "computer" } };
	await mountPage(persona, [{ from: "bob", footings: ["hotline"], inForce: true }, { from: "cy", footings: ["hotline"], inForce: true }], { kind: "settings", section: "computer" });
	const own = [...page().querySelectorAll("label")].find((node) => node.textContent?.includes("A computer of its own"))!.querySelector("input")!;
	await act(async () => own.click());
	expect(calls.at(-1)).toEqual({ cmd: "persona.update", params: { id: "ada", patch: { computer: { enabled: true } } } });
	expect(page().getAttribute("aria-label")).toBe("Ada's computer");
	const hint = [...page().querySelectorAll(".group-hint")].find((node) => node.textContent?.includes("without asking"))!;
	expect(hint.textContent).toBe("Bob and Cy hand Ada work without asking. That now includes its computer.Collaboration");
	expect(button(hint, "Collaboration").length).toBe(1);
});

test("Whole machine turned on, on the Agent page, names who will ask once there, and nothing when every Always covers it", async () => {
	await mountPage(persona, [{ from: "bob", footings: ["hotline"], inForce: true }], { kind: "model" });
	const permissions = () => container.querySelector(".agent-permissions")!;
	expect(permissions().querySelector(".menu-label")?.textContent).toBe("Permissions");
	const machine = [...permissions().querySelectorAll("label, .group-row")].find((node) => node.textContent?.includes("Whole machine"))!.querySelector("input")!;
	await act(async () => machine.click());
	expect(calls.filter((call) => call.cmd === "persona.update").at(-1)).toEqual({ cmd: "persona.update", params: { id: "ada", patch: { reach: "machine" } } });
	await mountPage({ ...persona, reach: "machine" }, [{ from: "bob", footings: ["hotline"], inForce: false }], { kind: "model" });
	expect(permissions().textContent).toContain("With Whole machine on, Bob will ask once before handing Ada work.");
	await mountPage({ ...persona, reach: "machine" }, [{ from: "bob", footings: ["hotline", "hotline+machine"], inForce: true }], { kind: "model" });
	expect(permissions().textContent).not.toContain("will ask once");
	// Settings no longer has it: one place for it.
	await mount(persona, [{ from: "bob", footings: ["hotline"], inForce: true }]);
	expect(section("Permissions")!.textContent).not.toContain("Whole machine");
});

test("moved to another agent on the Model page, it names who will ask once there, and nothing until it moves", async () => {
	const onClaude: Persona = { ...persona, backendId: "claude-acp" };
	await mountPage(onClaude, [{ from: "bob", footings: ["claude-acp"], inForce: true }, { from: "cy", footings: ["claude-acp"], inForce: true }], { kind: "model" });
	await act(async () => {
		await new Promise((resolve) => setTimeout(resolve, 0));
	});
	expect(container.textContent).not.toContain("will ask once");
	// The roster comes back with the teammate on Hotline Agent, where neither Always stands. (An ACP agent is named
	// from the desk's backends.list, a room read this rig does not serve.)
	await mountPage({ ...onClaude, backendId: "hotline" }, [{ from: "bob", footings: ["claude-acp"], inForce: false }, { from: "cy", footings: ["claude-acp"], inForce: false }], { kind: "model" });
	await act(async () => {
		await new Promise((resolve) => setTimeout(resolve, 0));
	});
	// Under the agent's head, in sight where the switch lands, not under the models.
	expect(container.querySelector(".model-page-fixed .group-hint")?.textContent).toBe("On Hotline Agent, Bob and Cy will ask once before handing Ada work.");
});
