import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test";
import type { Window } from "happy-dom";
import type { Root } from "react-dom/client";
import { installDom } from "./dom";
import { CHECKS, DISK, EXAMPLES, MARISOL, MARISOL_PLAIN, PLANS, RELEASE_NOTES, TUITION } from "./fixtures/cards";

// A draft and a card drawn in a bubble (DraftSheet.tsx, CardSheet.tsx), from
// the replies of the approved mock-up (fixtures/cards.ts), on the sheet a
// table and code already use, and opened in the open view.

class NoResize {
	observe() {}
	unobserve() {}
	disconnect() {}
}

Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false }) } });
const { Markdown } = await import("../src/components/Markdown");
const { BubbleToolbar, OpenFull, SaidBy } = await import("../src/components/Sheet");
const { FullView } = await import("../src/components/FullView");
const { Speakers } = await import("../src/ui/OpenBand");
type FullObject = import("../src/components/Sheet").FullObject;
type BubbleTools = import("../src/components/Sheet").BubbleTools;

let act: typeof import("react").act;
let root: Root;
let container: HTMLDivElement;
let dom: Window;
let teardown: () => Promise<void>;
let clipboard: string[];
let opened: FullObject[];

beforeEach(async () => {
	({ dom, teardown } = installDom({ ResizeObserver: NoResize }));
	Object.assign(globalThis, { MutationObserver: dom.MutationObserver, HTMLElement: dom.HTMLElement });
	clipboard = [];
	opened = [];
	spyOn(dom.navigator.clipboard, "writeText").mockImplementation(async (text) => {
		clipboard.push(text);
	});
	act = (await import("react")).act;
	container = document.createElement("div");
	document.body.append(container);
	root = (await import("react-dom/client")).createRoot(container);
});

afterEach(async () => {
	await act(async () => root.unmount());
	await teardown();
});

const SAID = { personaId: "juno", ts: Date.now() - 4 * 60_000 };

/** A reply as Juno's bubble draws it; `full` where the window can open an object, `tools` inside the bubble's toolbar. */
async function say(text: string, { full = true, tools = null as BubbleTools | null } = {}) {
	await act(async () =>
		root.render(
			<div className="speech said-them">
				<SaidBy.Provider value={SAID}>
					<OpenFull.Provider value={full ? (object) => opened.push(object) : null}>
						<BubbleToolbar.Provider value={tools}>
							<Markdown text={text} />
						</BubbleToolbar.Provider>
					</OpenFull.Provider>
				</SaidBy.Provider>
			</div>,
		),
	);
}

const settle = () => act(async () => new Promise((done) => setTimeout(done, 0)));
const sheets = (kind: string) => [...container.querySelectorAll<HTMLElement>(`[data-sheet="${kind}"]`)];
const sheet = (kind: string) => sheets(kind)[0]!;
const label = (kind: string) => sheet(kind).querySelector(".sheet-label")?.textContent;
const keys = (kind: string) => [...sheet(kind).querySelectorAll<HTMLButtonElement>(".sheet-key")];
const key = (kind: string, name: string) => keys(kind).find((one) => one.textContent === name)!;
const texts = (scope: ParentNode, selector: string) => [...scope.querySelectorAll(selector)].map((one) => one.textContent);

