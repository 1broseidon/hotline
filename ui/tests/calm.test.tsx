import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import type { RosterEntry } from "../src/wire";
import { installDom } from "./dom";

/*
 * Calm designs everywhere (owner, 2026-12-08): "we should not be flickering
 * things like this anywhere". A connection that drops and comes back inside
 * the grace changes nothing on screen; past it, it reconnects calmly; only
 * once it has been away as long as the desk's redial takes to slow down do
 * its teammates go grey; coming back shows at once.
 */

let teardown: () => Promise<void>;
let restores: (() => void)[];
let now: number;

beforeEach(async () => {
	({ teardown } = installDom());
	now = 1_000_000;
	const clock = spyOn(Date, "now").mockImplementation(() => now);
	restores = [() => clock.mockRestore()];
	const { forgetCalm } = await import("../src/calm");
	forgetCalm();
});

afterEach(async () => {
	const { replaceDesks } = await import("../src/desks");
	for (const restore of restores.reverse()) restore();
	replaceDesks([]);
	await teardown();
});

test("a blip shorter than the grace shows nothing, longer reconnects, settled is away, and coming back is at once", async () => {
	const { calmState, nextMove, observe, GRACE_MS, AWAY_MS, STAND_MS } = await import("../src/calm");
	expect(GRACE_MS).toBe(8_000);
	expect(AWAY_MS).toBe(300_000);
	// Never up yet: starting, then the same marks.
	expect(calmState(0, false, 0)).toBe("starting");
	expect(calmState(0, false, GRACE_MS)).toBe("reconnecting");
	// Up before: the last good look for the grace.
	expect(calmState(null, true, 5)).toBe("up");
	expect(calmState(0, true, GRACE_MS - 1)).toBe("up");
	expect(calmState(0, true, GRACE_MS)).toBe("reconnecting");
	expect(calmState(0, true, AWAY_MS - 1)).toBe("reconnecting");
	expect(calmState(0, true, AWAY_MS)).toBe("away");
	expect(nextMove(0, 1)).toBe(GRACE_MS);
	expect(nextMove(0, GRACE_MS)).toBe(AWAY_MS);
	expect(nextMove(0, AWAY_MS)).toBeNull();
	expect(nextMove(null, 1)).toBeNull();

	// A connection that flaps inside the grace keeps reading up, and its drop counts from the first.
	expect(observe("w", true, 0).calm).toBe("up");
	for (const [up, at] of [[false, 1_000], [true, 2_000], [false, 3_000], [false, 7_000]] as const) expect(observe("w", up, at).calm).toBe("up");
	expect(observe("w", false, 3_000 + GRACE_MS).calm).toBe("reconnecting");
	expect(observe("w", false, 3_000 + AWAY_MS).calm).toBe("away");
	// Back: up at once, and a drop after it has stood starts its grace over.
	expect(observe("w", true, 3_000 + AWAY_MS + 1).calm).toBe("up");
	expect(observe("w", false, 3_000 + AWAY_MS + 1 + STAND_MS).calm).toBe("up");
});

test("the rail's one notice keeps a fixed order and one string per state", async () => {
	const { connectionNotice } = await import("../src/calm");
	// A core that said it is too old wins, whatever else.
	for (const calm of ["up", "starting", "reconnecting", "away"] as const) expect(connectionNotice("outdated", calm)).toBe("Needs a newer Hotline");
	// Up says nothing.
	expect(connectionNotice("open", "up")).toBeNull();
	// A remote desk's socket to the bridge stays open while the desk is away: the calm state, read
	// with the desk's own (windowUp), says it.
	expect(connectionNotice("open", "reconnecting")).toBe("Reconnecting");
	expect(connectionNotice("open", "away")).toBe("Can't reach desk");
	// A desk that no longer pairs with this computer says so at once, whatever the grace.
	expect(connectionNotice("open", "up", { kind: "remote", state: "revoked" })).toBe("Unpaired");
	expect(connectionNotice("outdated", "up", { kind: "remote", state: "revoked" })).toBe("Needs a newer Hotline");
	// Down: nothing in the grace, then one word, then away. Connecting and closed read alike.
	for (const raw of ["connecting", "closed"] as const) {
		expect(connectionNotice(raw, "up")).toBeNull();
		expect(connectionNotice(raw, "starting")).toBeNull();
		expect(connectionNotice(raw, "reconnecting")).toBe("Reconnecting");
		expect(connectionNotice(raw, "away")).toBe("Can't reach desk");
	}
	for (const words of ["Needs a newer Hotline", "Reconnecting", "Can't reach desk"]) expect(words.split(" ").length).toBeLessThanOrEqual(5);
});

