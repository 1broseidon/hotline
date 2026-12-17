import { describe, expect, test } from "bun:test";
import { CARD_LIMITS, cardTable, FOLD_LINES, MOST_FIELDS, parseCard, parseDraft, plainText } from "../src/messageObjects";
import { paced, pacedLive } from "../src/pacing";
import { wholeBubbles } from "../src/reveal";
import { withStreaming } from "../src/transcriptFolds";
import { CHECKS, DISK, EXAMPLES, MARISOL, MARISOL_PLAIN, PLANS, RELEASE_NOTES, TUITION } from "./fixtures/cards";

// A draft and a card as data (messageObjects.ts): what the window reads from
// a ```draft and a ```card before it draws anything, and how a reply carrying
// one is paced into bubbles and streamed (pacing.ts, reveal.ts).

/** The text inside a reply's one fence. */
function inside(reply: string): string {
	const lines = reply.split("\n");
	const open = lines.findIndex((line) => line.startsWith("```"));
	const close = lines.findLastIndex((line) => line === "```");
	return lines.slice(open + 1, close).join("\n");
}

describe("a draft's header", () => {
	test("is its Name: value lines up to a blank line; Kind names it and is not a field", () => {
		const draft = parseDraft(inside(MARISOL));
		expect(draft.kind).toBe("Email");
		expect(draft.fields).toEqual([
			{ name: "To", value: "Marisol Vega" },
			{ name: "Subject", value: "Revised quote: three things before we sign" },
		]);
		expect(draft.body.startsWith("Hi Marisol,")).toBe(true);
	});

	test("is optional: with none, every line is the body", () => {
		const draft = parseDraft("Hi Sam,\n\nSee you at nine.");
		expect(draft.kind).toBeUndefined();
		expect(draft.fields).toEqual([]);
		expect(draft.plain).toBe("Hi Sam,\n\nSee you at nine.");
	});

	test("keeps a name it does not know as a field, in the order written", () => {
		const draft = parseDraft("Channel: #launch\nKind: Message\nWhen: Friday 9:00\n\nWe ship at nine.");
		expect(draft.kind).toBe("Message");
		expect(draft.fields).toEqual([
			{ name: "Channel", value: "#launch" },
			{ name: "When", value: "Friday 9:00" },
		]);
		expect(draft.plain).toBe("We ship at nine.");
	});

	test("is no header with more fields than fit, or with no blank line after it, or with a line that is not one: those are the body's words", () => {
		const many = Array.from({ length: MOST_FIELDS + 1 }, (_, at) => `Field${at}: value ${at}`).join("\n");
		expect(parseDraft(`${many}\n\nBody.`).fields).toEqual([]);
		expect(parseDraft(`${many}\n\nBody.`).plain.startsWith("Field0: value 0")).toBe(true);
		expect(parseDraft("To: Sam\nHi Sam, the plan holds.").fields).toEqual([]);
		expect(parseDraft("To: Sam\nHi Sam, the plan holds.\n\nMore.").fields).toEqual([]);
		expect(parseDraft("Hi Sam, quick one: the plan holds.\n\nMore.").fields).toEqual([]);
	});
});

