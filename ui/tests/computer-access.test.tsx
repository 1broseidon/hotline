import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import type { DeskAccess, DeskAsk, DeskMode, DeskOperation } from "../src/generated/contract";
import type { Handlers } from "../src/wire";
import { installDom } from "./dom";

/*
 * "Teammates on other desks can work here" (George, 2026-12-14): one row
 * with one picker on this computer's own Devices page (Always allow, Ask
 * every time, Never allow), what they did under it, and the card an ask
 * raises while it says Ask every time.
 */

let teardown: () => Promise<void>;
let restores: (() => void)[];

beforeEach(() => { ({ teardown } = installDom()); restores = []; });
afterEach(async () => {
	for (const restore of restores.reverse()) restore();
	(await import("../src/desks")).replaceDesks([]);
	await teardown();
});

async function settings(initial: Partial<DeskAccess> = {}) {
	const { replaceDesks, setActiveDesk, wireFor, LOCAL_DESK } = await import("../src/desks");
	replaceDesks([
		{ id: LOCAL_DESK, kind: "local", name: "Studio", origin: "ws://localhost:2010", token: "studio" },
		{ id: "powerhouse", kind: "remote", state: "open", name: "Powerhouse", origin: "ws://localhost:2011", token: "remote" },
	]);
	setActiveDesk("powerhouse");
	const local = wireFor(LOCAL_DESK);
	const other = wireFor("powerhouse");
	const data: DeskAccess = { mode: "ask", recent: [], active: [], ...initial };
	let watch: Handlers<DeskOperation> | undefined;
	const sent: { cmd: string; params: unknown }[] = [];
	const localSend = spyOn(local, "command").mockImplementation((async (cmd: string, params: { mode?: DeskMode }) => {
		if (cmd === "desks.access") return { ...data };
		if (cmd.startsWith("desks.")) sent.push({ cmd, params });
		if (cmd === "desks.work" && params.mode !== undefined) data.mode = params.mode;
		return null;
	}) as typeof local.command);
	const foreign = spyOn(other, "command").mockResolvedValue(null);
	const subscribe = spyOn(local, "subscribe").mockImplementation(((target: unknown, h: Handlers<DeskOperation>) => {
		if (JSON.stringify(target) === '{"view":"computerAccess"}') watch = h;
		return () => { watch = undefined; };
	}) as typeof local.subscribe);
	restores.push(() => localSend.mockRestore(), () => foreign.mockRestore(), () => subscribe.mockRestore());
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { ComputerAccess, ComputerActivity } = await import("../src/components/ComputerAccess");
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	await act(async () => root.render(<><ComputerAccess standing="live" space="Dev Space" /><ComputerActivity /></>));
	const press = async (label: string) => {
		const button = [...document.querySelectorAll("button")].find((b) => b.getAttribute("aria-label") === label || b.textContent === label);
		if (!button) throw new Error(`Missing ${label} in ${document.body.textContent}`);
		await act(async () => button.click());
	};
	const picker = () => container.querySelector<HTMLButtonElement>("[aria-label^='Teammates on other desks can work here']")!;
	/** Opens the picker and takes the choice named `name`; answers the choices it listed. */
	const pick = async (name: string) => {
		await act(async () => picker().click());
		const items = [...document.querySelectorAll<HTMLElement>("[role='menuitem']")];
		const item = items.find((one) => one.textContent?.includes(name));
		if (!item) throw new Error(`No choice ${name} in ${document.body.textContent}`);
		await act(async () => item.click());
		return items.map((one) => one.textContent ?? "");
	};
	const show = (items: DeskOperation[]) => act(async () => watch?.snapshot(items));
	const close = async () => {
		expect(foreign.mock.calls.filter(([cmd]) => cmd.startsWith("desks."))).toHaveLength(0);
		await act(async () => root.unmount());
		expect(watch).toBeUndefined();
	};
	return { container, press, picker, pick, data, show, close, sent };
}