const entry = (id: string) =>
	({ persona: { id, name: id === "fig" ? "Fig" : id, goal: "" }, session: { personaId: id, state: "idle" }, waiting: false, drawing: false, latest: 1 }) as unknown as RosterEntry;

test("the pill keeps its name through flaps inside the grace, then rings amber with no words, and says away only once settled", async () => {
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { useCalm } = await import("../src/calm");
	const { conversationLine, NamePill } = await import("../src/components/NamePill");
	function Pill({ connection }: { connection: "open" | "connecting" | "closed" }) {
		const calm = useCalm("wire:grizzly", connection === "open");
		return <NamePill entry={entry("fig")} title="Fig" line={conversationLine(connection, entry("fig"), calm)} reconnecting={connection !== "open" && calm === "reconnecting"} hint="Settings" onPress={() => {}} />;
	}
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	await act(async () => root.render(<Pill connection="open" />));
	const calm = container.innerHTML;
	for (const raw of ["connecting", "closed", "open", "connecting", "closed", "connecting", "open", "closed"] as const) {
		now += 900;
		await act(async () => root.render(<Pill connection={raw} />));
		expect(container.innerHTML).toBe(calm);
	}
	// Down past the grace: the same name and words, and the ring.
	now += 8_000;
	await act(async () => root.render(<Pill connection="connecting" />));
	const pill = container.querySelector<HTMLButtonElement>(".name-pill")!;
	expect(pill.dataset["reconnecting"]).toBe("true");
	expect(container.querySelector(".name-pill-line")).toBeNull();
	expect(container.querySelector(".name-pill-title")?.textContent).toBe("Fig");
	// Still flapping between connecting and closed, it stays exactly so.
	const ringing = container.innerHTML;
	for (const raw of ["closed", "connecting", "closed"] as const) {
		now += 30_000;
		await act(async () => root.render(<Pill connection={raw} />));
		expect(container.innerHTML).toBe(ringing);
	}
	// Away once settled: one line, no ring.
	now += 300_000;
	await act(async () => root.render(<Pill connection="closed" />));
	expect(container.querySelector(".name-pill-line")?.textContent).toBe("Can't reach desk");
	expect(container.querySelector<HTMLElement>(".name-pill")!.dataset["reconnecting"]).toBeUndefined();
	// Back: at once.
	await act(async () => root.render(<Pill connection="open" />));
	expect(container.innerHTML).toBe(calm);
	await act(async () => root.unmount());
});

test("a linked desk's teammates stay their colour through flaps and the grace, and go grey only once it is away", async () => {
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { replaceDesks, setActiveDesk, LOCAL_DESK } = await import("../src/desks");
	const { Rail } = await import("../src/components/Rail");
	const list = (state: "open" | "connecting" | "unreachable") => [
		{ id: LOCAL_DESK, name: "This computer", kind: "local" as const, origin: "http://127.0.0.1:1", token: "t" },
		{ id: "grizzly", name: "grizzly", kind: "remote" as const, origin: "http://127.0.0.1:2", token: "g", state },
	];
	replaceDesks(list("open"));
	setActiveDesk(LOCAL_DESK);
	const rail = (connection: "open" | "connecting") => (
		<Rail
			entries={[entry("clementine")]}
			elsewhere={{ grizzly: [entry("fig")] }}
			selectedId="clementine"
			seen={{ clementine: 1 }}
			connection={connection}
			onSelect={() => {}}
			onEdit={() => {}}
			onDelete={() => {}}
			onPin={() => {}}
			onArrange={() => {}}
			onLead={() => {}}
			onNew={() => {}}
			settings={null}
			search={null}
			deskKey={null}
		/>
	);
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	await act(async () => root.render(rail("open")));
	const calm = container.innerHTML;
	const greyed = () => container.querySelectorAll("[data-offline]").length;
	// The window's own desk and the linked one both flap inside the grace: nothing moves.
	for (const [desk, own] of [["connecting", "connecting"], ["unreachable", "open"], ["open", "connecting"], ["unreachable", "connecting"], ["connecting", "connecting"]] as const) {
		now += 1_000;
		await act(async () => {
			replaceDesks(list(desk));
			root.render(rail(own));
		});
		expect(container.innerHTML).toBe(calm);
	}
	// Past the grace: the window's own desk says Reconnecting under the keys; the linked teammate keeps its colour.
	now += 9_000;
	await act(async () => {
		replaceDesks(list("unreachable"));
		root.render(rail("connecting"));
	});
	expect(container.querySelector('[role="status"]')?.textContent).toBe("Reconnecting");
	expect(greyed()).toBe(0);
	// Away: grey, and the line says so, once.
	now += 300_000;
	await act(async () => {
		replaceDesks(list("unreachable"));
		root.render(rail("connecting"));
	});
	expect(greyed()).toBe(1);
	expect(container.querySelector('[role="status"]')?.textContent).toBe("Can't reach desk");
	// Back: at once.
	await act(async () => {
		replaceDesks(list("open"));
		root.render(rail("open"));
	});
	expect(container.innerHTML).toBe(calm);
	await act(async () => root.unmount());
});