describe("a draft", () => {
	test("sits on one sheet in the bubble, under the sentence that hands it over", async () => {
		await say(MARISOL);
		const bubble = container.querySelector(".md")!;
		expect(bubble.firstElementChild?.textContent).toBe("Here’s a draft to Marisol. It asks for the 18th, the higher tile allowance and the 10% holdback.");
		expect(sheets("draft")).toHaveLength(1);
		expect(sheets("code")).toHaveLength(0);
		expect(label("draft")).toBe("Draft · Email · 146 words");
		expect(sheet("draft").querySelector(".sheet-label b")?.textContent).toBe("Draft");
	});

	test("shows its fields over the body, a name column and each value, Subject in medium weight", async () => {
		await say(MARISOL);
		expect(texts(sheet("draft"), ".draft-field dt")).toEqual(["To", "Subject"]);
		expect(texts(sheet("draft"), ".draft-value")).toEqual(["Marisol Vega", "Revised quote: three things before we sign"]);
		const subject = sheet("draft").querySelectorAll(".draft-field")[1]!;
		expect(subject.hasAttribute("data-subject")).toBe(true);
		expect(sheet("draft").querySelectorAll(".draft-body p")).toHaveLength(7);
		// The sign-off keeps its line break.
		expect(sheet("draft").querySelector(".draft-body p:last-child br")).not.toBeNull();
	});

	test("has Copy on its head with its word, in or out of a bubble, and it takes the body as plain text", async () => {
		for (const tools of [null, { node: null, active: null, offer() {}, release() {} }]) {
			clipboard = [];
			await act(async () => root.render(null));
			await say(MARISOL, { tools });
			expect(keys("draft").map((one) => one.textContent)).toEqual(["Copy"]);
			expect(sheet("draft").querySelector(".sheet-keys")?.hasAttribute("data-standing")).toBe(true);
			await act(async () => key("draft", "Copy").click());
			expect(clipboard).toEqual([MARISOL_PLAIN]);
		}
	});

	test("in a bubble takes the keyboard's focus and is named for a screen reader by what it is", async () => {
		await say(MARISOL, { tools: { node: null, active: null, offer() {}, release() {} } });
		expect(sheet("draft").tabIndex).toBe(0);
		expect(sheet("draft").getAttribute("role")).toBe("group");
		expect(sheet("draft").getAttribute("aria-label")).toBe("Draft, Email, 146 words");
		// ⌘C on the focused sheet copies the body.
		await act(async () => {
			sheet("draft").focus();
			sheet("draft").dispatchEvent(new dom.KeyboardEvent("keydown", { key: "c", metaKey: true, bubbles: true }) as unknown as Event);
		});
		expect(clipboard).toEqual([MARISOL_PLAIN]);
	});

	test("a field's value is a press to copy it, which says Copied in the name's place and opens nothing", async () => {
		await say(RELEASE_NOTES.replace("Kind: Release notes", "Kind: Release notes\nTo: The changelog"));
		const value = sheet("draft").querySelector<HTMLButtonElement>(".draft-value")!;
		expect(value.title).toBe("Copy to");
		await act(async () => value.click());
		expect(clipboard).toEqual(["The changelog"]);
		expect(texts(sheet("draft"), ".draft-field dt")).toEqual(["Copied"]);
		expect(opened).toHaveLength(0);
	});

	test("that fits stays whole, with nothing to open", async () => {
		await say(MARISOL);
		expect(sheet("draft").hasAttribute("data-cut")).toBe(false);
		expect(sheet("draft").querySelector(".sheet-cut")).toBeNull();
	});

	test("that is long folds, says Show all and how long it is, and opens on a press", async () => {
		await say(RELEASE_NOTES);
		expect(sheet("draft").getAttribute("data-cut")).toBe("tall");
		const cut = sheet("draft").querySelector<HTMLButtonElement>(".sheet-cut")!;
		expect(cut.querySelector("b")?.textContent).toBe("Show all");
		expect(cut.textContent).toMatch(/^Show all\d+ words · \d+ paragraphs$/);
		expect(keys("draft").map((one) => one.textContent)).toEqual(["Open", "Copy"]);
		await act(async () => cut.click());
		expect(opened).toHaveLength(1);
		expect(opened[0]!.kind).toBe("draft");
		expect(opened[0]!.fact).toMatch(/^Draft · Release notes · \d+ words · \d+ paragraphs$/);
		expect(opened[0]!.caption).toBe("Release notes for Beta 7, written for the changelog.");
	});

	test("folded, Copy still takes all of it and opens nothing; Open opens it", async () => {
		await say(RELEASE_NOTES);
		await act(async () => key("draft", "Copy").click());
		expect(clipboard).toHaveLength(1);
		expect(clipboard[0]!.startsWith("New in Beta 7\n\nA real certificate")).toBe(true);
		expect(clipboard[0]!.endsWith("say which build they are for.")).toBe(true);
		expect(clipboard[0]).not.toContain("**");
		expect(opened).toHaveLength(0);
		await act(async () => key("draft", "Open").click());
		expect(opened).toHaveLength(1);
	});

	test("is never folded where nothing can open it", async () => {
		await say(RELEASE_NOTES, { full: false });
		expect(sheet("draft").hasAttribute("data-cut")).toBe(false);
		expect(keys("draft").map((one) => one.textContent)).toEqual(["Copy"]);
	});

	test("opens whole in the open view, its fact on the band and Copy taking the body as plain text", async () => {
		await say(RELEASE_NOTES);
		await act(async () => key("draft", "Open").click());
		const { sheet: _, ...still } = opened[0]!;
		await act(async () => root.render(null));
		await act(async () =>
			root.render(
				<Speakers.Provider value={() => ({ id: "juno", name: "Juno" })}>
					<FullView object={still} onClose={() => {}} />
				</Speakers.Provider>,
			),
		);
		await settle();
		const view = document.querySelector<HTMLElement>(".full-view")!;
		expect(view.dataset["kind"]).toBe("draft");
		expect(view.querySelector(".open-band")?.textContent).toContain("Draft · Release notes");
		const drawn = view.querySelector<HTMLElement>('.full-view-object [data-sheet="draft"]')!;
		expect(drawn.hasAttribute("data-cut")).toBe(false);
		expect(drawn.querySelector(".draft-body")?.textContent).toContain("say which build they are for.");
		const copy = [...view.querySelectorAll<HTMLButtonElement>(".open-band .sheet-key")].find((one) => one.textContent === "Copy")!;
		expect(copy.title).toBe("Copy the draft as plain text");
		await act(async () => copy.click());
		expect(clipboard[0]!.startsWith("New in Beta 7")).toBe(true);
	});

	test("draws its body's words and nothing else: no link to open, no chip, no picture, no HTML", async () => {
		await say("```draft\nSee [the docs](https://hotline.dev/docs) and `make check`. ![x](https://e.vil/p.png) <b>bold</b>\n```");
		const body = sheet("draft").querySelector(".draft-body")!;
		expect(body.querySelector("a, code, img, b")).toBeNull();
		expect(body.textContent).toBe("See the docs (https://hotline.dev/docs) and make check. x bold");
	});
});

