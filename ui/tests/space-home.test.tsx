import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import type { HomePlan, HomeStatus, SpaceMembersAnswer } from "../src/generated/contract";
import { installDom } from "./dom";

let teardown: () => Promise<void>;
const restore: (() => void)[] = [];
beforeEach(() => { ({ teardown } = installDom()); });
afterEach(async () => {
	for (const fn of restore.splice(0)) fn();
	(await import("../src/desks")).replaceDesks([]);
	await teardown();
});

async function panel(start: HomeStatus["phase"] = "original", foreign = false) {
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { wireFor, replaceDesks, setActiveDesk, allDesks, LOCAL_DESK } = await import("../src/desks");
	const { SpaceHome } = await import("../src/components/SpaceHome");
	replaceDesks([
		{ id: LOCAL_DESK, name: "Studio", kind: "local", origin: "ws://localhost:2010", token: "studio" },
		{ id: "server", name: "Powerhouse", kind: "remote", origin: "ws://localhost:2011", token: "server", state: "open" },
		{ id: "other", name: "Work", kind: "remote", origin: "ws://localhost:2012", token: "work", state: "open" },
	]);
	setActiveDesk("other");
	const list: SpaceMembersAnswer = {
		space: { id: "dfam", name: "DFAM" }, comms: true, devices: [], records: [], log: [],
		desks: [
			{ deskId: "studio", name: "Mac Studio", self: true, state: "inSpace", kind: "desktop", key: "a" },
			{ deskId: "server", name: "Powerhouse", self: false, state: "inSpace", kind: "server", key: "b" },
		],
	};
	const plan: HomePlan = {
		id: "move", root: "a", from: { desk: "studio", admission: "a" }, to: { desk: "server", admission: "b" },
		digest: "digest", bytes: 1200, teammates: ["Ada"], messages: 14, memories: 1, schedules: 2, background: 1,
	};
	const status: HomeStatus = {
		here: "studio", home: start === "committed" ? null : "studio", root: "a", phase: start,
		servers: [plan.to], backup: null, plan: start === "original" ? null : plan,
	};
	const log: { id: string; cmd: string; params: unknown }[] = [];
	for (const id of [LOCAL_DESK, "server", "other"]) {
		const wire = wireFor(id);
		const stub = spyOn(wire, "command").mockImplementation((async (cmd: string, params: unknown) => {
			log.push({ id, cmd, params });
			if (cmd === "spaces.previewHome") return plan;
			if (cmd === "spaces.computers") return { here: id, root: "a", home: "studio", hosts: [
				{ id: "studio", admission: "a" }, { id: "server", admission: foreign ? "replaced" : "b" },
			] };
			if (cmd === "spaces.allowHome") return status.plan ? "staged" : "ticket";
			if (cmd === "spaces.prepareHome") Object.assign(status, { phase: "ready", plan });
			if (cmd === "spaces.finishHome") Object.assign(status, { phase: "moved", home: "server" });
			if (cmd === "spaces.cancelHome") Object.assign(status, { phase: "original", plan: null });
			return structuredClone(status);
		}) as typeof wire.command);
		restore.push(() => stub.mockRestore());
	}
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	await act(async () => root.render(<SpaceHome list={list} desks={allDesks()} nameOf={(d) => d.name} />));
	const button = (label: string) => [...container.querySelectorAll<HTMLButtonElement>("button, input")].find((b) => b.getAttribute("aria-label") === label || b.textContent === label);
	const press = async (label: string) => {
		const b = button(label);
		if (!b) throw new Error(`Missing ${label} in ${container.textContent}`);
		await act(async () => b.click());
	};
	const review = async () => {
		await press("Move Home");
		await press("Review move to Powerhouse");
	};
	const close = async () => {
		await act(async () => root.unmount());
		expect(log.some((e) => e.id === "other")).toBe(false);
	};
	return { log, plan, container, button, press, review, close };
}

test("review stays local, a verified copy stays inert, and resuming schedules needs a second decision", async () => {
	const { log, plan, button, press, review, close, container } = await panel();
	await review();
	expect(log.every((e) => e.id === "local")).toBe(true);
	expect(container.textContent).toContain("14 messages");
	await press("Prepare copy");
	expect(log.at(-1)).toEqual({ id: "local", cmd: "spaces.prepareHome", params: { plan, permit: "ticket" } });
	expect(button("Move Home")?.disabled).toBe(true);
	expect(container.textContent).toContain("Required to move · 1 teammate · 2 schedules");
	await press("Resume background work");
	await press("Move Home");
	expect(log.at(-2)?.cmd).toBe("spaces.allowHome");
	expect(log.at(-1)).toEqual({ id: "local", cmd: "spaces.finishHome", params: { transfer: plan.id, resumeBackground: true } });
	expect(container.textContent).toContain("Powerhouse now runs");
	expect(container.textContent).toContain("Approve project access on each desk that shares a folder");
	await close();
});

test("a replaced server sees no teammate names and never receives an approval", async () => {
	const { log, review, press, container, close } = await panel("original", true);
	await review();
	await press("Prepare copy");
	expect(container.textContent).toContain("A desk changed");
	expect(log.filter((e) => e.id === "server").map((e) => e.cmd)).toEqual(["spaces.computers"]);
	expect(log.some((e) => e.cmd === "spaces.prepareHome")).toBe(false);
	await close();
});

test("a reopened prepared transfer may be discarded without starting a new job", async () => {
	const { press, log, close } = await panel("ready");
	await press("Cancel");
	expect(log.map((e) => e.cmd)).toEqual(["spaces.home", "spaces.cancelHome"]);
	await close();
});

test("an interrupted copy cannot silently become a commitment", async () => {
	const { press, button, log, close } = await panel("preparing");
	expect(button("Move Home")).toBeUndefined();
	await press("Discard copy");
	expect(log.at(-1)?.cmd).toBe("spaces.cancelHome");
	await close();
});

test("after retirement the only action is to resume the same transfer", async () => {
	const { press, button, log, close, plan } = await panel("committed");
	expect(button("Cancel")).toBeUndefined();
	await press("Resume");
	expect(log.map((e) => e.cmd)).toEqual(["spaces.home", "spaces.finishHome"]);
	expect(log.at(-1)?.params).toEqual({ transfer: plan.id, resumeBackground: false });
	await close();
});
