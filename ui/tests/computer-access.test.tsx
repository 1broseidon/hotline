import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import type { DeskAccess, DeskGrant, DeskOperation, DeskTeammate } from "../src/generated/contract";
import type { Handlers } from "../src/wire";
import { installDom } from "./dom";

const teammate: DeskTeammate = { deskId: "powerhouse", deskName: "Powerhouse", personaId: "jane", name: "Jane", stamp: "first" };
const grant: DeskGrant = { ...teammate, id: "access", policy: "ask", preview: false, folder: "/Projects/Handbook", writable: false };
const edit: DeskOperation = {
	id: "one", grant: grant.id, name: "Jane", deskName: "Powerhouse", action: "edit", folder: grant.folder,
	path: "Title.swift", detail: "With\n.padding(8)", replacement: ".padding(16)", pending: true,
};
let teardown: () => Promise<void>;
let restores: (() => void)[];

beforeEach(() => { ({ teardown } = installDom()); restores = []; });
afterEach(async () => {
	for (const restore of restores.reverse()) restore();
	(await import("../src/desks")).replaceDesks([]);
	await teardown();
});

async function settings(initial: DeskGrant[] = []) {
	const { replaceDesks, setActiveDesk, wireFor, LOCAL_DESK } = await import("../src/desks");
	replaceDesks([
		{ id: LOCAL_DESK, kind: "local", name: "Studio", origin: "ws://localhost:2010", token: "studio" },
		{ id: "powerhouse", kind: "remote", state: "open", name: "Powerhouse", origin: "ws://localhost:2011", token: "remote" },
	]);
	setActiveDesk("powerhouse");
	const local = wireFor(LOCAL_DESK);
	const other = wireFor("powerhouse");
	const data: DeskAccess = { previewAvailable: true, choices: [teammate], grants: initial, recent: [], active: [] };
	let watch: Handlers<DeskOperation> | undefined;
	const sent: { cmd: string; params: unknown }[] = [];
	const localSend = spyOn(local, "command").mockImplementation((async (cmd: string, params: unknown) => {
		if (cmd === "desks.access") return data;
		if (cmd.startsWith("desks.")) sent.push({ cmd, params });
		if (cmd === "desks.grant") data.grants = [grant];
		if (cmd === "desks.revoke") data.grants = [];
		return null;
	}) as typeof local.command);
	const foreign = spyOn(other, "command").mockResolvedValue(null);
	const subscribe = spyOn(local, "subscribe").mockImplementation(((target: unknown, h: Handlers<DeskOperation>) => {
		if (JSON.stringify(target) === '{"view":"computerAccess"}') watch = h;
		return () => { watch = undefined; };
	}) as typeof local.subscribe);
	const native = await import("../src/native");
	const pick = spyOn(native, "pickDirectory").mockResolvedValue(grant.folder);
	restores.push(() => localSend.mockRestore(), () => foreign.mockRestore(), () => subscribe.mockRestore(), () => pick.mockRestore());
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { ComputerAccess, ComputerActivity } = await import("../src/components/ComputerAccess");
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	const draw = (standing: string) => act(async () => root.render(<><ComputerAccess standing={standing} /><ComputerActivity /></>));
	await draw("live");
	const press = async (label: string) => {
		const button = [...document.querySelectorAll("button")].find((b) => b.getAttribute("aria-label") === label || b.textContent === label || (b.getAttribute("role") === "menuitem" && b.textContent?.includes(label)));
		if (!button) throw new Error(`Missing ${label} in ${document.body.textContent}`);
		await act(async () => button.click());
	};
	const show = (items: DeskOperation[]) => act(async () => watch?.snapshot(items));
	const close = async () => {
		expect(foreign.mock.calls.filter(([cmd]) => cmd.startsWith("desks."))).toHaveLength(0);
		await act(async () => root.unmount());
		expect(watch).toBeUndefined();
	};
	return { container, press, data, draw, show, close, sent };
}

test("a local folder starts read-only, asks each time and is revoked locally even when a server is open", async () => {
	const { press, sent, container, close } = await settings();
	await press("Give a teammate access");
	await press("Teammate");
	await press("Jane");
	expect(container.textContent).toContain("Ask every time");
	expect(container.querySelector<HTMLInputElement>('[role="switch"]')?.checked).toBe(false);
	await press("Choose…");
	expect(sent).toEqual([]);
	await press("Give access");
	expect(sent).toEqual([{ cmd: "desks.grant", params: { teammate, folder: grant.folder, policy: "ask", writable: false, preview: false } }]);
	await press("Access for Jane");
	await press("Revoke access");
	expect(sent.at(-1)).toEqual({ cmd: "desks.revoke", params: { grant: grant.id } });
	await close();
});

test("a new admission while editing never inherits the reviewed selection", async () => {
	const { press, data, draw, sent, container, close } = await settings([grant]);
	await press("Access for Jane");
	await press("Change access…");
	data.choices = [{ ...teammate, stamp: "second" }];
	await draw("reconnected");
	expect(container.textContent).toContain("Choose again");
	expect(container.querySelector<HTMLButtonElement>(".btn-primary")?.disabled).toBe(true);
	expect(sent).toEqual([]);
	await close();
});

test("an edit shows both literal sides, resolves once and stops by operation even outside Settings", async () => {
	const { show, close, press, container, sent } = await settings([grant]);
	await show([{ ...edit, path: "report\u202Etxt.swift" }]);
	expect(container.textContent).toContain("report⟨U+202E⟩txt.swift");
	expect([...container.querySelectorAll("pre")].map((one) => one.textContent)).toEqual([edit.detail, edit.replacement ?? ""]);
	await press("Allow once");
	await show([{ ...edit, pending: false }]);
	await press("Stop");
	await show([{ ...edit, id: "two" }]);
	await press("Decline");
	expect(sent).toEqual([
		{ cmd: "desks.decide", params: { operation: "one", allow: true } },
		{ cmd: "desks.stop", params: { operation: "one" } },
		{ cmd: "desks.decide", params: { operation: "two", allow: false } },
	]);
	await show([]);
	expect(container.querySelector("aside")).toBeNull();
	await close();
});

test("the preview switch is independent of edits and the local prompt discloses who receives the screenshot", async () => {
	const { press, sent, container, show, close } = await settings([grant]);
	await press("Access for Jane");
	await press("Change access…");
	const preview = container.querySelector<HTMLInputElement>('input[aria-label="SwiftUI previews"]')!;
	expect(preview.checked).toBe(false);
	const { act } = await import("react");
	await act(async () => preview.click());
	await press("Save changes");
	expect(sent[0]?.params).toEqual({ teammate, folder: grant.folder, policy: "ask", writable: false, preview: true });
	await show([{ ...edit, action: "preview", detail: "", replacement: null }]);
	expect(container.querySelector("aside")?.textContent).toContain("teammate and your chat");
	await close();
});
