import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import type { ReactNode } from "react";
import type { DeskAnswered, DeskAsk, DeskMode, DeskOperation, DeskOutcome, DeskWork } from "../src/generated/contract";
import type { Handlers } from "../src/wire";
import { installDom } from "./dom";

/*
 * "Teammates on other desks can work here" (George, 2026-12-14; every desk,
 * servers too, set by the person from any desk, 2026-12-15): one row with
 * one picker under each desk of the Space on Settings › Devices (Always
 * allow, Ask every time, Never allow), what they did there, and the card
 * an ask raises while it says Ask every time, answered first from any
 * window or phone of the person's.
 */

let teardown: () => Promise<void>;
let restores: (() => void)[];

beforeEach(() => { ({ teardown } = installDom()); restores = []; });
afterEach(async () => {
	for (const restore of restores.reverse()) restore();
	(await import("../src/desks")).replaceDesks([]);
	await teardown();
});

type Seat = { state?: "open" | "closed" | "connecting" | "outdated"; can?: string[]; kind?: "desktop" | "server" };

/**
 * The Studio's window with Powerhouse (a server) and Beastie (a desktop)
 * of the Space open in it. Each desk answers `desks.work` and
 * `desks.activity` with its own setting and record, so a test can tell
 * which desk a row asked.
 */