describe("a card", () => {
	test("Checks: four figures in a row under its label, each read as one phrase", async () => {
		await say(CHECKS);
		expect(sheets("card")).toHaveLength(1);
		expect(label("card")).toBe("Checks · Beta 7 candidate · today 13:12");
		const items = [...sheet("card").querySelectorAll<HTMLElement>(".card-figure-item")];
		expect(items.map((one) => one.textContent)).toEqual(["4,700 tests passed +9 since Beta 6", "0 failed 1 on the first run", "9 of 9 fast checks 2 min 41 s", "89 installer tests +32 today"]);
		expect(items.map((one) => one.querySelector(".card-change")?.getAttribute("data-tone") ?? null)).toEqual(["up", null, null, "up"]);
		expect(sheet("card").querySelector(".card-figures")?.getAttribute("data-count")).toBe("4");
		expect(sheet("card").querySelector(".card-figures")?.tagName).toBe("UL");
	});

	test("Disk: one figure, a share as a meter and rows", async () => {
		await say(DISK);
		expect(label("card")).toBe("Disk · Macintosh HD");
		expect(sheet("card").querySelector(".card-figure")?.textContent).toBe("14 GB free of 1.8 TB");
		const meter = sheet("card").querySelector<HTMLElement>('[role="meter"]')!;
		expect(meter.getAttribute("aria-valuenow")).toBe("99");
		expect(meter.getAttribute("aria-valuetext")).toBe("1.79 TB used, 99%");
		expect(meter.querySelector("span")?.getAttribute("style")).toContain("width: 99%");
		expect(texts(sheet("card"), ".card-ends span")).toEqual(["1.79 TB used", "99%"]);
		expect(texts(sheet("card"), ".card-row")).toEqual(["Desktop build cache safe to clear142 GB", "Linux check volume safe to clear93 GB", "Phone build3.1 GB"]);
	});

	test("Plans: three columns, the pick by its edge and the word Pick, a lacking line quieter, then a sentence", async () => {
		await say(PLANS);
		const columns = [...sheet("card").querySelectorAll<HTMLElement>(".card-column")];
		expect(columns.map((one) => one.hasAttribute("data-pick"))).toEqual([false, true, false]);
		expect(columns[1]!.querySelector(".card-column-name")?.textContent).toBe("8 cores Pick");
		expect(columns.map((one) => one.querySelector(".card-column-value")?.textContent)).toEqual(["$0", "$29 / mo", "$88 / mo"]);
		const lacking = columns[0]!.querySelector("[data-lacks]")!;
		expect(lacking.textContent).toBe("No reserved IP guarantee");
		expect(sheet("card").querySelector(".card-text")?.textContent).toBe("Prices here are placeholders for the mock-up, not a quote.");
	});

	test("a badge stands first, at the top right, whatever its place in the card", async () => {
		await say(TUITION);
		const body = sheet("card").querySelector(".card-body")!;
		expect([...body.children].map((one) => one.className)).toEqual(["card-badge", "card-title", "card-figure", "card-text", "card-progress"]);
		expect(body.querySelector(".card-badge")?.textContent).toBe("Dec 15 tomorrow");
	});

	test("copies its figures as tab-separated lines; a card without figures, rows or columns has no Copy", async () => {
		await say(CHECKS);
		await act(async () => key("card", "Copy").click());
		expect(clipboard[0]).toBe(["tests passed\t4,700\t+9 since Beta 6", "failed\t0\t1 on the first run", "fast checks\t9 of 9\t2 min 41 s", "installer tests\t89\t+32 today"].join("\n"));
		await say(TUITION);
		expect(keys("card")).toEqual([]);
	});

	test("in a bubble is named by its label for a screen reader, and offers its figures to the bubble's Copy", async () => {
		const offered: { id: string; copy?: { text: string; title: string } }[] = [];
		const tools = { node: null, active: null, offer: (id: string, _top: number, copy?: { text: string; title: string }) => offered.push({ id, ...(copy ? { copy } : {}) }), release() {} };
		await say(CHECKS, { tools });
		expect(sheet("card").getAttribute("aria-label")).toBe("Checks, Beta 7 candidate · today 13:12");
		expect(sheet("card").tabIndex).toBe(0);
		await act(async () => sheet("card").dispatchEvent(new dom.MouseEvent("mouseover", { bubbles: true }) as unknown as Event));
		await act(async () => sheet("card").dispatchEvent(new dom.FocusEvent("focusin", { bubbles: true }) as unknown as Event));
		expect(offered.at(-1)?.copy?.title).toBe("Copy the figures");
		expect(offered.at(-1)?.copy?.text.split("\n")[0]).toBe("tests passed\t4,700\t+9 since Beta 6");
	});

	test("draws a string as the text it is: a <script> or markdown in it is shown, never run or styled", async () => {
		const card = { label: "<b>Odd</b>", blocks: [{ type: "title", text: "<script>window.ran = true</script>" }, { type: "text", text: "**not bold** and [a link](https://e.vil) and https://e.vil" }] };
		await say(`Here.\n\n\`\`\`card\n${JSON.stringify(card)}\n\`\`\``);
		expect(container.querySelector("script, a, strong")).toBeNull();
		expect([...container.querySelectorAll("b")].map((one) => one.parentElement?.className)).toEqual(["sheet-label"]);
		expect(label("card")).toBe("<b>Odd</b>");
		expect(sheet("card").querySelector(".card-title")?.textContent).toBe("<script>window.ran = true</script>");
		expect(sheet("card").querySelector(".card-text")?.textContent).toBe("**not bold** and [a link](https://e.vil) and https://e.vil");
		expect((window as unknown as { ran?: boolean }).ran).toBeUndefined();
	});

	test("that is not one the window can draw is its source, as code: bad JSON, a broken limit, nothing drawable", async () => {
		const bad = ['{"label": "Checks", "blocks": [', JSON.stringify({ label: "Too many", blocks: Array(13).fill({ type: "text", text: "x" }) }), JSON.stringify({ label: "Unknown", blocks: [{ type: "keys" }] })];
		for (const source of bad) {
			await say(`Here.\n\n\`\`\`card\n${source}\n\`\`\``);
			expect(sheets("card")).toHaveLength(0);
			expect(sheets("code")).toHaveLength(1);
			expect(label("code")).toBe("card");
			expect(sheet("code").querySelector(".code-body")?.textContent).toBe(source);
		}
	});
});

