import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import type { SpaceMembersAnswer } from "../src/generated/contract";
import { installDom } from "./dom";
import { dfamMembers } from "./spaceMembersFixture";

let teardown: () => Promise<void>;
let restores: (() => void)[];
let intervals: number[];

beforeEach(() => {
	({ teardown } = installDom());
	restores = [];
	intervals = [];
	const origSet = globalThis.setInterval;
	const origClear = globalThis.clearInterval;
	const set = spyOn(globalThis, "setInterval").mockImplementation(((fn: () => void, ms?: number) => {
		const id = origSet(() => {}, 60_000) as unknown as number;
		intervals.push(ms ?? 0);
		void fn;
		return id;
	}) as unknown as typeof setInterval);
	const clear = spyOn(globalThis, "clearInterval").mockImplementation(((id: number) => {
		origClear(id);
	}) as unknown as typeof clearInterval);
	restores.push(() => set.mockRestore(), () => clear.mockRestore());
});

afterEach(async () => {
	const { replaceDesks } = await import("../src/desks");
	for (const restore of restores.reverse()) restore();
	replaceDesks([]);
	await teardown();
});

test("useSpaceMembers and useDeskLinks subscribe to spaceMembers push with zero polling when spaceMembersPush is advertised", async () => {
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { LOCAL_DESK, replaceDesks, wireFor } = await import("../src/desks");
	const { useSpaceMembers } = await import("../src/spaces");
	const { useDeskLinks } = await import("../src/deskLinks");

	replaceDesks([{ id: LOCAL_DESK, name: "This computer", kind: "local", origin: "ws://127.0.0.1:1", token: "t" }]);
	const wire = wireFor(LOCAL_DESK);
	let push: ((answer: SpaceMembersAnswer | null) => void) | null = null;
	let linkReads = 0;
	let memberReads = 0;
	const can = spyOn(wire, "can").mockImplementation((name: string) => name === "spaceMembersPush");
	const onConnection = spyOn(wire, "onConnection").mockImplementation((watch) => {
		watch("open");
		return () => {};
	});
	const subscribe = spyOn(wire, "subscribe").mockImplementation(((target: unknown, handlers: { snapshot(answer: unknown): void }) => {
		expect(target).toEqual({ view: "spaceMembers" });
		push = (answer) => handlers.snapshot(answer);
		return () => {};
	}) as typeof wire.subscribe);
	const command = spyOn(wire, "command").mockImplementation((async (cmd: string) => {
		if (cmd === "spaces.members") memberReads++;
		if (cmd === "desks.links") {
			linkReads++;
			return [];
		}
		return null;
	}) as typeof wire.command);
	restores.push(() => can.mockRestore(), () => onConnection.mockRestore(), () => subscribe.mockRestore(), () => command.mockRestore());

	let seenSpace = "";
	function Probe() {
		const list = useSpaceMembers();
		const links = useDeskLinks();
		seenSpace = list?.space.name ?? "";
		return <span>{seenSpace}:{links.length}</span>;
	}
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	try {
		await act(async () => root.render(<Probe />));
		expect(subscribe).toHaveBeenCalledTimes(1);
		// Zero 4–5s polling timers created when push is advertised!
		expect(intervals).toEqual([]);
		expect(memberReads).toBe(0);
		expect(linkReads).toBe(1);

		const snapshot = dfamMembers();
		await act(async () => {
			push?.(snapshot);
			await new Promise((resolve) => setTimeout(resolve, 0));
		});
		expect(seenSpace).toBe("DFAM");
		expect(linkReads).toBe(2);
		expect(memberReads).toBe(0);
	} finally {
		await act(async () => root.unmount());
	}
});

test("useSpaceMembers falls back to 4s polling when spaceMembersPush is not advertised or refused", async () => {
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { LOCAL_DESK, replaceDesks, wireFor } = await import("../src/desks");
	const { useSpaceMembers } = await import("../src/spaces");

	replaceDesks([{ id: LOCAL_DESK, name: "This computer", kind: "local", origin: "ws://127.0.0.1:2", token: "t" }]);
	const wire = wireFor(LOCAL_DESK);
	const can = spyOn(wire, "can").mockReturnValue(false);
	const onConnection = spyOn(wire, "onConnection").mockImplementation((watch) => {
		watch("open");
		return () => {};
	});
	const command = spyOn(wire, "command").mockResolvedValue(dfamMembers() as never);
	restores.push(() => can.mockRestore(), () => onConnection.mockRestore(), () => command.mockRestore());

	function Probe() {
		return <span>{useSpaceMembers()?.space.name ?? ""}</span>;
	}
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	try {
		await act(async () => root.render(<Probe />));
		expect(intervals).toContain(4000);
		expect(command).toHaveBeenCalledWith("spaces.members", {});
	} finally {
		await act(async () => root.unmount());
	}
});

