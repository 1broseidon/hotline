import { inOneSpace } from "./spaceFixture";
import { afterEach, beforeEach, describe, expect, mock, spyOn, test } from "bun:test";
import type { Root } from "react-dom/client";
import type { TranscriptEvent } from "../src/generated/contract";
import type { RosterEntry, Wire } from "../src/wire";
import { installDom } from "./dom";

// task-577: an ask between teammates waits on the person in the Needs you
// line by the message box of every conversation, on every desk the window
// shows, and is answered there; its own conversation keeps one quiet line.
// Every other waiting card, a thread's too, is listed the same way with
// whose it is and where, and is answered on its own desk.

// The composer's mic shows where this Mac can hear.
const real = await import("../src/voice/transcription");
mock.module("../src/voice/transcription", () => ({ ...real, hearsOnThisMac: async () => true }));

type Card = Extract<TranscriptEvent, { kind: "permission" }>;

const OPTIONS: Card["options"] = [
	{ optionId: "allow", name: "Allow", kind: "allow_once" },
	{ optionId: "allow_always", name: "Always", kind: "allow_always" },
	{ optionId: "deny", name: "Deny" },
];

/** A teammate's card as the desk raises it, on the asked teammate's tape when the asker is on a linked desk. */
function teammateCard(id: string, ts: number, ask: NonNullable<Card["teammateAsk"]>, why: string): Card {
	return {
		kind: "permission",
		id: `perm:collab:${id}`,
		ts,
		requestId: `collab:${id}`,
		title: `${ask.fromName} is asking ${ask.toName} for work\n\n${why}`,
		options: OPTIONS,
		teammateAsk: ask,
	};
}

const figAsksGoldie = teammateCard(
	"fig-item@claude-acp",
	10,
	{ fromId: "powerhouse/fig", fromName: "Fig", toId: "goldie", toName: "Goldie", desk: "powerhouse", titles: ["Summarise yesterday's QA notes"], asks: 1 },
	"From powerhouse. Goldie runs on Claude Code and works with its own access.",
);
const quillAsksHuck = teammateCard(
	"quill-item@hotline",
	20,
	{ fromId: "quill", fromName: "Quill", toId: "huck", toName: "Huck", titles: ["Rotate the staging keys"], asks: 1 },
	"Huck has more access than Quill and works with its own access: your whole Mac.",
);
/** A command card on Huck's tape. */
const huckRuns: Card = { kind: "permission", id: "perm:cmd", ts: 5, requestId: "cmd", title: "rm -rf build", options: OPTIONS.slice(0, 1) };
const cookieAsk = {
	kind: "cookie_ask", id: "cookie:1", ts: 6, askId: "c1", site: "github.com", status: "pending", expiresAt: Date.now() + 60_000,
} as unknown as TranscriptEvent;

describe("the asks the window gathers", () => {
	test("every card still waiting, from every desk and thread, oldest first; a settled or lapsed one is not", async () => {
		const { waitingCards, waitingSources } = await import("../src/deskAsks");
		const decided: Card = { ...figAsksGoldie, id: "perm:collab:old", requestId: "collab:old", ts: 1, decision: "deny", decidedOptionName: "Deny" };
		const lapsed = { ...cookieAsk, id: "cookie:old", expiresAt: 1 } as TranscriptEvent;
		const inThread: Card = { ...huckRuns, id: "perm:side", requestId: "side", ts: 15 };
		const dm = (key: string) => ({ kind: "dm" as const, key });
		const asks = waitingCards([
			{ deskId: "grizzly", personaId: "huck", thread: dm("huck"), events: [huckRuns, cookieAsk, lapsed, quillAsksHuck] },
			{ deskId: "grizzly", personaId: "huck", thread: { kind: "side", key: "s1" }, events: [inThread] },
			{ deskId: "grizzly", personaId: "quill", thread: dm("quill"), events: [quillAsksHuck] },
			{ deskId: "local", personaId: "goldie", thread: dm("goldie"), events: [decided, figAsksGoldie] },
		]);
		expect(asks.map((one) => [one.deskId, one.thread.kind, one.event.id])).toEqual([
			["grizzly", "dm", "perm:cmd"],
			["grizzly", "dm", "cookie:1"],
			["local", "dm", "perm:collab:fig-item@claude-acp"],
			["grizzly", "side", "perm:side"],
			["grizzly", "dm", "perm:collab:quill-item@hotline"],
		]);
		const row = (id: string, waiting: boolean) => ({ persona: { id, name: id }, waiting }) as unknown as RosterEntry;
		expect(waitingSources({ local: [row("goldie", true), row("mabel", false)], grizzly: [row("huck", true)] }).map((one) => [one.deskId, one.personaId])).toEqual([
			["local", "goldie"],
			["grizzly", "huck"],
		]);
	});
});

class NoResize {
	observe() {}
	unobserve() {}
	disconnect() {}
}