test("one row with one picker of three choices, read and changed on this computer even while another desk is open", async () => {
	const { container, picker, pick, close, sent } = await settings();
	const rows = [...container.querySelectorAll(".set-row")];
	expect(rows.map((row) => row.querySelector(".set-row-name")?.textContent)).toEqual(["Teammates on other desks can work here", "Recent activity"]);
	expect(rows[0]?.querySelector(".set-row-detail")?.textContent).toMatch(/^Open files, edit them and run commands on this /);
	expect(picker().textContent).toContain("Ask every time");
	// Always allow says what it means in the line under the row, with the Space's name; no dialog stands in the way.
	expect(await pick("Always allow")).toEqual(["Always allow", "Ask every time", "Never allow"]);
	expect(sent).toEqual([{ cmd: "desks.work", params: { mode: "always" } }]);
	expect(picker().textContent).toContain("Always allow");
	expect(container.querySelector(".set-row-detail")?.textContent).toBe("Any teammate in Dev Space can open files and run commands here without asking.");
	expect(document.querySelector("[role=dialog], [role=alertdialog]")).toBeNull();
	await pick("Never allow");
	expect(sent.at(-1)).toEqual({ cmd: "desks.work", params: { mode: "never" } });
	expect(picker().textContent).toContain("Never allow");
	expect(container.querySelector(".set-row-detail")?.textContent).toMatch(/^Open files, edit them and run commands on this /);
	// Nothing else is in the group: no list of teammates, no folders, no form.
	expect(container.querySelectorAll("section").length).toBe(1);
	expect(container.querySelector("input")).toBeNull();
	await close();
});

test("recent activity says who ran what, with the whole command and its directory one press away", async () => {
	const at = Date.UTC(2026, 11, 14, 9, 30);
	const long = "cd ~/Projects/hotline && cargo nextest run --workspace --no-fail-fast\nprintf done";
	const { container, press, close } = await settings({
		mode: "always",
		recent: [
			{ id: "r1", name: "Laszlo", deskName: "Powerhouse", text: "git status", directory: null, action: "shell", state: "done", at, reach: "machine" },
			{ id: "r2", name: "Laszlo", deskName: "Powerhouse", text: long, directory: "Projects/hotline", action: "shell", state: "uncertain", at, reach: "machine" },
			{ id: "r3", name: "Laszlo", deskName: "Powerhouse", text: "notes\u202Etxt.md", directory: null, action: "read", state: "done", at, reach: "machine" },
			{ id: "r4", name: "Jane", deskName: "Powerhouse", text: null, directory: null, action: "read", state: "failed", at, reach: "workspace" },
			{ id: "r5", name: "Jane", deskName: "Mac mini", text: "make test", directory: "~/Library/Application Support/Hotline/workspaces/mini%2Fjane", action: "shell", state: "done", at, reach: "workspace" },
		],
	});
	await press("Show");
	const rows = [...container.querySelectorAll('.set-row[data-kid="true"]')];
	const words = rows.map((row) => row.textContent ?? "");
	expect(rows[0]?.querySelector(".set-row-name")?.textContent).toBe("Laszlo");
	// The tag says the desk it asked from and where it ran: the card's second fact.
	expect(rows[0]?.querySelector(".set-tag")?.textContent).toBe("Powerhouse · anywhere");
	expect(rows[3]?.querySelector(".set-tag")?.textContent).toBe("Powerhouse · its own folder");
	expect(rows[4]?.querySelector(".set-tag")?.textContent).toBe("Mac mini · its own folder");
	expect(rows[0]?.querySelector(".set-row-detail .set-mono")?.textContent).toBe("$ git status");
	expect(words[0]).toContain("Completed");
	// A short command needs no key; a long one shows its first line and opens whole, with where it ran.
	expect(rows[0]?.querySelector("button")).toBeNull();
	expect(rows[1]?.querySelector(".set-row-detail .set-mono")?.textContent).toBe("$ cd ~/Projects/hotline && cargo nextest run --workspace --no-fail-fast");
	expect(words[1]).toContain("Check the result");
	expect(container.querySelector(".set-ran")).toBeNull();
	await press("Show what Laszlo ran");
	expect(container.querySelector(".set-ran .ask-in")?.textContent).toBe("in Projects/hotline");
	expect(container.querySelector(".set-ran .ask-command .selectable")?.textContent).toBe(long);
	await press("Hide what Laszlo ran");
	expect(container.querySelector(".set-ran")).toBeNull();
	// A file action is its verb and path, and a name cannot reorder the line.
	expect(rows[2]?.querySelector(".set-row-detail .set-mono")?.textContent).toBe("Read notes⟨U+202E⟩txt.md");
	// A row whose text is gone keeps its action's words.
	expect(words[3]).toContain("Jane · Read a file");
	expect(words[3]).toContain("Failed");
	// Work in a teammate's own folder opens with that folder as where it ran.
	await press("Show what Jane ran");
	expect(container.querySelector(".set-ran .ask-in")?.textContent).toBe("in ~/Library/Application Support/Hotline/workspaces/mini%2Fjane");
	await close();
});