describe("a draft's body", () => {
	test("copies as plain text: marks gone, a link its words and address, list items with -, lines as written", () => {
		const body = [
			"## Launch notes",
			"",
			"**Bold** and _slanted_ and ~~gone~~ words, a [link](https://hotline.dev/docs), <https://hotline.dev> and `code`.",
			"",
			"* one",
			"+ two",
			"1. first",
			"",
			"Best,",
			"George",
		].join("\n");
		expect(plainText(body)).toBe(
			["Launch notes", "", "Bold and slanted and gone words, a link (https://hotline.dev/docs), https://hotline.dev and code.", "", "- one", "- two", "1. first", "", "Best,", "George"].join("\n"),
		);
	});

	test("keeps each line break a break, so a sign-off stays on two lines, and leaves list lines alone", () => {
		const draft = parseDraft("Thanks,\nGeorge\n\n- one\n- two");
		expect(draft.body).toBe("Thanks,  \nGeorge\n\n- one\n- two");
		expect(draft.plain).toBe("Thanks,\nGeorge\n\n- one\n- two");
	});

	test("Marisol's email copies as the body alone, and counts its words and paragraphs", () => {
		const draft = parseDraft(inside(MARISOL));
		expect(draft.plain).toBe(MARISOL_PLAIN);
		expect(draft.words).toBe(MARISOL_PLAIN.split(/\s+/).filter((word) => /[\p{L}\p{N}]/u.test(word)).length);
		expect(draft.words).toBe(146);
		expect(draft.paragraphs).toBe(7);
	});

	test("counts a heading on its own as no paragraph", () => {
		expect(parseDraft("# Title\n\nOne.\n\nTwo.").paragraphs).toBe(2);
	});
});

describe("folding a draft", () => {
	test("an email of a few paragraphs stays whole; release notes fold", () => {
		expect(parseDraft(inside(MARISOL)).lines).toBeLessThanOrEqual(FOLD_LINES);
		expect(parseDraft(inside(RELEASE_NOTES)).lines).toBeGreaterThan(FOLD_LINES);
	});

	test("folds past its line count, counting a long line as the lines it wraps to", () => {
		const short = (n: number) => Array.from({ length: n }, (_, at) => `Line ${at}`).join("\n");
		expect(parseDraft(short(FOLD_LINES)).lines).toBe(FOLD_LINES);
		expect(parseDraft(short(FOLD_LINES + 1)).lines).toBe(FOLD_LINES + 1);
		expect(parseDraft("word ".repeat(100).trim()).lines).toBe(6);
	});
});