test("Settings › Desks keeps one word per desk through flaps, reconnects past the grace, and needs the person only when away", async () => {
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { replaceDesks, setActiveDesk, wireFor, LOCAL_DESK } = await import("../src/desks");
	const list = (state: "open" | "connecting" | "unreachable") => [
		{ id: LOCAL_DESK, name: "This computer", kind: "local" as const, origin: "http://127.0.0.1:1", token: "t" },
		{ id: "grizzly", name: "grizzly", kind: "remote" as const, origin: "http://127.0.0.1:2", token: "g", state },
	];
	replaceDesks(list("open"));
	setActiveDesk(LOCAL_DESK);
	let link = { deskId: "grizzly", name: "grizzly", dials: true, state: "connected", teammates: [], takesMessages: true, thisDeskId: "here", asking: false, asked: false };
	const own = wireFor(LOCAL_DESK);
	const command = spyOn(own, "command").mockImplementation((async (cmd: string) => (cmd === "desks.links" ? [link] : null)) as typeof own.command);
	restores.push(() => command.mockRestore());
	const { DesksSection } = await import("../src/components/DesksSection");
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	await act(async () => root.render(<DesksSection onAddDesk={() => {}} />));
	await act(async () => new Promise((done) => setTimeout(done, 20)));
	const row = () => container.querySelector<HTMLElement>('[aria-label="More for grizzly"]')!.closest(".set-row")!;
	const calm = row().outerHTML;
	expect(row().textContent).toContain("Connected · Linked");
	const order = () => [...container.querySelectorAll(".set-row-title")].map((one) => one.textContent);
	const ordered = order();
	for (const state of ["connecting", "unreachable", "open", "unreachable", "connecting"] as const) {
		now += 1_000;
		link = { ...link, state: state === "open" ? "connected" : "offline" };
		await act(async () => replaceDesks(list(state)));
		expect(row().outerHTML).toBe(calm);
		expect(order()).toEqual(ordered);
	}
	now += 9_000;
	await act(async () => replaceDesks(list("unreachable")));
	expect(row().textContent).toContain("Reconnecting");
	expect(row().querySelector(".set-glyph")?.getAttribute("data-state")).toBe("warn");
	expect(order()).toEqual(ordered);
	now += 300_000;
	await act(async () => replaceDesks(list("unreachable")));
	expect(row().textContent).toContain("Can't reach");
	// Away, it stands first: it needs the person.
	expect(order()[0]).toBe("grizzly");
	link = { ...link, state: "connected" };
	await act(async () => replaceDesks(list("open")));
	expect(row().textContent).toContain("Connected");
	await act(async () => root.unmount());
});