test("a running command shows on this computer with Stop", async () => {
	const { show, close, press, container, sent } = await settings({ mode: "always" });
	await show([{ id: "run", name: "Laszlo", deskName: "Powerhouse", action: "shell", path: "", detail: "make test" }]);
	const aside = container.querySelector("aside")!;
	expect(aside.textContent).toContain("Run a command");
	expect(aside.querySelector("pre")?.textContent).toBe("make test");
	expect([...aside.querySelectorAll("button")].map((key) => key.textContent)).toEqual(["Stop"]);
	await press("Stop");
	expect(sent).toEqual([{ cmd: "desks.stop", params: { operation: "run" } }]);
	await show([{ id: "edit", name: "Jane", deskName: "Powerhouse", action: "edit", path: "report\u202Etxt.swift", detail: "" }]);
	expect(container.textContent).toContain("report⟨U+202E⟩txt.swift");
	await show([]);
	expect(container.querySelector("aside")).toBeNull();
	await close();
});

const ask: DeskAsk = { id: "op-1", deskId: "powerhouse", personaId: "laszlo", name: "Laszlo", deskName: "Powerhouse", action: "shell", text: "git status", directory: null, pattern: null, removed: null, added: null, more: 0, at: 5, reach: "machine" };

test("the card says who wants to work where, shows all that would run, and each key answers on the desk it is about", async () => {
	const { wireFor, replaceDesks, LOCAL_DESK } = await import("../src/desks");
	replaceDesks([
		{ id: LOCAL_DESK, kind: "local", name: "Mac Studio", origin: "ws://localhost:2010", token: "studio" },
		{ id: "mini", kind: "remote", state: "open", name: "Mac mini", origin: "ws://localhost:2012", token: "mini" },
	]);
	const sent: { desk: string; cmd: string; params: unknown }[] = [];
	for (const desk of [LOCAL_DESK, "mini"]) {
		const wire = wireFor(desk);
		const command = spyOn(wire, "command").mockImplementation((async (cmd: string, params: unknown) => {
			sent.push({ desk, cmd, params });
			return null;
		}) as typeof wire.command);
		restores.push(() => command.mockRestore());
	}
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { WorkAskCard } = await import("../src/components/WorkAskCard");
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	const buttons = () => [...container.querySelectorAll(".card-actions button")].map((key) => key.textContent);
	const keys = [["Deny", "deny"], ["Allow once", "once"], ["Always allow", "always"]] as const;
	for (const [index, [words, answer]] of keys.entries()) {
		const one = { on: LOCAL_DESK, ask: { ...ask, id: `op-${index}`, more: index }, key: `local\u0000desk-ask:op-${index}`, ts: 5 };
		await act(async () => root.render(<WorkAskCard key={one.key} ask={one} desk="Mac Studio" />));
		expect(container.querySelector(".ask-headline")?.textContent).toBe("Laszlo on Powerhouse wants to work on Mac Studio");
		expect(container.querySelector(".ask-command .selectable")?.textContent).toBe("git status");
		expect(container.querySelector(".ask-in")).toBeNull();
		expect(buttons()).toEqual(["Deny", "Allow once", "Always allow"]);
		expect(container.querySelector(".ask-more")?.textContent).toBe([undefined, "1 more is waiting", "2 more are waiting"][index]);
		const button = [...container.querySelectorAll("button")].find((key) => key.textContent === words);
		await act(async () => button!.click());
		await act(async () => new Promise((done) => setTimeout(done, 0)));
		expect(sent.at(-1)).toEqual({ desk: LOCAL_DESK, cmd: "desks.answer", params: { ask: `op-${index}`, answer } });
	}
	const show = async (changes: Partial<DeskAsk>, on = LOCAL_DESK) => {
		const one = { on, ask: { ...ask, ...changes }, key: `${on}\u0000desk-ask:${JSON.stringify(changes)}`, ts: 6 };
		await act(async () => root.render(<WorkAskCard key={one.key} ask={one} desk={on === LOCAL_DESK ? "Mac Studio" : "Mac mini"} />));
	};
	const well = () => [...container.querySelectorAll(".ask-row")].map((row) => row.textContent);
	// A command that names a directory says where it starts, over the well.
	await show({ directory: "~/Projects/hotline" });
	expect(container.querySelector(".ask-in")?.textContent).toBe("in ~/Projects/hotline");
	// A file shows its action in place of the prompt, and a name cannot reorder the line.
	await show({ action: "read", text: "notes\u202Etxt.md" });
	expect(well()).toEqual(["Readnotes⟨U+202E⟩txt.md"]);
	// A listing of the home folder says so, and a search says its pattern and where it looks, on one line.
	await show({ action: "ls", text: "." });
	expect(well()).toEqual(["List~"]);
	await show({ action: "grep", text: "src", pattern: "TODO" });
	expect(well()).toEqual(["Search forTODOinsrc"]);
	await show({ action: "glob", text: ".", pattern: "**/*.rs" });
	expect(well()).toEqual(["Find**/*.rsin~"]);
	// A new file shows its path and all of its text.
	await show({ action: "write", text: "notes.md", added: "one\ntwo" });
	expect(well()).toEqual(["Writenotes.md", "+one", "+two"]);
	// An edit shows its path, what goes and what comes; past eight lines the rest is counted, never dropped.
	await show({ action: "edit", text: "notes.md", removed: "a\nb\nc\nd\ne", added: "A\nB\nC\nD\nE\nF" });
	expect(well()).toEqual(["Editnotes.md", "−a", "−b", "−c", "−d", "−e", "+A", "+B"]);
	expect(container.querySelector(".ask-more-lines span")?.textContent).toBe("4 more lines");
	await act(async () => [...container.querySelectorAll("button")].find((key) => key.textContent === "Show all")!.click());
	expect(well().slice(-4)).toEqual(["+C", "+D", "+E", "+F"]);
	expect(container.querySelector(".ask-more-lines")).toBeNull();
	// A long command the same: its ninth line on is behind "more lines", and the prompt stands once.
	await show({ text: Array.from({ length: 20 }, (_, n) => `step ${n + 1}`).join("\n") });
	expect(well()).toEqual(["$step 1", "step 2", "step 3", "step 4", "step 5", "step 6", "step 7", "step 8"]);
	expect(container.querySelector(".ask-more-lines span")?.textContent).toBe("12 more lines");
	// A window on another computer does not offer the standing grant.
	await show({}, "mini");
	expect(buttons()).toEqual(["Deny", "Allow once"]);
	// The asking desk's own window has no keys at all: it says where to answer.
	const one = { on: "mini", ask: { ...ask, id: "own" }, key: "mini\u0000desk-ask:own", ts: 7 };
	await act(async () => root.render(<WorkAskCard key={one.key} ask={one} desk="Mac mini" own />));
	expect(container.querySelector(".card-actions")).toBeNull();
	expect(container.querySelector(".ask-why")?.textContent).toBe("Answer on Mac mini or on your phone.");
	await act(async () => root.unmount());
});

