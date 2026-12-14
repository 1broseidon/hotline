import { inOneSpace } from "./spaceFixture";
import { expect, test } from "bun:test";
import type { RosterEntry } from "../src/wire";
import { shownTeam, teamOrder } from "../src/pins";
import { installDom } from "./dom";

const entry = (id: string, more: { pin?: number; latest?: number; waiting?: boolean } = {}) =>
	({
		persona: { id, name: id.toUpperCase(), goal: "" },
		session: { personaId: id, state: "idle" },
		waiting: more.waiting ?? false,
		drawing: false,
		...(more.latest === undefined ? {} : { latest: more.latest }),
		...(more.pin === undefined ? {} : { pin: more.pin }),
	}) as unknown as RosterEntry;

const ids = (rows: { deskId: string; entry: RosterEntry }[]) => rows.map((row) => `${row.deskId}/${row.entry.persona.id}`);

test("one desk keeps the rail's order exactly", () => {
	const order = teamOrder([{ deskId: "local", entries: [entry("a", { latest: 1 }), entry("b", { latest: 9 }), entry("c", { pin: 0 })] }]);
	expect(ids(order.all)).toEqual(["local/c", "local/a", "local/b"]);
});

test("several desks list each desk's pins, then who waits on the person, then who spoke last", () => {
	const order = teamOrder([
		{ deskId: "local", entries: [entry("clementine", { latest: 10 }), entry("toad", { pin: 0, latest: 1 })] },
		{ deskId: "grizzly", entries: [entry("lou", { latest: 30 }), entry("m", { latest: 5, waiting: true }), entry("wren", { pin: 0 })] },
	]);
	expect(ids(order.pinned)).toEqual(["local/toad", "grizzly/wren"]);
	expect(ids(order.rest)).toEqual(["grizzly/m", "grizzly/lou", "local/clementine"]);
});

test("the team includes all desks and reads the current roster for the desk on screen", () => {
	const desks = [{ id: "local" }, { id: "grizzly" }];
	const here = [entry("clementine")];
	const elsewhere = { grizzly: [entry("lou")], local: [entry("stale")] };
	expect(shownTeam(desks, "local", null, here, elsewhere).map((one) => [one.deskId, one.entries.map((e) => e.persona.id)])).toEqual([
		["local", ["clementine"]],
		["grizzly", ["lou"]],
	]);
	expect(shownTeam([], "", null, here, {})).toEqual([{ deskId: "", entries: here }]);
});

test("one rail lists every desk's teammates with their desk, dims an unreachable one, and opens a teammate on its own desk", async () => {
	const { teardown } = installDom();
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { Rail } = await import("../src/components/Rail");
	const { replaceDesks, setActiveDesk, setDeskFilter, LOCAL_DESK } = await import("../src/desks");
	const desk = (id: string, name: string, kind: "local" | "remote", state?: "open" | "unreachable") => ({
		id,
		name,
		kind,
		origin: `http://127.0.0.1:1`,
		token: `token-${id}`,
		...(state === undefined ? {} : { state }),
	});
	replaceDesks([desk(LOCAL_DESK, "This computer", "local"), desk("grizzly", "grizzly", "remote", "open"), desk("lab", "lab", "remote", "open")]);
	setActiveDesk(LOCAL_DESK);
	await inOneSpace();
	replaceDesks([desk(LOCAL_DESK, "This computer", "local"), desk("grizzly", "grizzly", "remote", "open"), desk("lab", "lab", "remote", "unreachable")]);
	// Lab has been out of reach longer than its redial takes to slow down (calm.ts): away, so dimmed.
	const { observe, AWAY_MS } = await import("../src/calm");
	observe("desk:lab", false, Date.now() - AWAY_MS);
	// An older installation may have saved a desk filter. The rail must ignore it.
	localStorage.setItem("hotline.rail.desk", "grizzly");
	const picked: Array<[string, string | undefined]> = [];
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	const render = () =>
		root.render(
			<Rail
				entries={[entry("clementine", { latest: 10 })]}
				elsewhere={{ grizzly: [entry("lou", { latest: 20 })], lab: [entry("wren", { latest: 5 })] }}
				selectedId="clementine"
				seen={{ clementine: 10 }}
				onSelect={(id, deskId) => picked.push([id, deskId])}
				onEdit={() => {}}
				onArchive={() => {}} onDelete={() => {}}
				onPin={() => {}}
				onArrange={() => {}}
				onLead={() => {}}

				onNew={() => {}}
				settings={null}
				search={null}
				deskKey={null}
			/>,
		);
	const labels = () => [...container.querySelectorAll("[data-teammate-row]")].map((row) => row.getAttribute("aria-label"));
	try {
		await act(async () => render());
		expect(labels()).toEqual(["LOU · grizzly, unread", "CLEMENTINE", "WREN · lab, unread, unreachable"]);
		expect(container.querySelector('[aria-label="WREN · lab, unread, unreachable"]')!.hasAttribute("data-offline")).toBe(true);
		await act(async () => {
			(container.querySelector('[aria-label="LOU · grizzly, unread"]') as unknown as HTMLElement).click();
			(container.querySelector('[aria-label="CLEMENTINE"]') as unknown as HTMLElement).click();
		});
		expect(picked).toEqual([
			["lou", "grizzly"],
			["clementine", undefined],
		]);
		expect(container.querySelector(".account-name, [aria-label='Desks']")).toBeNull();
	} finally {
		await act(async () => {
			root.unmount();
		});
		setDeskFilter(null);
		replaceDesks([]);
		await teardown();
	}
});

