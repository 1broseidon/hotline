import { expect, spyOn, test } from "bun:test";
import type { Desk } from "../src/desks";
import type { DeskLink } from "../src/generated/contract";
import type { RosterEntry, Wire } from "../src/wire";
import { installDom } from "./dom";

const personal = { id: "00000000-0000-4000-8000-000000000011", name: "Personal" };
const work = { id: "00000000-0000-4000-8000-000000000022", name: "Work" };
const desks: Desk[] = ["local", "mini", "server", "laptop"].map((id) => ({
	id, name: id === "local" ? "Studio" : id, kind: id === "local" ? "local" : "remote", state: "open", origin: `ws://${id}`, token: id,
}));

test("three desks share a team; the fourth has only an owner light, its own selection and its own drafts", async () => {
	const { dom, teardown } = installDom();
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { activeDeskId, replaceDesks, setActiveDesk, wireFor, deskWire } = await import("../src/desks");
	const { useSpaceWatch, spaceDesks, switchSpace } = await import("../src/spaces");
	const { stopWatches, syncWatches, useBackgroundRosters } = await import("../src/deskWatch");
	const { SpaceSwitcher, useSpaceNotices } = await import("../src/components/SpaceSwitcher");
	const { openOnDesk } = await import("../src/useNavigation");
	const { conversationKey, readDraft, writeDraft } = await import("../src/drafts");
	const { carry } = await import("../src/serverFiles");
	const { watchThread, dmOf } = await import("../src/tape");
	const native = await import("../src/native");
	const toast = spyOn(native, "postToast").mockResolvedValue(undefined);
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	replaceDesks(desks);
	setActiveDesk("mini");
	let owner = true;
	let teammateWaiting = true;
	const subscribed = new Set<string>();
	for (const { id } of desks) {
		const line = wireFor(id);
		spyOn(line, "connect").mockImplementation(() => {});
		spyOn(line, "command").mockResolvedValue(id === "laptop" ? work : personal);
		spyOn(line, "can").mockImplementation(() => owner);
		spyOn(line, "onConnection").mockImplementation((read) => { read("open"); return () => {}; });
		spyOn(line, "subscribe").mockImplementation(((_target: unknown, handlers: { snapshot(entries: RosterEntry[]): void }) => {
			subscribed.add(id);
			handlers.snapshot([{ persona: { id: "same", name: `Secret ${id}`, goal: "" }, session: { state: "ready" }, waiting: teammateWaiting && id === "laptop" } as RosterEntry]);
			return () => subscribed.delete(id);
		}) as Wire["subscribe"]);
	}
	function Window() {
		useSpaceWatch();
		useSpaceNotices();
		const peers = useBackgroundRosters();
		return <><SpaceSwitcher compact={false} />{Object.values(peers).flat().map((e) => e.persona.name).join(",")}</>;
	}
	try {
		await act(async () => root.render(<Window />));
		await act(async () => syncWatches());
		expect(spaceDesks().map((d) => d.id)).toEqual(["local", "mini", "server"]);
		expect(container.textContent).toContain("Secret server");
		expect(container.textContent).not.toContain("Secret laptop");
		expect(container.textContent).toContain("Work needs you");
		expect(toast.mock.calls).toEqual([[`space/${work.id}`, "Work needs you", "Switch Space to review."]]);
		const key = conversationKey("same");
		writeDraft(key, { text: "Personal notes", attachments: [{ name: "plan", path: "/private", kind: "file" }] });
		const destination = deskWire();
		// A hidden tape normally lingers for a minute. Not across Spaces.
		watchThread("mini", dmOf("same"), () => {}).stop();
		expect(subscribed.has("mini")).toBe(true);
		openOnDesk("laptop", { personaId: "same", settings: true });
		expect(activeDeskId()).toBe("mini");
		await act(async () => container.querySelector<HTMLButtonElement>(".rail-space")!.click());
		for (const key of ["End", "Enter"]) {
			await act(async () => { dom.document.querySelector('[role="menu"]')!.dispatchEvent(new dom.KeyboardEvent("keydown", { key, bubbles: true })); });
		}
		expect(activeDeskId()).toBe("laptop");
		expect(spaceDesks().map((d) => d.id)).toEqual(["laptop"]);
		expect(container.textContent).not.toContain("Secret server");
		expect(readDraft(conversationKey("same"))).toEqual({ text: "", attachments: [] });
		await expect(carry(readDraft(key).attachments, undefined, destination)).rejects.toThrow("desk changed");
		await act(async () => { stopWatches(); owner = false; syncWatches(); });
		expect(subscribed.has("mini")).toBe(false);
		await act(async () => { stopWatches(); switchSpace(personal.id); syncWatches(); });
		expect(activeDeskId()).toBe("mini");
		expect(readDraft(conversationKey("same")).text).toBe("Personal notes");
		expect(subscribed.has("laptop")).toBe(false);
		expect(container.textContent).not.toContain("needs you");
		// A desk's request to allow communication has no teammate card.
		owner = true;
		teammateWaiting = false;
		spyOn(wireFor("laptop"), "command").mockResolvedValue([{ asked: true, name: "Private link" } as DeskLink]);
		await act(async () => { stopWatches(); syncWatches(); });
		expect(container.textContent).toContain("Work needs you");
		expect(container.textContent).not.toContain("Private link");
	} finally {
		await act(async () => root.unmount());
		stopWatches();
		toast.mockRestore();
		replaceDesks([]);
		await teardown();
	}
});

test("names, missing status and stale endpoint answers do not merge desks; a warm offline desk keeps its place", async () => {
	const { teardown } = installDom();
	const { replaceDesks, setActiveDesk, wireFor } = await import("../src/desks");
	const { refreshSpaces, spaceDesks } = await import("../src/spaces");
	const visible = () => spaceDesks().map((d) => d.id);
	const check = async () => { refreshSpaces(); await Promise.resolve(); await Promise.resolve(); };
	try {
		replaceDesks(desks);
		setActiveDesk("local");
		expect(visible()).toEqual(["local"]);
		spyOn(wireFor("local"), "command").mockResolvedValue(personal);
		spyOn(wireFor("mini"), "command").mockResolvedValue(personal);
		const server = spyOn(wireFor("server"), "command").mockRejectedValue(new Error("legacy"));
		spyOn(wireFor("laptop"), "command").mockResolvedValue({ ...work, name: personal.name });
		await check();
		expect(visible()).toEqual(["local", "mini"]);
		server.mockResolvedValue({ ...personal, id: "desk:local" });
		replaceDesks(desks.map((d) => d.id === "mini" ? { ...d, state: "unreachable" } : d));
		await check();
		expect(visible()).toEqual(["local", "mini"]);
		server.mockResolvedValue(personal);
		refreshSpaces();
		replaceDesks(desks.map((d) => ({ ...d, token: `${d.token}-new` })));
		await Promise.resolve();
		await Promise.resolve();
		expect(visible()).toEqual(["local"]);
	} finally {
		replaceDesks([]);
		await teardown();
	}
});
