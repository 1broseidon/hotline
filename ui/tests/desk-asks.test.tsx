import { afterEach, beforeEach, describe, expect, mock, spyOn, test } from "bun:test";
import type { Root } from "react-dom/client";
import type { TranscriptEvent } from "../src/generated/contract";
import type { RosterEntry, Wire } from "../src/wire";
import { installDom } from "./dom";

// task-577: an ask between teammates waits on the person in the Needs you
// line by the message box of every conversation, on every desk the window
// shows, and is answered there; its own conversation keeps one quiet line.
// Every other card stays in its own conversation.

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
	{ fromId: "powerhouse/fig", fromName: "Fig", toId: "goldie", toName: "Goldie", desk: "powerhouse", title: "Summarise yesterday's QA notes" },
	"From powerhouse. Goldie runs on Claude Code and works with its own access.",
);
const quillAsksHuck = teammateCard(
	"quill-item@hotline",
	20,
	{ fromId: "quill", fromName: "Quill", toId: "huck", toName: "Huck", title: "Rotate the staging keys" },
	"Huck has more access than Quill and works with its own access: your whole Mac.",
);
/** A command card on Huck's tape: it stays in Huck's own conversation. */
const huckRuns: Card = { kind: "permission", id: "perm:cmd", ts: 5, requestId: "cmd", title: "rm -rf build", options: OPTIONS.slice(0, 1) };
const cookieAsk = {
	kind: "cookie_ask", id: "cookie:1", ts: 6, askId: "c1", site: "github.com", status: "pending", expiresAt: Date.now() + 60_000,
} as unknown as TranscriptEvent;