describe("a card", () => {
	test("reads every block of the mock's examples, in order", () => {
		expect(parseCard(inside(CHECKS))?.blocks.map((block) => block.type)).toEqual(["figures"]);
		expect(parseCard(inside(DISK))?.blocks.map((block) => block.type)).toEqual(["figure", "progress", "rows"]);
		expect(parseCard(inside(PLANS))?.blocks.map((block) => block.type)).toEqual(["columns", "text"]);
		expect(parseCard(inside(TUITION))?.blocks.map((block) => block.type)).toEqual(["title", "badge", "figure", "text", "progress"]);
		expect(parseCard(inside(TUITION))?.blocks.find((block) => block.type === "badge")).toEqual({ type: "badge", text: "Dec 15", sub: "tomorrow", tone: "warn" });
		expect(parseCard('{"blocks":[{"type":"badge","text":"Passed","tone":"loud"}]}')?.blocks[0]).toEqual({ type: "badge", text: "Passed", sub: undefined, tone: undefined });
		const checks = parseCard(inside(CHECKS))!;
		expect(checks.label).toBe("Checks");
		expect(checks.detail).toBe("Beta 7 candidate · today 13:12");
		expect(checks.blocks[0]).toEqual({
			type: "figures",
			items: [
				{ value: "4,700", unit: undefined, label: "tests passed", change: "+9 since Beta 6", tone: "up" },
				{ value: "0", unit: undefined, label: "failed", change: "1 on the first run", tone: undefined },
				{ value: "9", unit: "of 9", label: "fast checks", change: "2 min 41 s", tone: undefined },
				{ value: "89", unit: undefined, label: "installer tests", change: "+32 today", tone: "up" },
			],
		});
		const plans = parseCard(inside(PLANS))!.blocks[0]!;
		expect(plans.type === "columns" && plans.items.map((one) => one.pick)).toEqual([false, true, false]);
	});

	test("leaves out a block of a type it does not know, or missing what its type needs", () => {
		const card = parseCard(
			JSON.stringify({ label: "Mixed", blocks: [{ type: "keys", items: [{ label: "Pay" }] }, { type: "title" }, { type: "figures", items: [{ value: "3" }] }, { type: "text", text: "Kept." }, "nonsense", null] }),
		);
		expect(card?.blocks).toEqual([{ type: "text", text: "Kept." }]);
	});

	test("is none when nothing drawable is left, or its JSON does not parse or is not a card", () => {
		expect(parseCard(JSON.stringify({ label: "Empty", blocks: [{ type: "keys" }] }))).toBeNull();
		expect(parseCard(JSON.stringify({ label: "Empty", blocks: [] }))).toBeNull();
		expect(parseCard('{"label": "Checks", "blocks": [')).toBeNull();
		expect(parseCard("[1, 2]")).toBeNull();
		expect(parseCard('{"label": "No blocks"}')).toBeNull();
		expect(parseCard("not json at all")).toBeNull();
	});

	test("is none past any limit: blocks, figures, rows, columns, a column's lines, a string's length", () => {
		const text = { type: "text", text: "x" };
		const card = (blocks: unknown[]) => JSON.stringify({ label: "Limit", blocks });
		expect(parseCard(card(Array(CARD_LIMITS.blocks).fill(text)))).not.toBeNull();
		expect(parseCard(card(Array(CARD_LIMITS.blocks + 1).fill(text)))).toBeNull();
		expect(parseCard(card(Array(CARD_LIMITS.blocks + 1).fill({ type: "unknown" })))).toBeNull();
		const figure = { value: "1", label: "one" };
		expect(parseCard(card([{ type: "figures", items: Array(4).fill(figure) }]))).not.toBeNull();
		expect(parseCard(card([{ type: "figures", items: Array(5).fill(figure) }]))).toBeNull();
		expect(parseCard(card([{ type: "rows", items: Array(8).fill({ title: "a" }) }]))).not.toBeNull();
		expect(parseCard(card([{ type: "rows", items: Array(9).fill({ title: "a" }) }]))).toBeNull();
		const column = { name: "A", value: "$1", lines: [] };
		expect(parseCard(card([{ type: "columns", items: Array(3).fill(column) }]))).not.toBeNull();
		expect(parseCard(card([{ type: "columns", items: Array(4).fill(column) }]))).toBeNull();
		expect(parseCard(card([{ type: "columns", items: [{ ...column, lines: Array(9).fill("a") }] }]))).toBeNull();
		expect(parseCard(card([{ type: "title", text: "t".repeat(CARD_LIMITS.line) }]))).not.toBeNull();
		expect(parseCard(card([{ type: "title", text: "t".repeat(CARD_LIMITS.line + 1) }]))).toBeNull();
		expect(parseCard(JSON.stringify({ label: "l".repeat(CARD_LIMITS.short + 1), blocks: [text] }))).toBeNull();
		expect(parseCard(card([{ type: "text", text: "t".repeat(CARD_LIMITS.text + 1) }]))).toBeNull();
	});

	test("takes a number where a value is written as one, holds a share between 0 and 1, and knows two tones", () => {
		const card = parseCard(
			JSON.stringify({
				blocks: [
					{ type: "figure", value: 4700 },
					{ type: "progress", value: 1.4 },
					{ type: "progress", value: "half" },
					{ type: "figures", items: [{ value: 1, label: "a", tone: "red" }] },
				],
			}),
		);
		expect(card?.label).toBeUndefined();
		expect(card?.blocks).toEqual([
			{ type: "figure", value: "4700", unit: undefined, label: undefined },
			{ type: "progress", value: 1, left: undefined, right: undefined },
			{ type: "figures", items: [{ value: "1", unit: undefined, label: "a", change: undefined, tone: undefined }] },
		]);
	});

	test("copies its figures, rows and columns as tab-separated lines, and nothing else", () => {
		expect(cardTable(parseCard(inside(CHECKS))!)).toBe(
			["tests passed\t4,700\t+9 since Beta 6", "failed\t0\t1 on the first run", "fast checks\t9 of 9\t2 min 41 s", "installer tests\t89\t+32 today"].join("\n"),
		);
		expect(cardTable(parseCard(inside(DISK))!)).toBe(["Desktop build cache\tsafe to clear\t142 GB", "Linux check volume\tsafe to clear\t93 GB", "Phone build\t\t3.1 GB"].join("\n"));
		expect(cardTable(parseCard(inside(PLANS))!)).toBe(
			[
				"Always Free\t8 cores\t16 cores",
				"$0\t$29 / mo\t$88 / mo",
				"4 cores · 24 GB\t8 cores · 48 GB\t16 cores · 96 GB",
				"200 GB disk\t200 GB disk\t500 GB disk",
				"1 teammate computer\t2 teammate computers\t4 teammate computers",
				"No reserved IP guarantee\tReserved public IP\tReserved public IP",
			].join("\n"),
		);
		expect(cardTable(parseCard(inside(TUITION))!)).toBeUndefined();
	});
});