test("useDeskTags refreshes on spaceMembers push instead of 5s polling when advertised", async () => {
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { LOCAL_DESK, replaceDesks, wireFor } = await import("../src/desks");
	const { useDeskTags } = await import("../src/components/DeskTags");

	replaceDesks([{ id: LOCAL_DESK, name: "Local", kind: "local", origin: "ws://127.0.0.1:3", token: "t" }]);
	const wire = wireFor(LOCAL_DESK);
	let push: ((answer: SpaceMembersAnswer | null) => void) | null = null;
	let tagReads = 0;
	const can = spyOn(wire, "can").mockImplementation((name: string) => name === "deskTags" || name === "spaceMembersPush");
	const onConnection = spyOn(wire, "onConnection").mockImplementation((watch) => {
		watch("open");
		return () => {};
	});
	const subscribe = spyOn(wire, "subscribe").mockImplementation(((target: unknown, handlers: { snapshot(answer: unknown): void }) => {
		expect(target).toEqual({ view: "spaceMembers" });
		push = (answer) => handlers.snapshot(answer);
		return () => {};
	}) as typeof wire.subscribe);
	const command = spyOn(wire, "command").mockImplementation((async (cmd: string) => {
		if (cmd === "desks.tags") {
			tagReads++;
			return { teammates: true, computers: false, relayCapable: false, relayId: LOCAL_DESK, spaceRelay: { base: null, revision: 1, offer: null, affected: [], away: [], ready: [] } };
		}
		return null;
	}) as typeof wire.command);
	restores.push(() => can.mockRestore(), () => onConnection.mockRestore(), () => subscribe.mockRestore(), () => command.mockRestore());

	function Probe() {
		const tags = useDeskTags([[LOCAL_DESK, "a"]]);
		return <span>{tags.relay ?? "none"}</span>;
	}
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	try {
		await act(async () => root.render(<Probe />));
		await act(async () => { await new Promise((resolve) => setTimeout(resolve, 0)); });
		expect(tagReads).toBe(1);
		expect(intervals).toEqual([]);
		await act(async () => {
			push?.(dfamMembers());
			await new Promise((resolve) => setTimeout(resolve, 0));
		});
		expect(tagReads).toBe(2);
	} finally {
		await act(async () => root.unmount());
	}
});

test("PendingMove refreshes on spaceMembers push instead of 4s polling when advertised", async () => {
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { LOCAL_DESK, replaceDesks, wireFor } = await import("../src/desks");
	const { PendingMove } = await import("../src/components/MoveTeammate");

	replaceDesks([{ id: LOCAL_DESK, name: "Studio", kind: "local", origin: "ws://127.0.0.1:4", token: "t" }]);
	const wire = wireFor(LOCAL_DESK);
	let push: ((answer: SpaceMembersAnswer | null) => void) | null = null;
	let moveChecks = 0;
	const can = spyOn(wire, "can").mockImplementation((name: string) => name === "teammateMove" || name === "spaceMembersPush");
	const onConnection = spyOn(wire, "onConnection").mockImplementation((watch) => {
		watch("open");
		return () => {};
	});
	const subscribe = spyOn(wire, "subscribe").mockImplementation(((target: unknown, handlers: { snapshot(answer: unknown): void }) => {
		expect(target).toEqual({ view: "spaceMembers" });
		push = (answer) => handlers.snapshot(answer);
		return () => {};
	}) as typeof wire.subscribe);
	const command = spyOn(wire, "command").mockImplementation((async (cmd: string) => {
		if (cmd === "spaces.move") moveChecks++;
		return null;
	}) as typeof wire.command);
	restores.push(() => can.mockRestore(), () => onConnection.mockRestore(), () => subscribe.mockRestore(), () => command.mockRestore());

	const list = dfamMembers();
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	try {
		await act(async () => root.render(<PendingMove source={LOCAL_DESK} list={list} />));
		expect(moveChecks).toBe(1);
		expect(intervals).toEqual([]);
		await act(async () => {
			push?.(list);
			await new Promise((resolve) => setTimeout(resolve, 0));
		});
		expect(moveChecks).toBe(2);
	} finally {
		await act(async () => root.unmount());
	}
});