async function devices(seats: Record<string, Seat> = {}) {
	const { replaceDesks, setActiveDesk, wireFor, LOCAL_DESK } = await import("../src/desks");
	replaceDesks([
		{ id: LOCAL_DESK, kind: "local", name: "Studio", origin: "ws://localhost:2010", token: "studio" },
		{ id: "powerhouse", kind: "remote", state: "open", name: "Powerhouse", origin: "ws://localhost:2011", token: "remote" },
		{ id: "beastie", kind: "remote", state: "open", name: "Beastie", origin: "ws://localhost:2012", token: "beastie" },
	]);
	setActiveDesk("powerhouse");
	const modes: Record<string, DeskWork> = { [LOCAL_DESK]: { mode: "ask" }, powerhouse: { mode: "ask" }, beastie: { mode: "never" } };
	const activity: Record<string, DeskOutcome[]> = {};
	const sent: { desk: string; cmd: string; params: unknown }[] = [];
	const connection = new Map<string, (state: string) => void>();
	let hold: Promise<void> | undefined;
	const pause = () => {
		let release!: () => void;
		hold = new Promise<void>((resolve) => { release = resolve; });
		return () => { hold = undefined; release(); };
	};
	const defaults: Record<string, Seat> = { [LOCAL_DESK]: { kind: "desktop" }, powerhouse: { kind: "server" }, beastie: { kind: "desktop" } };
	for (const desk of [LOCAL_DESK, "powerhouse", "beastie"]) {
		const seat = { state: "open" as const, can: ["deskAsks", "deskWork"], ...defaults[desk], ...seats[desk] };
		const wire = wireFor(desk);
		const command = spyOn(wire, "command").mockImplementation((async (cmd: string, params: { mode?: DeskMode; before?: { at: number; id: string } }) => {
			sent.push({ desk, cmd, params });
			if (cmd === "desks.work") {
				if (params.mode !== undefined) modes[desk] = { mode: params.mode, by: "Mac Studio", at: Date.UTC(2026, 11, 15, 9, 30) };
				return { ...modes[desk], scope: { space: "Sample", account: "worker", server: seat.kind === "server" } };
			}
			if (cmd === "desks.activity") {
				const all = activity[desk] ?? [];
				if (hold) await hold;
				const from = params.before === undefined ? 0 : all.findIndex((one) => one.id === params.before?.id) + 1;
				return { rows: all.slice(from, from + 2), more: from + 2 < all.length };
			}
			return null;
		}) as typeof wire.command);
		const can = spyOn(wire, "can").mockImplementation((name: string) => seat.state === "open" && seat.can.includes(name));
		const onConnection = spyOn(wire, "onConnection").mockImplementation(((watcher: (state: string) => void) => {
			connection.set(desk, watcher);
			watcher(seat.state);
			return () => {};
		}) as typeof wire.onConnection);
		const kind = spyOn(wire, "deskKind").mockReturnValue(seat.state === "open" ? (seat.kind ?? null) : null);
		restores.push(() => command.mockRestore(), () => can.mockRestore(), () => onConnection.mockRestore(), () => kind.mockRestore());
	}
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { DeskActivityRow, DeskActivitySheet, DeskWorkRow } = await import("../src/components/ComputerAccess");
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	const settle = () => act(async () => new Promise((done) => setTimeout(done, 0)));
	const render = async (node: ReactNode) => {
		await act(async () => root.render(node));
		await settle();
	};
	const row = (on: string | null, deskId: string, name: string, kind: "desktop" | "server", state: "inSpace" | "offline" | "needsUpdate" = "inSpace") => (
		<DeskWorkRow key={deskId} deskId={deskId} on={on} name={name} kind={kind} state={state} />
	);
	const press = async (label: string) => {
		const button = [...container.querySelectorAll("button")].find((b) => b.getAttribute("aria-label") === label || b.textContent === label);
		if (!button) throw new Error(`Missing ${label} in ${container.textContent}`);
		await act(async () => button.click());
		await settle();
	};
	const picker = (name: string) => container.querySelector<HTMLElement>(`[role="radiogroup"][aria-label^='Teammates on other desks can work here: ${name}']`);
	/** The name of the radio row a desk's picker has chosen. */
	const chosen = (within: ParentNode | null) => within?.querySelector("input:checked")?.closest("label")?.querySelector(".set-row-name")?.textContent;
	/** Takes the radio row named `choice` in a desk's picker; answers the choices it listed. */
	const pick = async (name: string, choice: string) => {
		const items = [...picker(name)!.querySelectorAll("label")];
		const item = items.find((one) => one.querySelector(".set-row-name")?.textContent === choice)?.querySelector("input");
		if (!item) throw new Error(`No choice ${choice} in ${document.body.textContent}`);
		await act(async () => item.click());
		await settle();
		return items.map((one) => one.querySelector(".set-row-name")?.textContent ?? "");
	};
	const rows = () => [...container.querySelectorAll<HTMLElement>(".set-row")].map((one) => ({
		name: one.querySelector(".set-row-name")?.textContent ?? "",
		detail: one.querySelector(".set-row-detail")?.textContent ?? "",
		value: one.querySelector(".set-value")?.textContent ?? "",
		picker: one.querySelector("[aria-haspopup]")?.textContent ?? "",
	}));
	const close = () => act(async () => root.unmount());
	/** The sheet over the window, and its keys, outside the page's own tree. */
	const sheet = () => document.querySelector<HTMLElement>("[role=dialog]");
	const pressIn = async (within: ParentNode, label: string) => {
		const button = [...within.querySelectorAll("button")].find((b) => b.getAttribute("aria-label") === label || b.textContent === label);
		if (!button) throw new Error(`Missing ${label} in ${(within as HTMLElement).textContent}`);
		await act(async () => button.click());
		await settle();
	};
	return { container, render, connection, pause, act, row, press, pressIn, pick, picker, chosen, rows, sent, modes, activity, close, sheet, LOCAL_DESK, DeskActivityRow, DeskActivitySheet };
}