test("a remote desk on screen whose bridge socket stays open while the desk is away rings, then says so, then greys; unpaired says so at once", async () => {
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { replaceDesks, setActiveDesk, useActiveDesk, LOCAL_DESK } = await import("../src/desks");
	const { useCalm, windowUp } = await import("../src/calm");
	const { conversationLine, NamePill } = await import("../src/components/NamePill");
	const { Rail } = await import("../src/components/Rail");
	const list = (state: "open" | "unreachable" | "revoked") => [
		{ id: LOCAL_DESK, name: "This computer", kind: "local" as const, origin: "http://127.0.0.1:1", token: "t" },
		{ id: "grizzly", name: "grizzly", kind: "remote" as const, origin: "http://127.0.0.1:2", token: "g", state },
	];
	replaceDesks(list("open"));
	setActiveDesk("grizzly");
	// As App draws it: the window's socket to the bridge is open the whole time.
	function Window() {
		const desk = useActiveDesk();
		const calm = useCalm(`wire:${desk?.id ?? ""}`, windowUp("open", desk));
		const unpaired = desk?.kind === "remote" && desk.state === "revoked";
		return (
			<>
				<NamePill entry={entry("fig")} title="Fig" line={conversationLine("open", entry("fig"), calm, unpaired)} reconnecting={!unpaired && calm === "reconnecting"} hint="Settings" onPress={() => {}} />
				<Rail entries={[entry("fig")]} selectedId="fig" seen={{ fig: 1 }} connection="open" onSelect={() => {}} onEdit={() => {}} onDelete={() => {}} onPin={() => {}} onArrange={() => {}} onLead={() => {}} onNew={() => {}} settings={null} search={null} deskKey={null} />
			</>
		);
	}
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	await act(async () => root.render(<Window />));
	const calm = container.innerHTML;
	const pill = () => container.querySelector<HTMLElement>(".name-pill")!;
	const notice = () => container.querySelector('[role="status"]')?.textContent ?? null;
	const greyed = () => container.querySelectorAll("[data-offline]").length;
	// The bridge says the desk dropped; inside the grace, nothing.
	now += 1_000;
	await act(async () => replaceDesks(list("unreachable")));
	expect(container.innerHTML).toBe(calm);
	now += 8_000;
	await act(async () => replaceDesks(list("unreachable")));
	expect(pill().dataset["reconnecting"]).toBe("true");
	expect(notice()).toBe("Reconnecting");
	expect(greyed()).toBe(0);
	now += 300_000;
	await act(async () => replaceDesks(list("unreachable")));
	expect(pill().dataset["reconnecting"]).toBeUndefined();
	expect(container.querySelector(".name-pill-line")?.textContent).toBe("Can't reach desk");
	expect(notice()).toBe("Can't reach desk");
	expect(greyed()).toBe(1);
	// Back, at once.
	await act(async () => replaceDesks(list("open")));
	expect(container.innerHTML).toBe(calm);
	// No longer paired: said at once, no grace, no ring.
	now += 10_000;
	await act(async () => replaceDesks(list("revoked")));
	expect(container.querySelector(".name-pill-line")?.textContent).toBe("Unpaired");
	expect(pill().dataset["reconnecting"]).toBeUndefined();
	expect(notice()).toBe("Unpaired");
	expect(greyed()).toBe(1);
	await act(async () => root.unmount());
});

test("a desk that says hello and drops again at once is the same drop: up shows, but its grace and away still come", async () => {
	const { observe, GRACE_MS, AWAY_MS, STAND_MS } = await import("../src/calm");
	expect(STAND_MS).toBe(3_000);
	expect(observe("flap", true, 0).calm).toBe("up");
	expect(observe("flap", false, 10_000).calm).toBe("up");
	// Open for a second every so often, as a desk that answers its hello then drops.
	let at = 10_000;
	const seen: string[] = [];
	while (at < 10_000 + AWAY_MS + 60_000) {
		at += 1_000;
		expect(observe("flap", true, at).calm).toBe("up");
		at += 1_000;
		seen.push(observe("flap", false, at).calm);
		at += 4_000;
		seen.push(observe("flap", false, at).calm);
	}
	expect(seen.slice(0, 2)).toEqual(["up", "up"]);
	expect(seen).toContain("reconnecting");
	expect(seen.at(-1)).toBe("away");
	expect(at - 10_000).toBeGreaterThan(GRACE_MS);
	// Up long enough, it is over: the next drop has its grace again.
	expect(observe("flap", true, at).calm).toBe("up");
	expect(observe("flap", false, at + STAND_MS).calm).toBe("up");
});

test("the pill and the rail keep their look while a desk flaps up for a moment at a time", async () => {
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { useCalm } = await import("../src/calm");
	const { conversationLine, NamePill } = await import("../src/components/NamePill");
	function Pill({ up }: { up: boolean }) {
		const calm = useCalm("wire:flapper", up);
		return <NamePill entry={entry("fig")} title="Fig" line={conversationLine(up ? "open" : "closed", entry("fig"), calm)} reconnecting={calm === "reconnecting"} hint="Settings" onPress={() => {}} />;
	}
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	await act(async () => root.render(<Pill up />));
	await act(async () => root.render(<Pill up={false} />));
	for (let i = 0; i < 6; i++) {
		now += 1_000;
		await act(async () => root.render(<Pill up />));
		now += 1_000;
		await act(async () => root.render(<Pill up={false} />));
	}
	// Twelve seconds of one-second opens: past the grace, it rings.
	expect(container.querySelector<HTMLElement>(".name-pill")!.dataset["reconnecting"]).toBe("true");
	await act(async () => root.unmount());
});