describe("a reply with them", () => {
	test("draws every example from the mock-up as its sheet, none as code", async () => {
		for (const [name, reply] of Object.entries(EXAMPLES)) {
			await say(reply);
			const kind = reply.includes("```draft") ? "draft" : "card";
			expect({ name, drawn: sheets(kind).length, code: sheets("code").length }).toEqual({ name, drawn: 1, code: 0 });
		}
	});

	test("with two sheets draws both, each its own", async () => {
		await say(`${MARISOL}\n\n${CHECKS}`);
		expect(sheets("draft")).toHaveLength(1);
		expect(sheets("card")).toHaveLength(1);
		expect(label("draft")).toBe("Draft · Email · 146 words");
		expect(label("card")).toBe("Checks · Beta 7 candidate · today 13:12");
	});

	test("with a fence never closed draws without breaking: a draft its words so far, a card its source", async () => {
		await say("Here’s the start of it.\n\n```draft\nKind: Email\nTo: Sam\n\nHi Sam,\n\nThe plan");
		expect(label("draft")).toBe("Draft · Email · 4 words");
		expect(texts(sheet("draft"), ".draft-body p")).toEqual(["Hi Sam,", "The plan"]);
		await say('Here’s the start of it.\n\n```card\n{"label": "Checks", "blocks": [{"type": "figures"');
		expect(sheets("card")).toHaveLength(0);
		expect(sheets("code")).toHaveLength(1);
	});
});