test("the card says in a quiet second line whether the work stays in the teammate's own folder or may reach anywhere", async () => {
	const { replaceDesks, LOCAL_DESK } = await import("../src/desks");
	replaceDesks([
		{ id: LOCAL_DESK, kind: "local", name: "Mac Studio", origin: "ws://localhost:2010", token: "studio" },
		{ id: "mini", kind: "remote", state: "open", name: "Mac mini", origin: "ws://localhost:2012", token: "mini" },
	]);
	(window as unknown as { __hotlineDesk?: { platform: string } }).__hotlineDesk = { platform: "macos" };
	restores.push(() => { delete (window as unknown as { __hotlineDesk?: unknown }).__hotlineDesk; });
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { WorkAskCard } = await import("../src/components/WorkAskCard");
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	const show = async (changes: Partial<DeskAsk>, on = LOCAL_DESK) => {
		const one = { on, ask: { ...ask, ...changes }, key: `${on}\u0000desk-ask:${JSON.stringify(changes)}`, ts: 6 };
		await act(async () => root.render(<WorkAskCard key={one.key} ask={one} desk={on === LOCAL_DESK ? "Mac Studio" : "Mac mini"} />));
	};
	const head = () => [...(container.querySelector(".ask-head")?.children ?? [])].map((part) => [part.className, part.textContent]);
	const well = () => [...container.querySelectorAll(".ask-row")].map((row) => row.textContent);
	const folder = "~/Library/Application Support/Hotline/workspaces/powerhouse%2Flaszlo";
	// Whole machine off: its own folder, which the card names over the well.
	await show({ reach: "workspace", directory: folder });
	expect(head()).toEqual([
		["ask-headline", "Laszlo on Powerhouse wants to work on Mac Studio"],
		["ask-reach", "In its own folder"],
	]);
	expect(container.querySelector(".ask-in")?.textContent).toBe(`in ${folder}`);
	// A listing of that folder is the folder, not the home folder.
	await show({ reach: "workspace", directory: folder, action: "ls", text: "." });
	expect(well()).toEqual(["List."]);
	// Whole machine on: anywhere on this computer, as the Devices group names it.
	await show({ reach: "machine", directory: "~" });
	expect(head()[1]).toEqual(["ask-reach", "Anywhere on this Mac"]);
	expect(container.querySelector(".ask-in")?.textContent).toBe("in ~");
	// In a window on another computer, the desk is named.
	await show({ reach: "machine" }, "mini");
	expect(head()[1]).toEqual(["ask-reach", "Anywhere on Mac mini"]);
	await show({ reach: "workspace", directory: folder }, "mini");
	expect(head()[1]).toEqual(["ask-reach", "In its own folder"]);
	await act(async () => root.unmount());
});

