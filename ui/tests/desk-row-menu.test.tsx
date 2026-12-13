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

type State = "connecting" | "open" | "unreachable" | "revoked" | "outdated";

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

async function settings(state: State, separate = false, peer: { id: string; name: string } | Error | null = null, onAddDesk: (target?: { deskId: string; name: string }) => void = () => {}, review?: string) {
	const { wireFor, replaceDesks, setActiveDesk, LOCAL_DESK } = await import("../src/desks");
	replaceDesks(await list(state));
	setActiveDesk(LOCAL_DESK);
	const own = wireFor(LOCAL_DESK);
	const command = spyOn(own, "command").mockImplementation((async (cmd: string, params: unknown) => {
		asked.push({ cmd, params });
		if (cmd === "spaces.status" && separate) return { id: "a34ff701-e4dd-4be2-b225-9d9f36ed5643", name: "Personal" };
		if (cmd === "desks.unlink") links = [];
		if (cmd === "desks.links") return links;
		return null;
	}) as typeof own.command);
	const other = wireFor("grizzly");
	const remote = spyOn(other, "command").mockImplementation((async (cmd: string) => {
		if (cmd === "spaces.status" && peer instanceof Error) throw peer;
		if (cmd === "spaces.status") return separate ? { id: "f34ff701-e4dd-4be2-b225-9d9f36ed5643", name: "Personal" } : peer && { ...peer };
		return [];
	}) as typeof other.command);
	restores.push(() => command.mockRestore(), () => remote.mockRestore());
	const { refreshSpaces } = await import("../src/spaces");
	refreshSpaces();
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { DesksSection } = await import("../src/components/DesksSection");
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	await act(async () => root.render(<DesksSection onAddDesk={onAddDesk} review={review} />));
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

/*
 * The version floor (task-606): a desk on 0.52 or older is kept in the list, said plainly to need an
 * update, never offered a link, and still unlinked or forgotten from its row. A link to such a desk
 * says so too, once on the row.
 */
test("a desk on 0.52 or older is listed as needing an update, its link kept, and is never offered a link", async () => {
	links = [link({ state: "outdated", error: "Update that desk first." })];
	const { container, root, act } = await settings("outdated");
	expect(container.textContent).toContain("Needs update");
	expect(container.textContent).not.toContain("Linked · needs update");
	// The row's detail says it in words, and its tip says what to do.
	const detail = [...container.querySelectorAll(".set-row-detail")].find((one) => one.textContent?.includes("Needs update"));
	expect(detail?.getAttribute("data-tone")).toBe("warn");
	expect(detail?.getAttribute("title")).toContain("Update that desk first");
	await act(async () => more(container)!.click());
	await act(async () => new Promise((done) => setTimeout(done, 20)));
	const words = items().map((one) => one.textContent);
	expect(words).not.toContain("Link teammates");
	expect(words).toContain("Unlink…");
	expect(words).toContain("Forget…");
	await act(async () => root.unmount());
});

test("a link to a desk gone back to 0.52 says so on a desk that is otherwise reached", async () => {
	links = [link({ state: "outdated", error: "Update that desk first." })];
	const { container, root, act } = await settings("open");
	expect(container.textContent).toContain("Linked · needs update");
	const { linkWords } = await import("../src/deskLinks");
	expect(linkWords(links[0]!)).toBe("Update that desk first");
	await act(async () => root.unmount());
});

test("an open desk with no link is offered one; one on 0.52 or older is not", async () => {
	links = [];
	for (const [state, offered] of [["open", true], ["outdated", false]] as const) {
		const { container, root, act } = await settings(state);
		await act(async () => more(container)!.click());
		await act(async () => new Promise((done) => setTimeout(done, 20)));
		expect(items().some((one) => one.textContent === "Link teammates")).toBe(offered);
		await act(async () => root.unmount());
		for (const restore of restores.splice(0).reverse()) restore();
	}
});

test("two Spaces called Personal stay separate; management can forget but not merge them", async () => {
	links = [];
	const { container, root, act } = await settings("open", true);
	expect(container.textContent).toContain("Other desks");
	await act(async () => container.querySelector<HTMLButtonElement>('button[aria-label="Space options"]')!.click());
	await act(async () => new Promise((done) => setTimeout(done, 20)));
	expect(items().map((one) => one.textContent)).toContain("Rename Space…");
	await act(async () => items().find((one) => one.textContent === "Rename Space…")!.click());
	await act(async () => [...container.querySelectorAll("button")].find((one) => one.textContent === "Cancel")!.click());
	await act(async () => more(container)!.click());
	await act(async () => new Promise((done) => setTimeout(done, 20)));
	expect(items().map((one) => one.textContent)).toContain("Forget…");
	expect(items().map((one) => one.textContent)).not.toContain("Link teammates");
	await act(async () => root.unmount());
});

test("leaving a Space needs confirmation and sends the local ID, not the name shared by two teams", async () => {
	links = [];
	const { container, root, act } = await settings("open", true);
	const button = (text: string) => [...container.querySelectorAll("button")].find((one) => one.textContent === text)!;
	const ask = async () => {
		await act(async () => container.querySelector<HTMLButtonElement>('button[aria-label="Space options"]')!.click());
		await act(async () => new Promise((done) => setTimeout(done, 20)));
		await act(async () => items().find((one) => one.textContent === "Leave Space…")!.click());
		expect(container.textContent).toContain("Leave Personal?");
	};
	await ask();
	await act(async () => button("Cancel").click());
	expect(asked.some(({ cmd }) => cmd === "spaces.leave")).toBe(false);
	await ask();
	await act(async () => button("Leave").click());
	expect(asked.filter(({ cmd }) => cmd === "spaces.leave")).toEqual([{ cmd: "spaces.leave", params: { id: "a34ff701-e4dd-4be2-b225-9d9f36ed5643" } }]);
	await act(async () => root.unmount());
});

test("creating a Space needs a name and cancelling never links or names the desk", async () => {
	links = [];
	const { container, root, act } = await settings("open");
	await act(async () => [...container.querySelectorAll("button")].find((one) => one.textContent === "Create Space")!.click());
	expect(container.querySelector('input[aria-label="Space name"]')).not.toBeNull();
	expect(container.querySelector<HTMLButtonElement>('button[type="submit"]')!.disabled).toBe(true);
	await act(async () => [...container.querySelectorAll("button")].find((one) => one.textContent === "Cancel")!.click());
	expect(asked.filter(({ cmd }) => cmd === "spaces.rename" || cmd === "desks.link")).toEqual([]);
	await act(async () => root.unmount());
});

test("Link sends the Space IDs from the question, with null for an ungrouped desk", async () => {
	links = [];
	const peer = { id: "a34ff701-e4dd-4be2-b225-9d9f36ed5643", name: "Work" };
	const { container, root, act } = await settings("open", false, peer);
	const ask = async () => {
		await act(async () => more(container)!.click());
		await act(async () => new Promise((done) => setTimeout(done, 20)));
		await act(async () => items().find((one) => one.textContent === "Link teammates")!.click());
	};
	const confirm = () => [...container.querySelectorAll("button")].find((one) => one.textContent === "Link");
	await ask();
	expect(container.textContent).toContain("in Work?");
	expect(confirm()).toBeDefined();
	// A new membership with the same name needs a new question.
	peer.id = "f34ff701-e4dd-4be2-b225-9d9f36ed5643";
	const { refreshSpaces } = await import("../src/spaces");
	await act(async () => refreshSpaces());
	expect(confirm()).toBeUndefined();
	expect(asked.some(({ cmd }) => cmd === "desks.link")).toBe(false);
	await ask();
	await act(async () => confirm()!.click());
	expect(asked.filter(({ cmd }) => cmd === "desks.link")).toEqual([
		{ cmd: "desks.link", params: { deskId: "grizzly", expected: { local: null, peer: peer.id } } },
	]);
	await act(async () => root.unmount());
});


test("after unlink, an older owner sees how to pair again, not a grant to join a Space", async () => {
	const routes: unknown[] = [];
	const { container, root, act } = await settings("open", false, new Error("Desk only, or pair again."), (route) => routes.push(route));
	const menu = async () => {
		await act(async () => more(container)!.click());
		await act(async () => new Promise((done) => setTimeout(done, 20)));
		return items().map((one) => one.textContent);
	};
	expect(await menu()).toContain("Unlink…");
	await act(async () => items().find((one) => one.textContent === "Unlink…")!.click());
	await act(async () => [...container.querySelectorAll("button")].find((one) => one.textContent === "Unlink")!.click());
	expect(container.textContent).toContain("Pair again to link teammates");
	expect(await menu()).toEqual(["Pair again…", "Forget…"]);
	await act(async () => items()[0]!.click());
	// No remaining teammate link to pin: use ordinary owner pairing, not Finish setup.
	expect(routes).toEqual([undefined]);
	expect(asked.some(({ cmd }) => cmd === "desks.link")).toBe(false);
	const { wireFor } = await import("../src/desks");
	const { refreshSpaces } = await import("../src/spaces");
	const status = spyOn(wireFor("grizzly"), "command").mockResolvedValue(null);
	restores.push(() => status.mockRestore());
	await act(async () => refreshSpaces());
	expect(container.textContent).not.toContain("Pair again");
	expect(await menu()).toEqual(["Link teammates", "Forget…"]);
	await act(async () => root.unmount());
});

test("a temporary status error neither suggests pairing again nor lets the desk link", async () => {
	links = [];
	const { container, root, act } = await settings("open", false, new Error("Disconnected"));
	await act(async () => more(container)!.click());
	await act(async () => new Promise((done) => setTimeout(done, 20)));
	expect(container.textContent).not.toContain("Pair again");
	expect(items().map((one) => one.textContent)).toEqual(["Forget…"]);
	await act(async () => root.unmount());
});


test("Finish setup targets the linked desk, without touching the teammate grant", async () => {
	links = [link({ deskId: "beastie-id", name: "Beastie", state: "connected" })];
	const routes: unknown[] = [];
	const { container, root, act } = await settings("open", true, null, (route) => routes.push(route));
	expect(container.textContent).not.toContain("this window");
	expect(container.textContent).toContain("3 desks");
	expect(container.textContent).toContain("Linked · Pair to chat");
	expect(container.textContent!.indexOf("Beastie")).toBeLessThan(container.textContent!.indexOf("Other desks"));
	await act(async () => [...container.querySelectorAll("button")].find((one) => one.textContent === "Finish setup")!.click());
	expect(routes).toEqual([{ deskId: "beastie-id", name: "Beastie" }]);
	expect(asked.some(({ cmd }) => cmd === "desks.unlink" || cmd === "desks.link")).toBe(false);
	await act(async () => root.unmount());
});

test("owner pairing offers the Space decision in place, without granting it implicitly", async () => {
	links = [];
	const { container, root, act, move } = await settings("connecting", false, null, undefined, "grizzly");
	expect(container.textContent).not.toContain("in Personal?");
	await move("open");
	expect(container.textContent).toContain("in Personal?");
	await act(async () => [...container.querySelectorAll("button")].find((one) => one.textContent === "Cancel")!.click());
	await move("open");
	expect(container.textContent).not.toContain("in Personal?");
	expect(asked.some(({ cmd }) => cmd === "desks.link")).toBe(false);
	await act(async () => root.unmount());
});

test("finishing an existing link never asks to link again", async () => {
	const { container, root, act } = await settings("open", false, null, undefined, "grizzly");
	expect(container.textContent).not.toContain("Finish setup");
	expect(container.textContent).not.toContain("in Personal?");
	expect(container.textContent).toContain("Connected · Linked");
	await act(async () => root.unmount());
});