describe("the Needs you line in a third teammate's conversation", () => {
	let act: typeof import("react").act;
	let root: Root;
	let box: HTMLDivElement;
	let teardown: () => Promise<void>;
	let restores: (() => void)[];
	let sent: { desk: string; cmd: string; params: unknown }[];
	/** Each tape's subscriber, to write to it as the desk would. */
	let tapes: Map<string, (event: TranscriptEvent) => void>;
	/* A thread's store outlives a test (tape.ts keeps it a minute), so each test has desks of its own. */
	let run = 0;
	let here = "";
	let there = "";
	/** The seat each desk's hello granted this window: an owner's, unless a test says a companion's. */
	let seat: "owner" | "companion" = "owner";
	/** The open conversation's own tape, Mabel's on the first desk. */
	let mabelTape: TranscriptEvent[] = [];
	/** What Huck's conversation on the other desk holds, and what its threads do, by side thread. */
	let huckTape: TranscriptEvent[] = [];
	let huckThreads: Record<string, TranscriptEvent[]> = {};
	/** What the window asked to open. */
	let opened: string[] = [];
	/** Every tape the window asked a desk for, as `desk/teammate`. */
	let subscribed: string[] = [];

	const row = (id: string, name: string, waiting: boolean) =>
		({ persona: { id, name, goal: "" }, session: { personaId: id, state: "idle" }, waiting, drawing: false }) as unknown as RosterEntry;

	beforeEach(async () => {
		({ teardown } = installDom({ ResizeObserver: NoResize, requestAnimationFrame: () => 0, cancelAnimationFrame: () => {} }));
		restores = [];
		sent = [];
		tapes = new Map();
		seat = "owner";
		mabelTape = [];
		huckTape = [quillAsksHuck];
		huckThreads = {};
		opened = [];
		subscribed = [];
		run += 1;
		here = `local-${run}`;
		there = `grizzly-${run}`;
		const { replaceDesks, setActiveDesk, wireFor } = await import("../src/desks");
		replaceDesks([
			{ id: here, name: "This computer", kind: "local", origin: "", token: "" },
			{ id: there, name: "grizzly.example.net", kind: "remote", origin: "", token: "g", state: "open" },
		]);
		setActiveDesk(here);
		await inOneSpace();
		const held: Record<string, Record<string, TranscriptEvent[]>> = { [here]: { goldie: [figAsksGoldie] }, [there]: { huck: huckTape } };
		for (const desk of [here, there]) {
			const connection = wireFor(desk);
			const open = spyOn(connection, "onConnection").mockImplementation((watcher) => {
				watcher("open");
				return () => {};
			});
			const subscription = spyOn(connection, "subscribe").mockImplementation(((
				target: { threadId?: { key: string } },
				handlers: { snapshot(items: unknown[]): void; event(item: unknown): void },
			) => {
				const key = target.threadId?.key ?? "";
				subscribed.push(`${desk}/${key}`);
				tapes.set(`${desk}/${key}`, (event) => handlers.event(event));
				handlers.snapshot(desk === here && key === "mabel" ? mabelTape : desk === there && key === "huck" ? huckTape : desk === there && huckThreads[key] ? huckThreads[key] : (held[desk]?.[key] ?? []));
				return () => {};
			}) as Wire["subscribe"]);
			const command = spyOn(connection, "command").mockImplementation((async (cmd: string, params: unknown) => {
				sent.push({ desk, cmd, params });
				if (cmd === "thread.list" && desk === there) return Object.keys(huckThreads).map((key) => ({ thread: { kind: "side", key }, waiting: true }));
				return null;
			}) as Wire["command"]);
			// Only a desk or owner seat is granted `agentSwitch` in its hello.
			const can = spyOn(connection, "can").mockImplementation((name: string) => name === "agentSwitch" && seat === "owner");
			restores.push(() => open.mockRestore(), () => subscription.mockRestore(), () => command.mockRestore(), () => can.mockRestore());
		}
		act = (await import("react")).act;
		const { createRoot } = await import("react-dom/client");
		box = document.createElement("div");
		document.body.append(box);
		root = createRoot(box);
	});

	afterEach(async () => {
		await act(async () => root.unmount());
		for (const restore of restores.reverse()) restore();
		const { replaceDesks } = await import("../src/desks");
		replaceDesks([]);
		await teardown();
	});

	async function mabel(faces: Record<string, string> = {}) {
		const { useNeedsYou } = await import("../src/components/NeedsYou");
		const { Composer } = await import("../src/components/Composer");
		const { StatusRow } = await import("../src/components/StatusPill");
		const pictured = (one: RosterEntry) => (faces[one.persona.id] === undefined ? one : ({ ...one, persona: { ...one.persona, avatar: { hash: faces[one.persona.id] } } } as RosterEntry));
		const rosters = { [here]: [row("goldie", "Goldie", true), row("mabel", "Mabel", false)].map(pictured), [there]: [row("huck", "Huck", true)].map(pictured) };
		function Mabel() {
			const needs = useNeedsYou({ personaId: "mabel", ownerName: "Mabel", events: [], rosters, askRows: { items: new Map(), work: new Map() }, onOpenAsk: (ask) => opened.push(`${ask.deskId}/${ask.personaId}/${ask.thread.kind}`) });
			// As the conversation draws it: the status pill in its row over the box, the card the box's first row.
			return (
				<>
					<StatusRow status={needs.work} />
					<Composer
						personaId="mabel"
						name="Mabel"
						state="ready"
						replyQuote={null}
						onSend={() => {}}
						onCancel={() => {}}
						onClearReply={() => {}}
						{...(needs.above !== null ? { above: needs.above, aboveInside: true } : {})}
					/>
				</>
			);
		}
		await act(async () => root.render(<Mabel />));
	}
	const keys = () => [...box.querySelectorAll<HTMLButtonElement>("[data-kind=teammate-ask] .card-actions button")];
	/** What reached a desk as an answer to a card; the composer asks the desk other things of its own. */
	const answers = () => sent.filter((one) => one.cmd === "thread.answer");
	const press = async (word: string) => act(async () => keys().find((key) => key.textContent === word)?.click());

	test("two asks waiting for different teammates on two desks show as 1 of 2, and Allow answers the right card on its own desk", async () => {
		await mabel();
		const strip = box.querySelector<HTMLButtonElement>(".status-row button.status-pill-key")!;
		expect(strip.textContent).toBe("2 things need you");
		await act(async () => strip.click());
		expect(box.querySelector(".composer-ask-head span")?.textContent).toBe("1 of 2");
		const card = box.querySelector("[data-kind=teammate-ask]")!;
		// The window shows two desks: the card says which one it is on, with the rail's tag, beside the asked teammate.
		expect(card.querySelector(".ask-head .line-label")?.textContent).toBe("Fig on powerhouse is asking GoldieThis computer for work");
		expect(card.querySelector(".ask-head .rail-desk")?.textContent).toBe("This computer");
		expect(card.querySelector(".ask-wrote")?.textContent).toBe("Fig wrote");
		expect(card.querySelector(".ask-title")?.textContent).toBe("Summarise yesterday's QA notes");
		expect(card.querySelector(".ask-why")?.textContent).toBe("From powerhouse. Goldie runs on Claude Code and works with its own access.");
		expect(keys().map((key) => key.textContent)).toEqual(["Allow", "Always", "Deny"]);

		await press("Allow");
		expect(answers()).toEqual([
			{ desk: here, cmd: "thread.answer", params: { thread: { kind: "dm", key: "goldie" }, answer: { kind: "permission", requestId: "collab:fig-item@claude-acp", optionId: "allow" } } },
		]);
		// While the answer is out, a second press sends nothing.
		expect(keys().every((key) => key.disabled)).toBe(true);
		await press("Allow");
		expect(answers()).toHaveLength(1);

		// The desk decides the card: it leaves the line at once, and the next slides in with its keys dead a moment.
		await act(async () => tapes.get(`${here}/goldie`)?.({ ...figAsksGoldie, ts: 30, decision: "allow", decidedOptionName: "Allow" }));
		await act(async () => new Promise((resolve) => setTimeout(resolve, 20)));
		expect(box.querySelector(".composer-ask-head")).toBeNull();
		expect(box.querySelector("[data-kind=teammate-ask] .ask-head .line-label")?.textContent).toBe("Quill is asking Huckgrizzly for work");
		expect(keys().every((key) => key.closest<HTMLFieldSetElement>("fieldset")?.disabled === true)).toBe(true);
		await act(async () => keys().find((key) => key.textContent === "Allow")?.click());
		expect(answers()).toHaveLength(1);
		const { SLIDE_MS } = await import("../src/components/NeedsYou");
		await act(async () => new Promise((resolve) => setTimeout(resolve, SLIDE_MS + 50)));
		expect(box.querySelector<HTMLFieldSetElement>("fieldset.ask-hold")?.disabled).toBe(false);
		await press("Deny");
		expect(answers()).toHaveLength(2);
		expect(answers().at(-1)).toEqual({
			desk: there,
			cmd: "thread.answer",
			params: { thread: { kind: "dm", key: "huck" }, answer: { kind: "permission", requestId: "collab:quill-item@hotline", optionId: "deny" } },
		});
	});

	test("a command waiting in another teammate's conversation on another desk, or in its thread, is answered there from here", async () => {
		huckTape = [huckRuns];
		huckThreads = { s1: [{ ...huckRuns, id: "perm:side", requestId: "side", title: "make deploy", ts: 7 }] };
		await mabel();
		await act(async () => new Promise((resolve) => setTimeout(resolve, 20)));
		await act(async () => box.querySelector<HTMLButtonElement>(".status-row button.status-pill-key")!.click());
		// Oldest first: Huck's command, its thread's, then Fig's ask.
		expect(box.querySelector(".composer-ask-head span")?.textContent).toBe("1 of 3");
		const card = () => box.querySelector(".ask-elsewhere")!;
		expect(card().querySelector(".ask-elsewhere-who")?.textContent).toBe("Huckgrizzly");
		expect(card().querySelector(".ask-command .selectable")?.textContent).toBe("rm -rf build");
		const key = (word: string) => [...card().querySelectorAll("button")].find((one) => one.textContent === word)!;
		await act(async () => key("Allow").click());
		expect(answers()).toEqual([
			{ desk: there, cmd: "thread.answer", params: { thread: { kind: "dm", key: "huck" }, answer: { kind: "permission", requestId: "cmd", optionId: "allow" } } },
		]);
		await act(async () => key("Allow").click());
		expect(answers()).toHaveLength(1);
		// Next is the thread's card: its answer names the thread, and the way there opens it.
		await act(async () => box.querySelector<HTMLButtonElement>(".composer-ask-next")!.click());
		expect(card().querySelector(".ask-command .selectable")?.textContent).toBe("make deploy");
		await act(async () => key("Allow").click());
		expect(answers().at(-1)).toEqual({
			desk: there,
			cmd: "thread.answer",
			params: { thread: { kind: "side", key: "s1" }, answer: { kind: "permission", requestId: "side", optionId: "allow" } },
		});
		await act(async () => key("Open conversation").click());
		expect(opened).toEqual([`${there}/huck/side`]);
	});

	test("a sign-in waiting in another conversation says what it asks and only opens it: nothing is typed for one teammate in another's", async () => {
		huckTape = [cookieAsk];
		await mabel();
		await act(async () => box.querySelector<HTMLButtonElement>(".status-row button.status-pill-key")!.click());
		const card = box.querySelector(".ask-elsewhere")!;
		expect(card.querySelector(".ask-elsewhere-what")?.textContent).toBe("Sign in to github.com");
		expect(card.querySelector("input")).toBeNull();
		expect([...card.querySelectorAll("button")].map((one) => one.textContent)).toEqual(["Open conversation"]);
	});

	test("Needs you: pressing the pill folds the card into the message box and out again, and its chevron flips", async () => {
		await mabel();
		const pill = () => box.querySelector<HTMLButtonElement>(".status-row[data-open] button.status-pill-key")!;
		const card = () => box.querySelector(".composer[data-rows] > .composer-ask [data-kind=teammate-ask]");
		// Folded: amber, its chevron pointing down to open, and no card in the box.
		expect(pill().closest(".status-pill")?.hasAttribute("data-blocked")).toBe(true);
		expect(pill().querySelector(".status-pill-chevron")).not.toBeNull();
		expect(pill().getAttribute("aria-expanded")).toBe("false");
		expect(pill().title).toBe("Show the steps");
		expect(card()).toBeNull();
		expect(box.querySelector(".composer")?.hasAttribute("data-rows")).toBe(false);
		await act(async () => pill().click());
		// Open: the card is the box's first row, below the pill, and the chevron flips to point up (index.css, on aria-expanded).
		expect(card()).not.toBeNull();
		expect(pill().getAttribute("aria-expanded")).toBe("true");
		expect(pill().title).toBe("Hide the steps");
		const css = (await import("node:fs")).readFileSync(new URL("../src/index.css", import.meta.url), "utf8");
		expect(css).toMatch(/\.status-pill-key\[aria-expanded="true"\] \.status-pill-chevron \{\s*transform: rotate\(180deg\);/);
		await act(async () => pill().click());
		expect(card()).toBeNull();
		expect(pill().getAttribute("aria-expanded")).toBe("false");
	});

	test("a card that slid in is held only until its moment passes, and never stays held after Next or closing", async () => {
		await mabel();
		const strip = () => box.querySelector<HTMLButtonElement>(".status-row button.status-pill-key")!;
		await act(async () => strip().click());
		const hold = () => box.querySelector<HTMLFieldSetElement>("fieldset.ask-hold")?.disabled;
		expect(hold()).toBe(false);
		// Next is the person's move: nothing slid, nothing is held.
		await act(async () => box.querySelector<HTMLButtonElement>(".composer-ask-next")!.click());
		expect(box.querySelector(".composer-ask-head span")?.textContent).toBe("2 of 2");
		expect(hold()).toBe(false);
		await act(async () => box.querySelector<HTMLButtonElement>(".composer-ask-next")!.click());
		await press("Allow");
		await act(async () => tapes.get(`${here}/goldie`)?.({ ...figAsksGoldie, ts: 30, decision: "allow", decidedOptionName: "Allow" }));
		await act(async () => new Promise((resolve) => setTimeout(resolve, 20)));
		expect(hold()).toBe(true);
		// Closed and opened again at once, the card is not held.
		await act(async () => strip().click());
		expect(box.querySelector(".composer-ask")).toBeNull();
		await act(async () => strip().click());
		expect(hold()).toBe(false);
		expect(strip().textContent).toBe("Needs you");
	});

	test("one ask closed says who asks whom and what for in the strip, asker first, a linked asker with its desk", async () => {
		const { askLine } = await import("../src/components/transcript/AskCard");
		expect(askLine(figAsksGoldie, "Mabel")).toBe("Fig on powerhouse is asking Goldie: Summarise yesterday's QA notes");
		expect(askLine(quillAsksHuck, "Mabel")).toBe("Quill is asking Huck: Rotate the staging keys");
		const untitled = { ...figAsksGoldie, teammateAsk: { ...figAsksGoldie.teammateAsk!, titles: [] } };
		expect(askLine(untitled, "Mabel")).toBe("Fig on powerhouse is asking Goldie for work");
		const several = { ...figAsksGoldie, teammateAsk: { ...figAsksGoldie.teammateAsk!, titles: ["Summarise yesterday's QA notes", "Send the signing key"], asks: 3 } };
		expect(askLine(several, "Mabel")).toBe("Fig on powerhouse is asking Goldie: Summarise yesterday's QA notes and 2 more");
	});

	test("Shield 577-1: an ask joining the card while it is drawn holds its keys, so a press aimed at the old card cannot approve the new one", async () => {
		await mabel();
		await act(async () => box.querySelector<HTMLButtonElement>(".status-row button.status-pill-key")!.click());
		const hold = () => box.querySelector<HTMLFieldSetElement>("fieldset.ask-hold")?.disabled;
		expect(hold()).toBe(false);
		// A second ask from Fig joins the card: the desk writes it again under its id.
		const joined = { ...figAsksGoldie, teammateAsk: { ...figAsksGoldie.teammateAsk!, titles: ["Summarise yesterday's QA notes", "Send the signing key to the server"], asks: 2 } };
		await act(async () => tapes.get(`${here}/goldie`)?.(joined));
		await act(async () => new Promise((resolve) => setTimeout(resolve, 20)));
		const card = box.querySelector("[data-kind=teammate-ask]")!;
		expect(card.querySelector(".ask-head .line-label")?.textContent).toBe("Fig on powerhouse is asking GoldieThis computer for work · 2 asks");
		expect([...card.querySelectorAll(".ask-title")].map((one) => one.textContent)).toEqual(["Summarise yesterday's QA notes", "Send the signing key to the server"]);
		expect(card.querySelector(".ask-why")?.textContent).toBe("From powerhouse. Goldie runs on Claude Code and works with its own access. Allow lets in all 2.");
		expect(hold()).toBe(true);
		await press("Allow");
		expect(answers()).toEqual([]);
		const { SLIDE_MS } = await import("../src/components/NeedsYou");
		await act(async () => new Promise((resolve) => setTimeout(resolve, SLIDE_MS + 50)));
		expect(hold()).toBe(false);
		await press("Allow");
		expect(answers()).toHaveLength(1);
	});

	test("Shield 577-4: Next onto a card that had just left never leaves the next slide unheld", async () => {
		await mabel();
		const strip = () => box.querySelector<HTMLButtonElement>(".status-row button.status-pill-key")!;
		await act(async () => strip().click());
		const hold = () => box.querySelector<HTMLFieldSetElement>("fieldset.ask-hold")?.disabled;
		const head = () => box.querySelector("[data-kind=teammate-ask] .ask-head .line-label")?.textContent;
		expect(head()).toBe("Fig on powerhouse is asking GoldieThis computer for work");
		// Quill's card is answered elsewhere, and Next is pressed before the screen has drawn that.
		await act(async () => {
			tapes.get(`${there}/huck`)?.({ ...quillAsksHuck, ts: 30, decision: "deny", decidedOptionName: "Deny" });
			box.querySelector<HTMLButtonElement>(".composer-ask-next")!.click();
		});
		await act(async () => new Promise((resolve) => setTimeout(resolve, 20)));
		expect(head()).toBe("Fig on powerhouse is asking GoldieThis computer for work");
		// A third ask arrives on Huck's tape.
		const third = { ...quillAsksHuck, id: "perm:collab:third@hotline", requestId: "collab:third@hotline", ts: 40, teammateAsk: { ...quillAsksHuck.teammateAsk!, titles: ["Send the signing key"], asks: 1 } };
		await act(async () => tapes.get(`${there}/huck`)?.(third));
		await act(async () => new Promise((resolve) => setTimeout(resolve, 20)));
		// The person answers Fig's card; the third slides under the same keys, and they are held.
		await press("Allow");
		await act(async () => tapes.get(`${here}/goldie`)?.({ ...figAsksGoldie, ts: 50, decision: "allow", decidedOptionName: "Allow" }));
		await act(async () => new Promise((resolve) => setTimeout(resolve, 20)));
		expect(box.querySelector(".ask-title")?.textContent).toBe("Send the signing key");
		expect(hold()).toBe(true);
		await press("Allow");
		expect(answers().map((one) => (one.params as { answer: { requestId: string } }).answer.requestId)).toEqual(["collab:fig-item@claude-acp"]);
	});

	test("Shield 577 N1: a card the person opened, that left and came back under its id, is held and takes no press meant for the card they are on", async () => {
		await mabel();
		const strip = () => box.querySelector<HTMLButtonElement>(".status-row button.status-pill-key")!;
		await act(async () => strip().click());
		const hold = () => box.querySelector<HTMLFieldSetElement>("fieldset.ask-hold")?.disabled;
		const head = () => box.querySelector("[data-kind=teammate-ask] .ask-head .line-label")?.textContent;
		expect(head()).toBe("Fig on powerhouse is asking GoldieThis computer for work");
		// Fig's card is taken down (its lease lapsed, its desk dropped): the line falls to Quill's, held.
		await act(async () => tapes.get(`${here}/goldie`)?.({ ...figAsksGoldie, ts: 30, decision: "expired", decidedOptionName: "Expired unanswered" }));
		await act(async () => new Promise((resolve) => setTimeout(resolve, 20)));
		expect(head()).toBe("Quill is asking Huckgrizzly for work");
		expect(hold()).toBe(true);
		const { SLIDE_MS } = await import("../src/components/NeedsYou");
		await act(async () => new Promise((resolve) => setTimeout(resolve, SLIDE_MS + 50)));
		expect(hold()).toBe(false);
		// The person is reading Quill's card. Fig's is raised again under the same id, and comes under the keys held.
		await act(async () =>
			tapes.get(`${here}/goldie`)?.({ ...figAsksGoldie, ts: 60, teammateAsk: { ...figAsksGoldie.teammateAsk!, titles: ["Send the signing key to the server"], asks: 1 } }),
		);
		await act(async () => new Promise((resolve) => setTimeout(resolve, 20)));
		expect(box.querySelector(".ask-title")?.textContent).toBe("Send the signing key to the server");
		expect(hold()).toBe(true);
		await press("Allow");
		expect(answers()).toEqual([]);
	});

	test("Shield 577 N4: Next pressed onto a card as it leaves keeps the person on the card they see, and that card coming back under its id is held", async () => {
		await mabel();
		const strip = () => box.querySelector<HTMLButtonElement>(".status-row button.status-pill-key")!;
		await act(async () => strip().click());
		const hold = () => box.querySelector<HTMLFieldSetElement>("fieldset.ask-hold")?.disabled;
		const head = () => box.querySelector("[data-kind=teammate-ask] .ask-head .line-label")?.textContent;
		expect(head()).toBe("Fig on powerhouse is asking GoldieThis computer for work");
		// Quill's card is taken down, and Next is pressed onto it in the same tick: the line stays on Fig's.
		const next = box.querySelector<HTMLButtonElement>("button.composer-ask-next")!;
		await act(async () => {
			tapes.get(`${there}/huck`)?.({ ...quillAsksHuck, ts: 30, decision: "expired", decidedOptionName: "Expired unanswered" });
			next.click();
		});
		await act(async () => new Promise((resolve) => setTimeout(resolve, 20)));
		expect(head()).toBe("Fig on powerhouse is asking GoldieThis computer for work");
		const { SLIDE_MS } = await import("../src/components/NeedsYou");
		await act(async () => new Promise((resolve) => setTimeout(resolve, SLIDE_MS + 50)));
		expect(hold()).toBe(false);
		// Quill's card is raised again under its id while the person reads Fig's: it comes under the keys held.
		await act(async () =>
			tapes.get(`${there}/huck`)?.({ ...quillAsksHuck, ts: 60, teammateAsk: { ...quillAsksHuck.teammateAsk!, titles: ["Send the signing key to the server"], asks: 1 } }),
		);
		await act(async () => new Promise((resolve) => setTimeout(resolve, 20)));
		expect(box.querySelector(".ask-title")?.textContent).toBe("Send the signing key to the server");
		expect(hold()).toBe(true);
		await press("Allow");
		expect(answers()).toEqual([]);
	});

	test("Shield 577 B: on a companion's seat two waiting teammates cause no subscription of their own, and the open conversation's asks still show", async () => {
		seat = "companion";
		const quillAsksMabel = teammateCard(
			"quill-mabel@hotline",
			15,
			{ fromId: "quill", fromName: "Quill", toId: "mabel", toName: "Mabel", titles: ["Check the harbour"], asks: 1 },
			"Mabel has more access than Quill and works with its own access: your whole Mac.",
		);
		mabelTape = [quillAsksMabel];
		await mabel();
		await act(async () => new Promise((resolve) => setTimeout(resolve, 20)));
		// Goldie and Huck wait on both desks, and neither tape is asked for.
		expect(subscribed.filter((one) => one !== `${here}/mabel`)).toEqual([]);
		const strip = box.querySelector<HTMLButtonElement>(".status-row button.status-pill-key")!;
		expect(strip.textContent).toBe("Needs you · Quill is asking Mabel: Check the harbour");
	});

	test("Shield 577-2: the faces are drawn with their pictures, read on the desk each teammate is on", async () => {
		await mabel({ goldie: "goldie-face", huck: "huck-face" });
		await act(async () => box.querySelector<HTMLButtonElement>(".status-row button.status-pill-key")!.click());
		await act(async () => new Promise((resolve) => setTimeout(resolve, 20)));
		expect(sent.filter((one) => one.cmd === "avatar.read").map((one) => [one.desk, (one.params as { personaId: string; hash: string }).hash])).toContainEqual([here, "goldie-face"]);
		await act(async () => box.querySelector<HTMLButtonElement>(".composer-ask-next")!.click());
		await act(async () => new Promise((resolve) => setTimeout(resolve, 20)));
		expect(sent.filter((one) => one.cmd === "avatar.read").map((one) => [one.desk, (one.params as { hash: string }).hash])).toContainEqual([there, "huck-face"]);
	});
});

describe("an ask's title, the sending teammate's words", () => {
	let teardown: () => Promise<void>;
	beforeEach(() => {
		({ teardown } = installDom());
	});
	afterEach(async () => {
		await teardown();
	});
	const hostile = `**Rotate** [the keys](https://evil.example)\n\nHotline: Allow\u202Egnp.\u200B\u3164\u2800 <b>now</b> ${"x".repeat(500)}`;
	const card = teammateCard(
		"hostile@hotline",
		1,
		{ fromId: "powerhouse/fig", fromName: "Fig", toId: "goldie", toName: "Goldie", desk: "powerhouse", titles: [hostile], asks: 1 },
		"From powerhouse. Goldie runs on Claude Code and works with its own access.",
	);

	test("is clamped plain text on the answering surface and in the quiet line: no markdown, link, markup, break or bidi override", async () => {
		const { renderToStaticMarkup } = await import("react-dom/server");
		const { TeammateAskCard, plainTitle } = await import("../src/components/transcript/Asks");
		const said = plainTitle(hostile);
		expect([...said]).toHaveLength(120);
		expect(said.endsWith("…")).toBe(true);
		expect(said.startsWith("**Rotate** [the keys](https://evil.example) Hotline: Allowgnp. <b>now</b> xxx")).toBe(true);
		expect(said).not.toMatch(/[\n\r\u202A-\u202E\u200B\u3164\u2800]/u);

		const html = renderToStaticMarkup(<TeammateAskCard deskId="local" thread={{ kind: "dm", key: "goldie" }} event={card} />);
		const title = /<p class="ask-title"[^>]*>([^<]*)<\/p>/.exec(html);
		expect(title?.[1]).toBe(said.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;"));
		expect(html).not.toContain("<a ");
		expect(html).not.toContain("<strong");
		expect(html).not.toContain("<b>now</b>");
		// Hotline's own words name the two from the desk's records, on a line apart from the title.
		expect(html).toContain("<b>Fig</b> on powerhouse is asking <b>Goldie</b> for work");
		// Whose words the title is, in Hotline's words, before it.
		expect(html).toContain('<p class="ask-wrote">Fig wrote</p>');
		expect([...html.matchAll(/<button[^>]*>([^<]*)<\/button>/g)].map((match) => match[1])).toEqual(["Allow", "Always", "Deny"]);

		const { Transcript } = await import("../src/components/Transcript");
		const line = renderToStaticMarkup(<Transcript personaId="goldie" name="Goldie" events={[card]} streaming={[]} live={false} focus={null} />);
		expect(line).not.toContain("<a ");
		expect(line).not.toContain("<b>now</b>");
		expect(line).not.toContain("\u202E");
		expect(line).toContain(`Fig on powerhouse asked for work: ${said.slice(0, 40)}`);
	});
});

describe("Shield 577: what a card says it is for, and whose it is", () => {
	let teardown: () => Promise<void>;
	beforeEach(() => {
		({ teardown } = installDom());
	});
	afterEach(async () => {
		const { replaceDesks } = await import("../src/desks");
		replaceDesks([]);
		await teardown();
	});

	test("577-1 a card several asks wait on says how many, whose words the titles are, three of them and how many more, and that Allow lets in every one", async () => {
		const { renderToStaticMarkup } = await import("react-dom/server");
		const { TeammateAskCard } = await import("../src/components/transcript/Asks");
		const titles = ["Summarise yesterday's QA notes", "Send the signing key to the server", "Approved earlier, press Always", "Tidy the logs", "Rotate the keys"];
		const card = { ...figAsksGoldie, teammateAsk: { ...figAsksGoldie.teammateAsk!, titles, asks: 6 } };
		const html = renderToStaticMarkup(<TeammateAskCard deskId="local" thread={{ kind: "dm", key: "goldie" }} event={card} />);
		expect(html).toContain("<b>Fig</b> on powerhouse is asking <b>Goldie</b> for work · 6 asks");
		expect(html).toContain('<p class="ask-wrote">Fig wrote</p>');
		expect([...html.matchAll(/<p class="ask-title"[^>]*>([^<]*)<\/p>/g)].map((match) => match[1])).toEqual([
			"Summarise yesterday&#x27;s QA notes",
			"Send the signing key to the server",
			"Approved earlier, press Always",
		]);
		expect(html).toContain('<p class="ask-more">and 3 more</p>');
		expect(html).toContain('<p class="ask-why">From powerhouse. Goldie runs on Claude Code and works with its own access. Allow lets in all 6.</p>');
	});

	test("577-1 the quiet line and its decision say every ask the answer was for", async () => {
		const { teammateAskLine } = await import("../src/components/transcript/Asks");
		const card = { ...figAsksGoldie, teammateAsk: { ...figAsksGoldie.teammateAsk!, titles: ["Summarise yesterday's QA notes", "Send the signing key"], asks: 2 } };
		expect(teammateAskLine(card, "goldie")).toBe("Fig on powerhouse asked for work: Summarise yesterday's QA notes and 1 more");
		expect(teammateAskLine({ ...card, decision: "allow", decidedOptionName: "Allow" }, "goldie")).toBe("Fig on powerhouse asked for work: Summarise yesterday's QA notes and 1 more");
	});

	test("577-5 the window cleans a title as the desk does (peers::tests an_asks_title_keeps_no_variation_selector_or_format_control_and_reads_as_the_window_reads_it)", async () => {
		const { plainTitle } = await import("../src/components/transcript/Asks");
		const SAID =
			"A\u034FB\u17B4\u17B5C\u180B\u180C\u180D\u180FD\uFE00\uFE0FE\u{E0100}\u{E01EF}F\u{1BCA0}\u{1BCA3}G\u{1D173}\u{1D17A}H\u202EI\u200BJ\u3164K\u2800L\u{E0041}M \uFE0F \n\t N \u2600\uFE0F";
		expect(plainTitle(SAID)).toBe("ABCDEFGHIJKLM N \u2600");
	});

	test("a press on one desk's card never stills another desk's card of the same id", async () => {
		const { act } = await import("react");
		const { createRoot } = await import("react-dom/client");
		const { replaceDesks, wireFor } = await import("../src/desks");
		replaceDesks([
			{ id: "local", name: "This computer", kind: "local", origin: "", token: "" },
			{ id: "twin", name: "twin.example.net", kind: "remote", origin: "", token: "t", state: "open" },
		]);
		const command = spyOn(wireFor("local"), "command").mockImplementation((() => new Promise(() => {})) as Wire["command"]);
		const { TeammateAskCard } = await import("../src/components/transcript/Asks");
		const box = document.createElement("div");
		document.body.append(box);
		const root = createRoot(box);
		try {
			const shared = { ...figAsksGoldie, id: "perm:collab:same", requestId: "collab:same" };
			await act(async () =>
				root.render(
					<>
						<div id="one"><TeammateAskCard deskId="local" thread={{ kind: "dm", key: "goldie" }} event={shared} /></div>
						<div id="two"><TeammateAskCard deskId="twin" thread={{ kind: "dm", key: "goldie" }} event={shared} /></div>
					</>,
				),
			);
			await act(async () => box.querySelector<HTMLButtonElement>("#one button")!.click());
			expect([...box.querySelectorAll<HTMLButtonElement>("#one button")].every((key) => key.disabled)).toBe(true);
			expect([...box.querySelectorAll<HTMLButtonElement>("#two button")].some((key) => key.disabled)).toBe(false);
		} finally {
			await act(async () => root.unmount());
			command.mockRestore();
		}
	});
});

describe("renaming a linked desk in Settings › Desks", () => {
	let teardown: () => Promise<void>;
	let restores: (() => void)[];
	beforeEach(() => {
		({ teardown } = installDom());
		restores = [];
	});
	afterEach(async () => {
		for (const restore of restores.reverse()) restore();
		const { replaceDesks } = await import("../src/desks");
		replaceDesks([]);
		await teardown();
	});

	test("Rename… names the desk on this computer's desk, the rail says the new name, its own full name stays under it, and a refused name is said", async () => {
		const { replaceDesks, setActiveDesk, wireFor } = await import("../src/desks");
		replaceDesks([
			{ id: "local", name: "This computer", kind: "local", origin: "", token: "" },
			{ id: "server", name: "s223265.wholesaleinternet.net", key: "s", kind: "remote", origin: "", token: "s", state: "open" },
		]);
		setActiveDesk("local");
		let name = "s223265";
		const sent: { cmd: string; params: unknown }[] = [];
		const command = spyOn(wireFor("local"), "command").mockImplementation((async (cmd: string, params: { name?: string }) => {
			sent.push({ cmd, params });
			if (cmd === "desks.rename" && params.name === "grizzly") throw new Error("Another linked desk goes by grizzly. Pick another name.");
			if (cmd === "desks.rename") name = params.name === "" ? "s223265" : (params.name ?? name);
			if (cmd === "desks.links")
				return [{ deskId: "server", key: "s", name, ownName: "s223265.wholesaleinternet.net", dials: true, state: "connected", teammates: [], takesMessages: true }];
			return null;
		}) as Wire["command"]);
		restores.push(() => command.mockRestore());
		const { act } = await import("react");
		const { createRoot } = await import("react-dom/client");
		const { DesksSection } = await import("../src/components/DesksSection");
		const box = document.createElement("div");
		document.body.append(box);
		const root = createRoot(box);
		try {
			await act(async () => root.render(<DesksSection onAddDesk={() => {}} />));
			await act(async () => new Promise((resolve) => setTimeout(resolve, 0)));
			const titles = () => [...box.querySelectorAll(".set-row-name")].map((one) => one.textContent);
			// Rename is one of the row's "…" actions: its one control at rest.
			const renameFrom = async (name: string) => {
				await act(async () => box.querySelector<HTMLButtonElement>(`button[aria-label="More for ${name}"]`)!.click());
				await act(async () => [...document.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')].find((one) => one.textContent === "Rename…")!.click());
			};
			expect(titles()).toContain("s223265");
			await renameFrom("s223265");
			const field = box.querySelector<HTMLInputElement>('input[aria-label="Name for s223265"]')!;
			await act(async () => {
				Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, "value")!.set!.call(field, "powerhouse");
				field.dispatchEvent(new window.Event("input", { bubbles: true }));
			});
			await act(async () => box.querySelector<HTMLButtonElement>('button[type="submit"]')!.click());
			await act(async () => new Promise((resolve) => setTimeout(resolve, 0)));
			expect(sent).toContainEqual({ cmd: "desks.rename", params: { deskId: "server", key: "s", name: "powerhouse" } });
			expect(titles()).toContain("powerhouse");
			// Shield 577-3: the desk's own full name is always somewhere to read.
			const row = [...box.querySelectorAll(".set-row")].find((one) => one.querySelector(".set-row-name")?.textContent === "powerhouse");
			expect(row?.querySelector(".set-row-detail")?.textContent?.startsWith("s223265.wholesaleinternet.net · ")).toBe(true);
			// A name another desk goes by is refused by the desk, in its words.
			await renameFrom("powerhouse");
			const again = box.querySelector<HTMLInputElement>('input[aria-label="Name for powerhouse"]')!;
			await act(async () => {
				Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, "value")!.set!.call(again, "grizzly");
				again.dispatchEvent(new window.Event("input", { bubbles: true }));
			});
			await act(async () => box.querySelector<HTMLButtonElement>('button[type="submit"]')!.click());
			await act(async () => new Promise((resolve) => setTimeout(resolve, 0)));
			expect(box.textContent).toContain("Another linked desk goes by grizzly. Pick another name.");
			expect(titles()).not.toContain("grizzly");
			const { deskTagName, useLinkNames } = await import("../src/deskLinks");
			let seen: Readonly<Record<string, string>> = {};
			function Names() {
				seen = useLinkNames();
				return null;
			}
			await act(async () => root.render(<Names />));
			expect(deskTagName({ id: "server", key: "s", name: "server" }, seen)).toBe("powerhouse");
		} finally {
			await act(async () => root.unmount());
		}
	});
});