test("cards are read only from desks whose seat may answer them, and go when the desk does", async () => {
	const { replaceDesks, wireFor, LOCAL_DESK } = await import("../src/desks");
	const desks = [
		{ id: LOCAL_DESK, kind: "local" as const, name: "Studio", origin: "ws://localhost:2010", token: "studio" },
		{ id: "powerhouse", kind: "remote" as const, state: "open" as const, name: "Powerhouse", origin: "ws://localhost:2011", token: "remote" },
	];
	replaceDesks(desks);
	const spaces = await import("../src/spaces");
	const inSpace = spyOn(spaces, "spaceDesks").mockReturnValue(desks);
	restores.push(() => inSpace.mockRestore());
	const watching = new Map<string, Handlers<DeskAsk>>();
	const connections = new Map<string, (state: "open" | "closed") => void>();
	// This window's own desk may answer; on Powerhouse it holds a companion's seat.
	for (const { id } of desks) {
		const wire = wireFor(id);
		const can = spyOn(wire, "can").mockImplementation((name: string) => name === "deskAsks" && id === LOCAL_DESK);
		const onConnection = spyOn(wire, "onConnection").mockImplementation(((watcher: (state: "open" | "closed") => void) => {
			connections.set(id, watcher);
			watcher("open");
			return () => {};
		}) as typeof wire.onConnection);
		const subscribe = spyOn(wire, "subscribe").mockImplementation(((target: unknown, handlers: Handlers<DeskAsk>) => {
			if (JSON.stringify(target) === '{"view":"deskAsks"}') watching.set(id, handlers);
			return () => {};
		}) as typeof wire.subscribe);
		restores.push(() => can.mockRestore(), () => onConnection.mockRestore(), () => subscribe.mockRestore());
	}
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { useWorkAsks } = await import("../src/deskWork");
	let seen: string[] = [];
	function Probe() {
		seen = useWorkAsks([LOCAL_DESK, "powerhouse"]).map((one) => `${one.ask.name}@${one.on}`);
		return null;
	}
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	await act(async () => root.render(<Probe />));
	expect([...watching.keys()]).toEqual([LOCAL_DESK]);
	await act(async () => watching.get(LOCAL_DESK)!.snapshot([ask]));
	expect(seen).toEqual([`Laszlo@${LOCAL_DESK}`]);
	await act(async () => connections.get(LOCAL_DESK)!("closed"));
	expect(seen).toEqual([]);
	await act(async () => root.unmount());
});
