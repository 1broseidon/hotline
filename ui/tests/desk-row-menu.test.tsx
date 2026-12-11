import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import type { DeskLink } from "../src/generated/contract";
import { installDom } from "./dom";

/*
 * A desk that can't be reached is still one the person may be done with
 * (owner, 2026-12-08): "the desk dev window keeps trying to reconnect and I
 * can't even click the … to unlink or delete it". Its row in Settings › Desks
 * moves to the top while it needs the person and back while it connects, and
 * every move of its state is a new list from the shell. Through all of it the
 * row's "…" stays the same key, its menu stays open once opened, and Unlink
 * and Forget stay there to press.
 */

const link = (fields: Partial<DeskLink> = {}): DeskLink => ({
	deskId: "grizzly",
	name: "grizzly",
	dials: true,
	state: "offline",
	teammates: [],
	takesMessages: true,
	thisDeskId: "this-desk",
	asking: false,
	asked: false,
	...fields,
});

type State = "connecting" | "open" | "unreachable" | "revoked";

let teardown: () => Promise<void>;
let restores: (() => void)[];
let asked: { cmd: string; params: unknown }[];
let links: DeskLink[];

beforeEach(() => {
	({ teardown } = installDom());
	restores = [];
	asked = [];
	links = [link()];
});

afterEach(async () => {
	const { replaceDesks } = await import("../src/desks");
	for (const restore of restores.reverse()) restore();
	replaceDesks([]);
	await teardown();
});

async function list(state: State) {
	const { LOCAL_DESK } = await import("../src/desks");
	return [
		{ id: LOCAL_DESK, name: "This computer", kind: "local" as const, origin: "http://127.0.0.1:1", token: "t-local" },
		{ id: "grizzly", name: "grizzly", kind: "remote" as const, origin: "http://127.0.0.1:2", token: "t-grizzly", state, ...(state === "unreachable" ? { error: "Connection refused" } : {}) },
	];
}

async function settings(state: State) {
	const { wireFor, replaceDesks, setActiveDesk, LOCAL_DESK } = await import("../src/desks");
	replaceDesks(await list(state));
	setActiveDesk(LOCAL_DESK);
	const own = wireFor(LOCAL_DESK);
	const command = spyOn(own, "command").mockImplementation((async (cmd: string, params: unknown) => {
		asked.push({ cmd, params });
		if (cmd === "desks.unlink") links = [];
		if (cmd === "desks.links") return links;
		return null;
	}) as typeof own.command);
	restores.push(() => command.mockRestore());
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { DesksSection } = await import("../src/components/DesksSection");
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	await act(async () => root.render(<DesksSection onAddDesk={() => {}} />));
	await act(async () => new Promise((done) => setTimeout(done, 20)));
	const move = async (next: State) => act(async () => replaceDesks(await list(next)));
	return { container, root, act, move };
}

const more = (container: HTMLElement) => container.querySelector<HTMLButtonElement>('button[aria-label="More for grizzly"]');
const items = () => [...document.querySelectorAll<HTMLButtonElement>('[role="menu"] [role="menuitem"]')];

test("a reconnecting desk's open menu stays open, the same key, with Unlink and Forget to press, in every state", async () => {
	const { container, root, act, move } = await settings("connecting");
	const key = more(container);
	expect(key).not.toBeNull();
	await act(async () => key!.click());
	await act(async () => new Promise((done) => setTimeout(done, 20)));
	expect(document.querySelector('[role="menu"]')).not.toBeNull();
	const menu = document.querySelector('[role="menu"]');
	// Its state moves as the shell retries, each a new list; the row moves to the top and back.
	for (const state of ["unreachable", "connecting", "unreachable", "open", "unreachable", "connecting"] as const) {
		await move(state);
		expect(more(container)).toBe(key);
		expect(key!.getAttribute("aria-expanded")).toBe("true");
		expect(document.querySelector('[role="menu"]')).toBe(menu);
		const words = items().map((one) => one.textContent);
		expect(words).toContain("Unlink…");
		expect(words).toContain("Forget…");
		for (const one of items()) expect(one.getAttribute("aria-disabled")).toBeNull();
		// Focus stays in the open menu, so its keys still work.
		expect(document.activeElement).toBe(menu);
	}
	await act(async () => root.unmount());
});

test("Unlink from a menu opened while connecting still reaches the desk after the row moved", async () => {
	const { container, root, act, move } = await settings("connecting");
	await act(async () => more(container)!.click());
	await act(async () => new Promise((done) => setTimeout(done, 20)));
	await move("unreachable");
	const unlink = items().find((one) => one.textContent === "Unlink…");
	await act(async () => unlink!.click());
	await move("connecting");
	const confirm = [...container.querySelectorAll("button")].find((one) => one.textContent === "Unlink");
	expect(confirm).toBeDefined();
	await move("unreachable");
	await act(async () => [...container.querySelectorAll("button")].find((one) => one.textContent === "Unlink")!.click());
	await act(async () => new Promise((done) => setTimeout(done, 20)));
	expect(asked.filter((one) => one.cmd === "desks.unlink")).toEqual([{ cmd: "desks.unlink", params: { deskId: "grizzly" } }]);
	expect(container.textContent).not.toContain("Linked");
	await act(async () => root.unmount());
});