test("a teammate of another desk has its picture read from that desk, not the one on screen", async () => {
	const { teardown } = installDom();
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { spyOn } = await import("bun:test");
	const { Rail } = await import("../src/components/Rail");
	const { forgetAvatars } = await import("../src/avatars");
	const { replaceDesks, setActiveDesk, wireFor, LOCAL_DESK } = await import("../src/desks");
	const desk = (id: string, kind: "local" | "remote") => ({ id, name: id, kind, origin: "http://127.0.0.1:1", token: `token-${id}`, ...(kind === "remote" ? { state: "open" as const } : {}) });
	replaceDesks([desk(LOCAL_DESK, "local"), desk("grizzly", "remote")]);
	setActiveDesk(LOCAL_DESK);
	await inOneSpace();
	forgetAvatars();
	const asked: string[] = [];
	const answer = (deskId: string) =>
		spyOn(wireFor(deskId), "command").mockImplementation((async (cmd: string, params: { personaId: string }) => {
			asked.push(`${deskId}:${cmd}:${params.personaId}`);
			return { name: "face", mimeType: "image/png", size: 1, offset: 0, data: "AA==" };
		}) as never);
	const spies = [answer(LOCAL_DESK), answer("grizzly")];
	const faced = (id: string, hash: string, more: { pin?: number } = {}) => ({ ...entry(id, more), persona: { id, name: id.toUpperCase(), goal: "", avatar: { hash } } }) as unknown as RosterEntry;
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	try {
		await act(async () =>
			root.render(
				<Rail
					entries={[faced("clementine", "hash-c")]}
					elsewhere={{ grizzly: [faced("ghost", "hash-g", { pin: 0 }), faced("lou", "hash-l")] }}
					selectedId="clementine"
					seen={{}}
					onSelect={() => {}}
					onEdit={() => {}}
					onArchive={() => {}} onDelete={() => {}}
					onPin={() => {}}
					onArrange={() => {}}
					onLead={() => {}}
					onNew={() => {}}
					settings={null}
					search={null}
					deskKey={null}
				/>,
			),
		);
		await act(async () => new Promise((resolve) => setTimeout(resolve, 0)));
		expect(asked.sort()).toEqual([`grizzly:avatar.read:ghost`, `grizzly:avatar.read:lou`, `${LOCAL_DESK}:avatar.read:clementine`].sort());
		expect(container.querySelectorAll("img.avatar-picture")).toHaveLength(3);
	} finally {
		await act(async () => {
			root.unmount();
		});
		for (const spy of spies) spy.mockRestore();
		forgetAvatars();
		replaceDesks([]);
		await teardown();
	}
});

test("in the faces-only rail a face grows out over its own row to the right: the same face, then the name", async () => {
	const { teardown } = installDom();
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { Rail } = await import("../src/components/Rail");
	const { replaceDesks, setActiveDesk, setDeskFilter, LOCAL_DESK } = await import("../src/desks");
	replaceDesks([{ id: LOCAL_DESK, name: "This computer", kind: "local", origin: "http://127.0.0.1:1", token: "token" }]);
	setActiveDesk(LOCAL_DESK);
	setDeskFilter(null);
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	try {
		await act(async () =>
			root.render(
				<Rail
					entries={[entry("huck", { latest: 10 })]}
					selectedId={null}
					seen={{ huck: 10 }}
					onSelect={() => {}}
					onEdit={() => {}}
					onArchive={() => {}} onDelete={() => {}}
					onPin={() => {}}
					onArrange={() => {}}
					onLead={() => {}}

					onNew={() => {}}
					compact
					settings={null}
					search={null}
					deskKey={null}
				/>,
			),
		);
		const row = container.querySelector<HTMLElement>("[data-teammate-row]")!;
		expect(document.querySelector(".rail-tip")).toBeNull();
		await act(async () => row.focus());
		const tip = document.querySelector<HTMLElement>(".rail-tip")!;
		expect(tip.textContent).toContain("HUCK");
		// The card carries the row's own face at its start, where the row's stands.
		expect(tip.querySelector(".rail-tip-face [aria-hidden], .rail-tip-face img, .rail-tip-face span")).not.toBeNull();
		expect(tip.style.getPropertyValue("--row")).not.toBe("");
		await act(async () => row.blur());
		expect(document.querySelector(".rail-tip")).toBeNull();
	} finally {
		await act(async () => root.unmount());
		container.remove();
		teardown();
	}
});