test("each desk of the Space has the row and picker, read and changed on that desk itself, naming it", async () => {
	const { render, row, pick, picker, chosen, sent, close, LOCAL_DESK, press, container } = await devices();
	await render(<>{row(LOCAL_DESK, "studio", "this Mac", "desktop")}{row("powerhouse", "powerhouse", "Powerhouse", "server")}{row("beastie", "beastie", "Beastie", "desktop")}</>);
	expect([...container.querySelectorAll('[role="radiogroup"]')].map((one) => chosen(one))).toEqual(["Ask me", "Ask me", "Don’t allow"]);
	// Each row read its own desk.
	expect(sent.map((one) => [one.desk, one.cmd])).toEqual([[LOCAL_DESK, "desks.work"], ["powerhouse", "desks.work"], ["beastie", "desks.work"]]);
	sent.length = 0;
	// Only the confirmed choice reaches the server.
	expect(await pick("Powerhouse", "Allow automatically")).toEqual(["Ask me", "Allow automatically", "Don’t allow"]);
	expect(sent).toEqual([]);
	expect(container.textContent).toContain("Always allow on Powerhouse?");
	expect(container.textContent).toContain("Hotline’s server keys");
	expect(container.textContent).toContain("worker’s files and secrets");
	expect(document.activeElement?.textContent).toBe("Cancel");
	await press("Cancel");
	expect(sent).toEqual([]);
	expect(chosen(picker("Powerhouse"))).toBe("Ask me");
	await pick("Powerhouse", "Allow automatically");
	await press("Always allow");
	expect(sent.filter((one) => one.params && (one.params as { mode?: string }).mode !== undefined)).toEqual([{ desk: "powerhouse", cmd: "desks.work", params: { mode: "always" } }]);
	expect(chosen(picker("Powerhouse"))).toBe("Allow automatically");
	expect(container.textContent).toContain("Teammates can work here without asking.");
	expect(chosen(picker("this Mac"))).toBe("Ask me");
	expect(document.querySelector("[role=dialog], [role=alertdialog]")).toBeNull();
	// No list of teammates, no folders, no form: the three radio rows are the only inputs.
	expect(document.querySelector('input:not([type="radio"])')).toBeNull();
	await close();
});