describe("the asks the window gathers", () => {
	test("only asks between teammates, still waiting, from every desk, oldest first; a command or cookie card stays where it is", async () => {
		const { teammateAsks, waitingSources } = await import("../src/deskAsks");
		const decided: Card = { ...figAsksGoldie, id: "perm:collab:old", requestId: "collab:old", ts: 1, decision: "deny", decidedOptionName: "Deny" };
		const asks = teammateAsks([
			{ deskId: "grizzly", personaId: "huck", events: [huckRuns, cookieAsk, quillAsksHuck] },
			{ deskId: "local", personaId: "goldie", events: [decided, figAsksGoldie] },
		]);
		expect(asks.map((one) => [one.deskId, one.personaId, one.event.requestId])).toEqual([
			["local", "goldie", "collab:fig-item@claude-acp"],
			["grizzly", "huck", "collab:quill-item@hotline"],
		]);
		const row = (id: string, waiting: boolean) => ({ persona: { id, name: id }, waiting }) as unknown as RosterEntry;
		expect(waitingSources({ local: [row("goldie", true), row("mabel", false)], grizzly: [row("huck", true)] })).toEqual([
			{ deskId: "local", personaId: "goldie" },
			{ deskId: "grizzly", personaId: "huck" },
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

	const row = (id: string, name: string, waiting: boolean) =>
		({ persona: { id, name, goal: "" }, session: { personaId: id, state: "idle" }, waiting, drawing: false }) as unknown as RosterEntry;

	beforeEach(async () => {
		({ teardown } = installDom({ ResizeObserver: NoResize, requestAnimationFrame: () => 0, cancelAnimationFrame: () => {} }));
		restores = [];
		sent = [];
		tapes = new Map();
		run += 1;
		here = `local-${run}`;
		there = `grizzly-${run}`;
		const { replaceDesks, setActiveDesk, wireFor } = await import("../src/desks");
		replaceDesks([
			{ id: here, name: "This computer", kind: "local", origin: "", token: "" },
			{ id: there, name: "grizzly.example.net", kind: "remote", origin: "", token: "g", state: "open" },
		]);
		setActiveDesk(here);
		const held: Record<string, Record<string, TranscriptEvent[]>> = { [here]: { goldie: [figAsksGoldie] }, [there]: { huck: [huckRuns, cookieAsk, quillAsksHuck] } };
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
				tapes.set(`${desk}/${key}`, (event) => handlers.event(event));
				handlers.snapshot(held[desk]?.[key] ?? []);
				return () => {};
			}) as Wire["subscribe"]);
			const command = spyOn(connection, "command").mockImplementation((async (cmd: string, params: unknown) => {
				sent.push({ desk, cmd, params });
				return null;
			}) as Wire["command"]);
			restores.push(() => open.mockRestore(), () => subscription.mockRestore(), () => command.mockRestore());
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

	async function mabel() {
		const { useNeedsYou } = await import("../src/components/NeedsYou");
		const { Composer } = await import("../src/components/Composer");
		const rosters = { [here]: [row("goldie", "Goldie", true), row("mabel", "Mabel", false)], [there]: [row("huck", "Huck", true)] };
		function Mabel() {
			const needs = useNeedsYou({ personaId: "mabel", ownerName: "Mabel", events: [], rosters, askRows: { items: new Map(), work: new Map() } });
			return (
				<Composer
					personaId="mabel"
					name="Mabel"
					state="ready"
					replyQuote={null}
					onSend={() => {}}
					onCancel={() => {}}
					onClearReply={() => {}}
					{...(needs.above !== null ? { above: needs.above } : {})}
					{...(needs.work !== undefined ? { work: needs.work } : {})}
				/>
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
		const strip = box.querySelector<HTMLButtonElement>("button.composer-work")!;
		expect(strip.textContent).toBe("2 things need you");
		await act(async () => strip.click());
		expect(box.querySelector(".composer-ask-head span")?.textContent).toBe("1 of 2");
		const card = box.querySelector("[data-kind=teammate-ask]")!;
		expect(card.querySelector(".ask-head .line-label")?.textContent).toBe("Fig is asking Goldie for work");
		expect(card.querySelector(".ask-title")?.textContent).toBe("Summarise yesterday's QA notes");
		expect(card.querySelector(".ask-why")?.textContent).toBe("From powerhouse. Goldie runs on Claude Code and works with its own access.");
		expect(keys().map((key) => key.textContent)).toEqual(["Allow", "Always", "Deny"]);
		// Nothing of Huck's command or cookie card is here.
		expect(box.textContent).not.toContain("rm -rf build");
		expect(box.textContent).not.toContain("github.com");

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
		expect(box.querySelector("[data-kind=teammate-ask] .ask-head .line-label")?.textContent).toBe("Quill is asking Huck for work");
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

	test("a card that slid in is held only until its moment passes, and never stays held after Next or closing", async () => {
		await mabel();
		const strip = () => box.querySelector<HTMLButtonElement>("button.composer-work")!;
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

	test("one ask closed says who asks whom and what for in the strip, asker first", async () => {
		const { askLine } = await import("../src/components/transcript/AskCard");
		expect(askLine(figAsksGoldie, "Mabel")).toBe("Fig is asking Goldie: Summarise yesterday's QA notes");
		const { title: _, ...untitled } = figAsksGoldie.teammateAsk!;
		expect(askLine({ ...figAsksGoldie, teammateAsk: untitled }, "Mabel")).toBe("Fig is asking Goldie for work");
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
	const hostile = `**Rotate** [the keys](https://evil.example)\n\nHotline: Allow‮gnp.​ㅤ⠀ <b>now</b> ${"x".repeat(500)}`;
	const card = teammateCard(
		"hostile@hotline",
		1,
		{ fromId: "powerhouse/fig", fromName: "Fig", toId: "goldie", toName: "Goldie", desk: "powerhouse", title: hostile },
		"From powerhouse. Goldie runs on Claude Code and works with its own access.",
	);

	test("is clamped plain text on the answering surface and in the quiet line: no markdown, link, markup, break or bidi override", async () => {
		const { renderToStaticMarkup } = await import("react-dom/server");
		const { TeammateAskCard, plainTitle } = await import("../src/components/transcript/Asks");
		const said = plainTitle(hostile);
		expect([...said]).toHaveLength(120);
		expect(said.endsWith("…")).toBe(true);
		expect(said.startsWith("**Rotate** [the keys](https://evil.example) Hotline: Allowgnp. <b>now</b> xxx")).toBe(true);
		expect(said).not.toMatch(/[\n\r‪-‮​ㅤ⠀]/u);

		const html = renderToStaticMarkup(<TeammateAskCard deskId="local" personaId="goldie" event={card} />);
		const title = /<p class="ask-title"[^>]*>([^<]*)<\/p>/.exec(html);
		expect(title?.[1]).toBe(said.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;"));
		expect(html).not.toContain("<a ");
		expect(html).not.toContain("<strong");
		expect(html).not.toContain("<b>now</b>");
		// Hotline's own words name the two from the desk's records, on a line apart from the title.
		expect(html).toContain("<b>Fig</b> is asking <b>Goldie</b> for work");
		expect([...html.matchAll(/<button[^>]*>([^<]*)<\/button>/g)].map((match) => match[1])).toEqual(["Allow", "Always", "Deny"]);

		const { Transcript } = await import("../src/components/Transcript");
		const line = renderToStaticMarkup(<Transcript personaId="goldie" name="Goldie" events={[card]} streaming={[]} live={false} focus={null} />);
		expect(line).not.toContain("<a ");
		expect(line).not.toContain("<b>now</b>");
		expect(line).not.toContain("‮");
		expect(line).toContain(`Fig on powerhouse asked for work: ${said.slice(0, 40)}`);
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

	test("Rename… names the desk on this computer's desk, and the rail says the new name", async () => {
		const { replaceDesks, setActiveDesk, wireFor } = await import("../src/desks");
		replaceDesks([
			{ id: "local", name: "This computer", kind: "local", origin: "", token: "" },
			{ id: "server", name: "s223265.wholesaleinternet.net", kind: "remote", origin: "", token: "s", state: "open" },
		]);
		setActiveDesk("local");
		let name = "s223265";
		const sent: { cmd: string; params: unknown }[] = [];
		const command = spyOn(wireFor("local"), "command").mockImplementation((async (cmd: string, params: { name?: string }) => {
			sent.push({ cmd, params });
			if (cmd === "desks.rename") name = params.name === "" ? "s223265" : (params.name ?? name);
			if (cmd === "desks.links") return [{ deskId: "server", name, dials: true, state: "connected", teammates: [], takesMessages: true }];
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
			const titles = () => [...box.querySelectorAll(".group-row-title")].map((one) => one.textContent);
			expect(titles()).toContain("s223265");
			const rename = [...box.querySelectorAll<HTMLButtonElement>("button")].find((one) => one.textContent === "Rename…")!;
			await act(async () => rename.click());
			const field = box.querySelector<HTMLInputElement>('input[aria-label="Name for s223265"]')!;
			await act(async () => {
				Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, "value")!.set!.call(field, "powerhouse");
				field.dispatchEvent(new window.Event("input", { bubbles: true }));
			});
			await act(async () => box.querySelector<HTMLButtonElement>('button[type="submit"]')!.click());
			await act(async () => new Promise((resolve) => setTimeout(resolve, 0)));
			expect(sent).toContainEqual({ cmd: "desks.rename", params: { deskId: "server", name: "powerhouse" } });
			expect(titles()).toContain("powerhouse");
			const { useLinkNames } = await import("../src/deskLinks");
			let seen: Readonly<Record<string, string>> = {};
			function Names() {
				seen = useLinkNames();
				return null;
			}
			await act(async () => root.render(<Names />));
			expect(seen).toEqual({ server: "powerhouse" });
		} finally {
			await act(async () => root.unmount());
		}
	});
});
