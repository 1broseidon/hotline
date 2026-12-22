import { expect, spyOn, test } from "bun:test";
import { installDom } from "./dom";

async function firstRun(upgraded: boolean, personal = false) {
	const { teardown } = installDom();
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { LOCAL_DESK, replaceDesks, wireFor } = await import("../src/desks");
	const { SpaceSetup } = await import("../src/components/SpaceSetup");
	replaceDesks([{ id: LOCAL_DESK, name: "Mini", kind: "local", origin: "http://127.0.0.1:1", token: "test" }]);
	const line = wireFor(LOCAL_DESK);
	const ready = spyOn(line, "onConnection").mockImplementation((watch) => { watch("open"); return () => {}; });
	const supported = spyOn(line, "can").mockImplementation((cap) => cap === "spaceSetup");
	const id = "a34ff701-e4dd-4be2-b225-9d9f36ed5643";
	let space = personal ? { id, name: "Personal" } : upgraded ? { id, name: "Mini" } : null;
	const mutations: unknown[] = [];
	const ask = spyOn(line, "command").mockImplementation((async (cmd: string, params: { name?: string; ack?: string }) => {
		if (cmd === "spaces.status") return space;
		if (cmd !== "spaces.setup") return null;
		if (params.name || params.ack) mutations.push(params);
		if (params.name) space = { id, name: params.name };
		if (params.ack === id) upgraded = false;
		return { space, upgraded, coming: [], asks: [], phones: [] };
	}) as typeof line.command);
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	const click = (text: string) => act(async () => [...container.querySelectorAll("button")].find((b) => b.textContent === text)!.click());
	try {
		await act(async () => root.render(<SpaceSetup>Team list</SpaceSetup>));
		if (personal) {
			expect(container.textContent).toBe("Team list");
			expect(mutations).toEqual([]);
			return;
		}
		expect(container.textContent).not.toContain("Team list");
		if (upgraded) {
			expect(container.textContent).toContain("Mini");
			await click("Got it");
			expect(mutations).toEqual([{ ack: id }]);
		} else {
			expect(container.textContent).toContain("Join a Space");
			await click("Start a Space");
			expect(container.querySelector("input")?.value).toBe("Personal");
			await click("Back");
			expect(mutations).toEqual([]);
			expect(container.textContent).not.toContain("Team list");
			await click("Start a Space");
			await click("Continue");
			expect(mutations).toEqual([{ name: "Personal" }]);
		}
		expect(container.textContent).toBe("Team list");
	} finally {
		await act(async () => root.unmount());
		ask.mockRestore();
		supported.mockRestore();
		ready.mockRestore();
		replaceDesks([]);
		await teardown();
	}
}

test("a new Personal Space opens the team without a setup prompt", () => firstRun(false, true));
test("a desk that explicitly left a Space still has the choice to start or join", () => firstRun(false));
test("an upgrade acknowledges the exact desk Space without naming it again", () => firstRun(true));