test("a teammate allowed for a time is a row under the setting, with until when and who said so, and End ends it on that desk", async () => {
	const { render, row, press, sent, modes, container, close } = await devices();
	const until = new Date();
	until.setHours(23, 59, 0, 0);
	const allowed = [{ id: "a1", deskId: "studio", personaId: "laszlo", name: "Laszlo", deskName: "Studio", reach: "workspace" as const, until: until.getTime(), by: "George's iPhone" }];
	modes["powerhouse"] = { ...modes["powerhouse"]!, allowed };
	await render(row("powerhouse", "powerhouse", "Powerhouse", "server"));
	const time = () => [...container.querySelectorAll(".set-row")].find((one) => one.querySelector(".set-row-name")?.textContent === "Laszlo on Studio");
	expect(time()?.querySelector(".set-row-detail")?.textContent).toMatch(/^Allowed in its own folder until 11:59.* by George's iPhone$/);
	sent.length = 0;
	modes["powerhouse"] = { mode: "ask" };
	await press("End Laszlo’s time on Powerhouse");
	expect(sent).toEqual([{ desk: "powerhouse", cmd: "desks.work", params: { end: "a1" } }]);
	expect(time()).toBeUndefined();
	await close();
});

test("a desk this window cannot ask shows what it said last, read only, and one sentence why", async () => {
	// What each said when this window last asked it.
	localStorage.setItem("hotline.deskWork:powerhouse", "ask");
	localStorage.setItem("hotline.deskWork:beastie", "never");
	const { render, row, rows, sent, close } = await devices({
		powerhouse: { state: "closed" },
		beastie: { can: ["deskAsks"] },
	});
	await render(<>
		{row("powerhouse", "powerhouse", "Powerhouse", "server", "offline")}
		{row("beastie", "beastie", "Beastie", "desktop")}
		{row(null, "otter", "otter", "desktop")}
		{row("mini", "mini", "Mini", "server", "needsUpdate")}
	</>);
	expect(rows()).toEqual([
		{ name: "Teammates on other desks can work here", detail: "It is offline, so it cannot be changed now.", value: "Ask every time", picker: "" },
		{ name: "Teammates on other desks can work here", detail: "It needs a Hotline update before it can be changed from here.", value: "Never allow", picker: "" },
		{ name: "Teammates on other desks can work here", detail: "This window cannot open it, so change it on that desk or from your phone.", value: "", picker: "" },
		// A server too old to host teammates' work never lets them: it says so, and what it needs.
		{ name: "Teammates on other desks can work here", detail: "It needs a Hotline update before teammates on other desks can work there.", value: "", picker: "" },
	]);
	expect(sent).toEqual([]);
	await close();
});

test("a desk's recent activity opens in a sheet, read from that desk a page at a time, and gives the keyboard back on close", async () => {
	const { render, press, pressIn, sent, activity, container, close, sheet, act, DeskActivityRow } = await devices();
	const at = Date.UTC(2026, 11, 15, 9, 30);
	activity["powerhouse"] = ["a", "b", "c"].map((id, n) => ({ id, name: "Laszlo", deskName: "Mac Studio", text: `make ${id}`, directory: null, action: "shell", state: n === 1 ? "denied" : "done", at: at - n, reach: "workspace" }));
	await render(<DeskActivityRow on="powerhouse" name="Powerhouse" />);
	// The row reads nothing of the list until it is shown.
	expect(sent.filter((one) => one.cmd === "desks.activity")).toHaveLength(0);
	expect(sheet()).toBeNull();
	const show = [...container.querySelectorAll("button")].find((b) => b.getAttribute("aria-label") === "Show recent activity on Powerhouse")!;
	await act(async () => show.focus());
	await press("Show recent activity on Powerhouse");
	const dialog = sheet()!;
	expect(dialog.getAttribute("aria-label")).toBe("Recent activity");
	expect(dialog.querySelector(".wz-others-lead")?.textContent).toBe("on Powerhouse");
	const entries = () => [...sheet()!.querySelectorAll(".set-row")].map((one) => one.querySelector(".set-entry-second")?.textContent ?? one.querySelector(".set-row-name")?.textContent);
	expect(entries()).toEqual(["$ make a", "$ make b", "Earlier activity"]);
	// Who, from which desk and where, quiet over what ran; how it ended over when, a tone only where it did not go as asked.
	expect(dialog.querySelector(".set-entry-first")?.textContent).toBe("Laszlo · Mac Studio · its own folder");
	const ends = [...dialog.querySelectorAll(".set-entry-end > :first-child")].map((one) => [one.textContent, one.getAttribute("data-tone")]);
	expect(ends).toEqual([["Completed", null], ["Not allowed", "warn"]]);
	await pressIn(dialog, "Show");
	expect(entries()).toEqual(["$ make a", "$ make b", "$ make c"]);
	expect(sent.filter((one) => one.cmd === "desks.activity").map((one) => [one.desk, one.params])).toEqual([["powerhouse", {}], ["powerhouse", { before: { at: at - 1, id: "b" } }]]);
	expect(sent.every((one) => one.desk === "powerhouse")).toBe(true);
	// Escape closes it, and the keyboard is back on Show.
	await act(async () => { sheet()!.dispatchEvent(new window.KeyboardEvent("keydown", { key: "Escape", bubbles: true }) as unknown as Event); });
	expect(sheet()).toBeNull();
	expect(document.activeElement).toBe(show);
	await close();
});

test("a desk with no activity says so, and the head of the list says who chose its setting and when", async () => {
	const { render, close, sheet, DeskActivitySheet } = await devices();
	await render(<DeskActivitySheet on="powerhouse" name="Powerhouse" onClose={() => {}} />);
	expect(sheet()!.querySelector(".set-empty")?.textContent).toBe("Nothing yet.");
	expect(sheet()!.querySelector(".set-read-lead")).toBeNull();
	await close();
	for (const restore of restores.splice(0).reverse()) restore();
	// Once someone has chosen, the row and the head of the list say who and when, as the desk recorded it.
	const again = await devices();
	again.modes["powerhouse"] = { mode: "always", by: "George's iPhone", at: Date.UTC(2026, 11, 15, 9, 30) };
	await again.render(<again.DeskActivityRow on="powerhouse" name="Powerhouse" />);
	expect(again.container.querySelector(".set-row-detail")?.textContent).toMatch(/^Always allow since .+, set by George's iPhone\.$/);
	await again.press("Show recent activity on Powerhouse");
	expect(again.sheet()!.querySelector(".set-read-lead")?.textContent).toMatch(/^Always allow since .+, set by George's iPhone\.$/);
	await again.close();
});

async function settings() {
	const { replaceDesks, setActiveDesk, wireFor, LOCAL_DESK } = await import("../src/desks");
	replaceDesks([
		{ id: LOCAL_DESK, kind: "local", name: "Studio", origin: "ws://localhost:2010", token: "studio" },
		{ id: "powerhouse", kind: "remote", state: "open", name: "Powerhouse", origin: "ws://localhost:2011", token: "remote" },
	]);
	setActiveDesk("powerhouse");
	const local = wireFor(LOCAL_DESK);
	let watch: Handlers<DeskOperation> | undefined;
	const sent: { cmd: string; params: unknown }[] = [];
	const localSend = spyOn(local, "command").mockImplementation((async (cmd: string, params: unknown) => {
		sent.push({ cmd, params });
		return null;
	}) as typeof local.command);
	const subscribe = spyOn(local, "subscribe").mockImplementation(((target: unknown, h: Handlers<DeskOperation>) => {
		if (JSON.stringify(target) === '{"view":"computerAccess"}') watch = h;
		return () => { watch = undefined; };
	}) as typeof local.subscribe);
	restores.push(() => localSend.mockRestore(), () => subscribe.mockRestore());
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { ComputerActivity } = await import("../src/components/ComputerAccess");
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	await act(async () => root.render(<ComputerActivity />));
	const press = async (label: string) => {
		const button = [...document.querySelectorAll("button")].find((b) => b.getAttribute("aria-label") === label || b.textContent === label);
		if (!button) throw new Error(`Missing ${label} in ${document.body.textContent}`);
		await act(async () => button.click());
	};
	const show = (items: DeskOperation[]) => act(async () => watch?.snapshot(items));
	const close = async () => {
		await act(async () => root.unmount());
		expect(watch).toBeUndefined();
	};
	return { container, press, show, close, sent };
}

test("a running command shows on this computer with Stop", async () => {
	const { show, close, press, container, sent } = await settings();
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

test("a running command on the selected remote server shows with Stop sent to that desk", async () => {
	const { replaceDesks, setActiveDesk, wireFor, LOCAL_DESK } = await import("../src/desks");
	replaceDesks([
		{ id: LOCAL_DESK, kind: "local", name: "Studio", origin: "ws://localhost:2010", token: "studio" },
		{ id: "server", kind: "remote", state: "open", name: "Server", origin: "ws://localhost:2011", token: "remote" },
	]);
	setActiveDesk("server");
	const local = wireFor(LOCAL_DESK);
	const remote = wireFor("server");
	let remoteWatch: Handlers<DeskOperation> | undefined;
	const localSent: unknown[] = [];
	const remoteSent: { cmd: string; params: unknown }[] = [];
	const can = spyOn(remote, "can").mockImplementation((cap) => cap === "deskWork");
	const localSub = spyOn(local, "subscribe").mockImplementation(() => () => {});
	const localSend = spyOn(local, "command").mockImplementation((async (cmd: string, params: unknown) => { localSent.push({ cmd, params }); return null; }) as typeof local.command);
	const remoteSub = spyOn(remote, "subscribe").mockImplementation(((target: unknown, h: Handlers<DeskOperation>) => {
		if (JSON.stringify(target) === '{"view":"computerAccess"}') remoteWatch = h;
		return () => { remoteWatch = undefined; };
	}) as typeof remote.subscribe);
	const remoteSend = spyOn(remote, "command").mockImplementation((async (cmd: string, params: unknown) => {
		remoteSent.push({ cmd, params });
		return null;
	}) as typeof remote.command);
	restores.push(() => can.mockRestore(), () => localSub.mockRestore(), () => localSend.mockRestore(), () => remoteSub.mockRestore(), () => remoteSend.mockRestore());
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { ComputerActivity } = await import("../src/components/ComputerAccess");
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	await act(async () => root.render(<ComputerActivity />));
	await act(async () => remoteWatch?.snapshot([{ id: "srv-op", name: "Laszlo", deskName: "Powerhouse", action: "shell", path: "", detail: "uptime" }]));
	const aside = container.querySelector("aside")!;
	expect(aside.querySelector("section")?.getAttribute("aria-label")).toBe("Laszlo on Server");
	const stop = [...document.querySelectorAll("button")].find((b) => b.textContent === "Stop")!;
	await act(async () => stop.click());
	expect(localSent).toEqual([]);
	expect(remoteSent).toEqual([{ cmd: "desks.stop", params: { operation: "srv-op" } }]);
	await act(async () => root.unmount());
});

const ask: DeskAsk = { scope: { account: "worker", space: "Sample", server: false }, id: "op-1", deskId: "powerhouse", personaId: "laszlo", name: "Laszlo", deskName: "Powerhouse", action: "shell", text: "git status", directory: null, pattern: null, removed: null, added: null, more: 0, at: 5, reach: "machine" };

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
	const keys = [["Allow for 15m", "minutes15"], ["Always", "always"], ["Deny", "deny"]] as const;
	for (const [index, [words, answer]] of keys.entries()) {
		const one = { on: LOCAL_DESK, ask: { ...ask, id: `op-${index}`, more: index }, key: `local\u0000desk-ask:op-${index}`, ts: 5 };
		await act(async () => root.render(<WorkAskCard key={one.key} ask={one} desk="Mac Studio" />));
		expect(container.querySelector(".ask-headline")?.textContent).toBe("Laszlo on Powerhouse wants to work on Mac Studio");
		expect(container.querySelector(".ask-command .selectable")?.textContent).toBe("git status");
		expect(container.querySelector(".ask-in")).toBeNull();
		expect(buttons()).toEqual(["Allow for 15m", "", "Always", "Deny"]);
		expect(container.querySelector(".ask-more")?.textContent).toBe([undefined, "1 more is waiting", "2 more are waiting"][index]);
		const button = [...container.querySelectorAll("button")].find((key) => key.textContent === words);
		await act(async () => button!.click());
		if (answer === "always") {
			expect(buttons()).toEqual(["Cancel", "Always allow"]);
			expect(sent.some((s) => (s.params as { answer?: string }).answer === "always")).toBe(false);
			expect(container.textContent).toContain("Runs as worker on Mac Studio.");
			expect(container.textContent).toContain("including saved secrets.");
			await act(async () => container.querySelectorAll<HTMLButtonElement>(".card-actions button")[1]!.click());
		}
		await act(async () => new Promise((done) => setTimeout(done, 0)));
		expect(sent.at(-1)).toEqual({ desk: LOCAL_DESK, cmd: "desks.answer", params: { ask: `op-${index}`, answer } });
	}
	const show = async (changes: Partial<DeskAsk>, on = LOCAL_DESK) => {
		const one = { on, ask: { ...ask, ...changes }, key: `${on}\u0000desk-ask:${JSON.stringify(changes)}`, ts: 6 };
		await act(async () => root.render(<WorkAskCard key={one.key} ask={one} desk={on === LOCAL_DESK ? "Mac Studio" : "Mac mini"} />));
	};
	// The caret holds the other times, once first; the one picked is the answer.
	const times = { on: LOCAL_DESK, ask: { ...ask, id: "op-times" }, key: "local\u0000desk-ask:op-times", ts: 5 };
	await act(async () => root.render(<WorkAskCard key={times.key} ask={times} desk="Mac Studio" />));
	const before = sent.length;
	await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="Allow for how long"]')!.click());
	const items = [...document.querySelectorAll<HTMLButtonElement>("[role=menuitem]")];
	expect(items.map((item) => item.textContent)).toEqual(["Once", "15 minutes", "1 hour", "8 hours", "1 day"]);
	expect(sent.length).toBe(before);
	await act(async () => items[3]!.click());
	await act(async () => new Promise((done) => setTimeout(done, 0)));
	expect(sent.slice(before)).toEqual([{ desk: LOCAL_DESK, cmd: "desks.answer", params: { ask: "op-times", answer: "hours8" } }]);
	const unresolved = { on: "mini", ask, key: "unresolved", ts: 7 };
	await act(async () => root.render(<WorkAskCard ask={unresolved} desk="" />));
	expect(buttons()).toEqual([]);
	expect(container.textContent).not.toContain("git status");
	await act(async () => root.render(<WorkAskCard ask={unresolved} desk="Renamed" />));
	expect(container.textContent).toContain("work on Renamed");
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
	for (const overwrite of [true, false]) {
		await show({ action: "write", text: "notes.md", overwrite });
		expect(container.textContent).toContain(overwrite ? "Replaces the file if it exists." : "Creates a new file only.");
		await show({ action: "edit", text: "notes.md", replaceAll: overwrite });
		expect(container.textContent).toContain(overwrite ? "Replaces every match." : "Requires exactly one match.");
	}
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
	// A window on another computer offers the same three keys, and answers on the desk the card is about.
	await show({ id: "far", reach: "workspace", scope: { account: "worker", space: "Sample", server: true } }, "mini");
	expect(buttons()).toEqual(["Allow for 15m", "", "Always", "Deny"]);
	await act(async () => [...container.querySelectorAll("button")].find((key) => key.textContent === "Always")!.click());
	expect(container.textContent).toContain("With Whole machine it can run commands as worker");
	expect(container.textContent).toContain("That includes Hotline’s own keys on this server.");
	await act(async () => container.querySelectorAll<HTMLButtonElement>(".card-actions button")[1]!.click());
	await act(async () => new Promise((done) => setTimeout(done, 0)));
	expect(sent.at(-1)).toEqual({ desk: "mini", cmd: "desks.answer", params: { ask: "far", answer: "always" } });
	// A card answered first somewhere else says who answered it and how, with no keys.
	const answered: DeskAnswered = { id: "op-9", deskId: "powerhouse", personaId: "laszlo", answer: "once", by: "George's iPhone", at: 9 };
	const one = { on: "mini", ask: { ...ask, id: "op-9", more: 2 }, key: "mini\u0000desk-ask:op-9", ts: 7, answered };
	await act(async () => root.render(<WorkAskCard key={one.key} ask={one} desk="Mac mini" />));
	expect(container.querySelector(".card-actions")).toBeNull();
	expect(container.querySelector(".ask-more")).toBeNull();
	expect(container.querySelector(".ask-why")?.textContent).toBe("George's iPhone answered: Allow once.");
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
	// Whole machine off: its own folder, said once; the folder's long path is not shown.
	await show({ reach: "workspace", directory: folder });
	expect(head()).toEqual([
		["ask-headline", "Laszlo on Powerhouse wants to work on Mac Studio"],
		["ask-reach", "In its own folder"],
	]);
	expect(container.querySelector(".ask-in")).toBeNull();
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

test("a card answered first on another window or phone stays a moment saying who, and one answered here just goes", async () => {
	const { replaceDesks, wireFor } = await import("../src/desks");
	const desks = [{ id: "powerhouse", kind: "remote" as const, state: "open" as const, name: "Powerhouse", origin: "ws://localhost:2011", token: "remote" }];
	replaceDesks(desks);
	const spaces = await import("../src/spaces");
	const inSpace = spyOn(spaces, "spaceDesks").mockReturnValue(desks);
	restores.push(() => inSpace.mockRestore());
	const wire = wireFor("powerhouse");
	const views = new Map<string, Handlers<unknown>>();
	const can = spyOn(wire, "can").mockImplementation((name: string) => name === "deskAsks" || name === "deskWork");
	const onConnection = spyOn(wire, "onConnection").mockImplementation(((watcher: (state: "open") => void) => {
		watcher("open");
		return () => {};
	}) as typeof wire.onConnection);
	const subscribe = spyOn(wire, "subscribe").mockImplementation(((target: { view: string }, handlers: Handlers<unknown>) => {
		views.set(target.view, handlers);
		return () => {};
	}) as typeof wire.subscribe);
	const command = spyOn(wire, "command").mockResolvedValue(null);
	restores.push(() => can.mockRestore(), () => onConnection.mockRestore(), () => subscribe.mockRestore(), () => command.mockRestore());
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { useWorkAsks, answerWork, ANSWERED_MS } = await import("../src/deskWork");
	let seen: { id: string; by?: string }[] = [];
	function Probe() {
		seen = useWorkAsks(["powerhouse"]).map((one) => ({ id: one.ask.id, ...(one.answered ? { by: one.answered.by } : {}) }));
		return null;
	}
	const root = createRoot(document.createElement("div"));
	await act(async () => root.render(<Probe />));
	expect([...views.keys()].sort()).toEqual(["deskAnswers", "deskAsks"]);
	const two = [ask, { ...ask, id: "op-2", at: 6 }];
	await act(async () => views.get("deskAsks")!.snapshot(two));
	expect(seen).toEqual([{ id: "op-1" }, { id: "op-2" }]);
	// The phone answers op-1 first; the card leaves before the answer is heard, and says who once it is.
	const answered: DeskAnswered = { id: "op-1", deskId: "powerhouse", personaId: "laszlo", answer: "deny", by: "George's iPhone", at: 7 };
	await act(async () => views.get("deskAsks")!.snapshot([two[1]!]));
	await act(async () => views.get("deskAnswers")!.snapshot([answered]));
	expect(seen).toEqual([{ id: "op-1", by: "George's iPhone" }, { id: "op-2" }]);
	// This window answers op-2: it just goes, with nothing more to say.
	await answerWork("powerhouse", "op-2", "once");
	await act(async () => views.get("deskAnswers")!.snapshot([answered, { ...answered, id: "op-2", answer: "once", by: "Mac Studio" }]));
	await act(async () => views.get("deskAsks")!.snapshot([]));
	expect(seen).toEqual([{ id: "op-1", by: "George's iPhone" }]);
	// Losing Always must not discard a delayed winner, even if the card went first.
	let reject!: (reason: Error) => void;
	command.mockImplementationOnce(() => new Promise((_, fail) => { reject = fail; }));
	await act(async () => views.get("deskAsks")!.snapshot([{ ...ask, id: "op-3", at: 9 }]));
	const lost = answerWork("powerhouse", "op-3", "always").catch(() => null);
	await act(async () => views.get("deskAsks")!.snapshot([]));
	reject(new Error("Already answered"));
	await lost;
	await act(async () => views.get("deskAnswers")!.snapshot([{ ...answered, id: "op-3" }]));
	expect(seen.filter((one) => one.id === "op-3")).toEqual([{ id: "op-3", by: "George's iPhone" }]);
	await act(async () => new Promise((done) => setTimeout(done, ANSWERED_MS + 50)));
	expect(seen).toEqual([]);
	await act(async () => root.unmount());
}, 15_000);

test("a dropped owner connection clears activity and cannot restore a stale page", async () => {
	const { act, render, connection, pause, activity, close, sheet, DeskActivitySheet } = await devices();
	const entry = (text: string): DeskOutcome => ({ id: text, name: "Ada", deskName: "Mini", text, directory: null, action: "shell", state: "done", at: 1, reach: "workspace" });
	const notify = (state: string) => act(async () => { connection.get("powerhouse")!(state); });
	activity["powerhouse"] = [entry("first")];
	await render(<DeskActivitySheet on="powerhouse" name="Powerhouse" onClose={() => {}} />);
	const container = { get textContent() { return sheet()?.textContent ?? ""; } };
	expect(container.textContent).toContain("$ first");
	await notify("closed");
	expect(container.textContent).not.toContain("$ first");
	const release = pause();
	activity["powerhouse"] = [entry("stale")];
	await notify("open");
	await notify("closed");
	await act(async () => release());
	expect(container.textContent).not.toContain("$ stale");
	activity["powerhouse"] = [entry("fresh")];
	await notify("open");
	expect(container.textContent).toContain("$ fresh");
	await close();
});