describe("pacing a reply that carries a draft or a card", () => {
	test("every example is one bubble: the sentence and the sheet it hands over", () => {
		for (const [name, reply] of Object.entries(EXAMPLES)) {
			expect({ name, bubbles: paced(reply) }).toEqual({ name, bubbles: [reply] });
			expect({ name, bubbles: pacedLive(reply) }).toEqual({ name, bubbles: [reply] });
		}
	});

	test("a draft is never split, however many blank lines it holds, and what follows it is its own bubble", () => {
		const after = "If you want it warmer or shorter, say so and I will redo it before you send it.";
		expect(paced(`${MARISOL}\n\n${after}`)).toEqual([MARISOL, after]);
	});

	test("code after a long sentence keeps its own bubble, as before", () => {
		const lead = "Here is the function that reads the lease, with the bounds check you asked about.";
		const code = "```rust\nfn lease(term: Duration) -> Lease {\n    Lease::new(term.min(MAX_TERM))\n}\n```";
		expect(paced(`${lead}\n\n${code}`)).toEqual([lead, code]);
		const other = code.replace("rust", "cardinal");
		expect(paced(`${lead}\n\n${other}`)).toEqual([lead, other]);
	});

	test("two sheets in one reply each stay whole", () => {
		const reply = `${MARISOL}\n\n${CHECKS}`;
		expect(paced(reply)).toEqual([MARISOL, CHECKS]);
	});
});

describe("streaming a reply with a draft or a card", () => {
	/** The bubbles drawn while `text` has arrived so far. */
	const drawn = (text: string) => withStreaming([], [{ messageId: "m", kind: "agent", text, ts: 1 }]).map((block) => (block.kind === "event" && block.event.kind === "agent" ? block.event.text : ""));

	test("never draws a fence still open: the sentence stands alone until the sheet is whole", () => {
		const lead = "Here’s a draft to Marisol. It asks for the 18th, the higher tile allowance and the 10% holdback.";
		for (let at = MARISOL.indexOf("```draft") + 3; at < MARISOL.length; at += 17) {
			const bubbles = drawn(MARISOL.slice(0, at));
			expect(bubbles).toEqual([lead]);
		}
		expect(drawn(`${MARISOL}\n\n`)).toEqual([MARISOL]);
		expect(wholeBubbles(CHECKS.slice(0, -10))).not.toContain("```card");
	});

	test("the sentence keeps its bubble's id when its sheet joins it, so nothing moves", () => {
		const live = withStreaming([], [{ messageId: "m", kind: "agent", text: `${CHECKS.split("\n\n")[0]}\n\n\`\`\`card\n{"label"`, ts: 1 }]);
		const done = withStreaming([], [{ messageId: "m", kind: "agent", text: `${CHECKS}\n\n`, ts: 1 }]);
		expect(live.map((block) => (block.kind === "event" ? block.event.id : ""))).toEqual(["m"]);
		expect(done.map((block) => (block.kind === "event" ? block.event.id : ""))).toEqual(["m"]);
	});
});
