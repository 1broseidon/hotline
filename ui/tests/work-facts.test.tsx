import { afterEach, beforeEach, describe, expect, mock, test } from "bun:test";
import type { Root } from "react-dom/client";
import type { Activity } from "../src/activity";
import type { Step } from "../src/scheduledRuns";
import { installDom } from "./dom";

// Rendering needs the shell's platform and motion preference, not a live desk.
Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false }) } });
const real = await import("../src/voice/transcription");
mock.module("../src/voice/transcription", () => ({ ...real, hearsOnThisMac: async () => true }));

let act: typeof import("react").act;
let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;

beforeEach(async () => {
	({ teardown } = installDom());
	act = (await import("react")).act;
	const { createRoot } = await import("react-dom/client");
	container = document.createElement("div");
	document.body.append(container);
	root = createRoot(container);
});

afterEach(async () => {
	await act(async () => root.unmount());
	await teardown();
});

type Tool = Extract<Step, { kind: "tool" }>;
let at = 0;
const step = (title: string, toolKind: string, said: string, extra: Partial<Tool> = {}): Tool => ({
	kind: "tool",
	id: `s${++at}`,
	ts: at * 1000,
	toolCallId: `c${at}`,
	title,
	toolKind,
	status: "completed",
	said: { key: `${toolKind}:${said}`, one: said, many: `${said} ({n})`, doing: said },
	...extra,
});
const fetched = (url: string, title: string, took: number) =>
	step(`Fetch ${url}`, "fetch", "Read a page", { said: { key: "fetch", one: "Read a page", many: "Read {n} web pages", doing: "Reading" }, endedTs: at * 1000 + 1000 + took, sources: [{ url, title }] });

/** A turn as a 0.45 desk records it: a search, two pages read, two edits counted, a test run, and a failure. */
function recorded(): Step[] {
	at = 0;
	return [
		// Hotline's web_search, which only lists what it found (Claude Code's reads it: opened-sources.test.ts).
		step("web_search: release blockers", "search", "Searched the web", {
			endedTs: 1400,
			sources: [
				{ url: "https://nextjs.org/blog/next-15-4", title: "Next.js 15.4", found: true },
				{ url: "https://www.github.com/arc-ui/web/issues", title: "Issues", found: true },
				{ url: "https://vercel.com/changelog", found: true },
			],
		}),
		fetched("https://nextjs.org/blog/next-15-4", "Next.js 15.4: Turbopack builds are stable", 1200),
		fetched("https://stackoverflow.com/questions/1/safari-18", "Safari 18 file input upload fails silently", 1800),
		step("Edit src/upload/Uploader.tsx", "edit", "Edited Uploader.tsx", { said: { key: "edit", one: "Edited a file", many: "Edited {n} files", doing: "Editing" }, files: [{ path: "src/upload/Uploader.tsx", created: false, added: 18, removed: 4 }] }),
		step("Edit src/upload/safari.ts", "edit", "Edited safari.ts", { said: { key: "edit", one: "Edited a file", many: "Edited {n} files", doing: "Editing" }, files: [{ path: "src/upload/safari.ts", created: true, added: 31, removed: 0 }] }),
		step("cargo test -p api", "execute", "Ran cargo test", { output: [{ type: "text", text: "test result: ok. 212 passed; 0 failed" }], endedTs: 30_000 }),
		step("psql -c 'select 1'", "execute", "Query pending migrations", { status: "failed", output: [{ type: "text", text: "psql: error: timeout expired" }], endedTs: 40_000 }),
	];
}

/** The same turn as George's 0.44 desk writes it: no ends, no sources, no line counts. */
function before045(): Step[] {
	return recorded().map((one) => {
		if (one.kind !== "tool") return one;
		const { endedTs: _end, sources: _sources, ...rest } = one;
		return rest.files === undefined ? rest : { ...rest, files: rest.files.map(({ path, created }) => ({ path, created })) };
	});
}

describe("a turn's work in words and counts", () => {
	test("the summary counts steps, distinct pages opened, files and failures", async () => {
		const { summaryOf } = await import("../src/turnFacts");
		// Two pages opened; what the search listed and the turn never opened is not counted.
		expect(summaryOf(recorded())).toEqual({ steps: 7, sources: 2, files: 2, failed: 1 });
	});

	test("each line's fact is one the steps recorded: results, lines in and out, tests passed, a time, a timeout", async () => {
		const { glance } = await import("../src/glance");
		const { factOf } = await import("../src/turnFacts");
		const lines = glance(recorded(), false);
		expect(lines.map((line) => [line.text, factOf(line.steps, line.live)?.text])).toEqual([
			["Searched the web", "3 results"],
			["Read 2 web pages", "3.0s"],
			["Edited 2 files", "+49 −4"],
			["Ran cargo test", "212 passed"],
			["Query pending migrations", "timeout"],
		]);
		expect(factOf(lines[4]!.steps, false)?.tone).toBe("danger");
		expect(factOf(lines[0]!.steps, true)).toEqual({ text: "now", tone: "live" });
	});

	test("a turn from a 0.44 desk keeps its words and drops the facts it never recorded", async () => {
		const { glance } = await import("../src/glance");
		const { factOf, filesOf, sourcesOf, summaryOf } = await import("../src/turnFacts");
		const old = before045();
		// The pages its fetches name in their titles are still its sources, without titles; its search results are not known.
		expect(sourcesOf(old).map((one) => [one.site, one.title])).toEqual([
			["nextjs.org", undefined],
			["stackoverflow.com", undefined],
		]);
		expect(filesOf(old)).toEqual([
			{ path: "src/upload/Uploader.tsx", created: false },
			{ path: "src/upload/safari.ts", created: true },
		]);
		expect(summaryOf(old)).toEqual({ steps: 7, sources: 2, files: 2, failed: 1 });
		const facts = glance(old, false).map((line) => factOf(line.steps, false)?.text ?? null);
		expect(facts).toEqual([null, null, null, "212 passed", "timeout"]);
	});
});

describe("the pane's sections, built from a recorded turn", () => {
	test("Sources as cards with the page's title, Files changed with their lines, then Steps", async () => {
		const { Trail } = await import("../src/components/transcript/Trail");
		await act(async () => root.render(<Trail items={recorded()} settled />));
		// Each section's name on a rule, its count at the rule's end.
		const headings = [...container.querySelectorAll(".spine-rule")].map((one) => [one.querySelector(".spine-rule-title")?.textContent, one.querySelector(".spine-rule-count")?.textContent]);
		expect(headings).toEqual([
			["Sources", "2"],
			["Files changed", "2"],
			["Steps", "7"],
		]);
		const cards = [...container.querySelectorAll<HTMLAnchorElement>("a.source-card")];
		// The pages opened, not github.com and vercel.com, which the search only listed.
		expect(cards.map((card) => card.querySelector(".source-site")?.textContent)).toEqual(["nextjs.org", "stackoverflow.com"]);
		// A page's own title over the one its listing gave.
		expect(cards[0]!.querySelector(".source-title")?.textContent).toBe("Next.js 15.4: Turbopack builds are stable");
		const files = [...container.querySelectorAll(".file-row")].map((row) => row.textContent);
		expect(files).toEqual(["src/upload/Uploader.tsx+18 −4", "src/upload/safari.ts+31 −0"]);
	});

	test("a failed line opens to its command on a line and its error in full", async () => {
		const { Trail } = await import("../src/components/transcript/Trail");
		await act(async () => root.render(<Trail items={recorded()} settled />));
		const failed = container.querySelector<HTMLButtonElement>('.trail-step[data-status="failed"] .trail-head')!;
		expect(failed.querySelector(".trail-fact")?.textContent).toBe("timeout");
		await act(async () => failed.click());
		const labels = [...container.querySelectorAll('.trail-step[data-status="failed"] .trail-label')].map((one) => one.textContent);
		expect(labels).toEqual(["Error"]);
		expect(container.querySelector('.trail-step[data-status="failed"] .trail-cmd')?.textContent).toBe("psql -c 'select 1'");
		// An error is shown whole, never folded away.
		const error = container.querySelector('.trail-step[data-status="failed"] .trail-out')!;
		expect(error.textContent).toContain("timeout expired");
		expect(error.hasAttribute("data-clipped")).toBe(false);
	});

	test("from a 0.44 desk: no titles, no line counts, no empty sections", async () => {
		const { Trail } = await import("../src/components/transcript/Trail");
		at = 0;
		const old = before045().filter((one) => one.kind === "tool" && one.toolKind === "execute");
		await act(async () => root.render(<Trail items={old} settled />));
		expect([...container.querySelectorAll(".spine-rule")].map((one) => one.textContent)).toEqual(["Steps2"]);
	});
});

describe("the status pill while a teammate works (epic-42, owner 2026-12-09)", () => {
	async function row(work: { activity: Activity; open?: boolean; sleeping?: boolean }, onToggle: () => void = () => {}) {
		const { StatusPill } = await import("../src/components/StatusPill");
		await act(async () => root.render(<StatusPill sleeping={false} open={false} onToggle={onToggle} {...work} />));
		return container.querySelector<HTMLButtonElement>(".status-pill > button.status-pill-key")!;
	}

	test("the teammate's own words beside the mark, and no step count, chevron or word of the desk's", async () => {
		const button = await row({ activity: { phase: "read", word: "Reading the lease" } });
		expect(button.querySelector(".glyph")).not.toBeNull();
		expect(button.querySelector(".status-pill-word")?.textContent).toBe("Reading the lease");
		expect(button.textContent).toBe("Reading the lease");
		expect(button.querySelector(".status-pill-chevron")).toBeNull();
		expect(button.title).toBe("Show the path");
	});

	test("the desk's stock words are not drawn: the mark alone, named by them for a screen reader; the teammate's own words are words", async () => {
		for (const word of ["Getting started", "Thinking", "Working on it"]) {
			const button = await row({ activity: { phase: "thinking", word } });
			expect(button.querySelector(".glyph")).not.toBeNull();
			expect(button.textContent).toBe("");
			expect(button.getAttribute("aria-label")).toBe(word);
			expect(button.hasAttribute("data-bare")).toBe(true);
		}
		const own = await row({ activity: { phase: "thinking", word: "Thinking it through" } });
		expect(own.textContent).toBe("Thinking it through");
		expect(own.hasAttribute("data-bare")).toBe(false);
		const helpers = await row({ activity: { phase: "rest", word: "2 helpers working" } });
		expect(helpers.textContent).toBe("2 helpers working");
	});

	test("the pill adds no words of its own: a mark handed none, as it hangs up, is the mark alone, with its name for a screen reader", async () => {
		const button = await row({ activity: { phase: "execute", word: "" } });
		expect(button.querySelector(".glyph")).not.toBeNull();
		expect(button.querySelector(".status-pill-word")).toBeNull();
		expect(button.textContent).toBe("");
		expect(button.getAttribute("aria-label")).toBe("Show the path");
	});

	test("new words replace the old in place, and the mark stays where it is", async () => {
		const first = await row({ activity: { phase: "search", word: "Finding plumbers near you" } });
		const mark = first.querySelector(".glyph");
		const next = await row({ activity: { phase: "edit", word: "Filling out form T-128" } });
		expect(next.querySelector(".glyph")).toBe(mark);
		expect(next.querySelector(".status-pill-word")?.textContent).toBe("Filling out form T-128");
	});

	test("pressed, it opens the running turn's path, and reads as open while the pane shows it", async () => {
		const pressed: number[] = [];
		const button = await row({ activity: { phase: "talking", word: "Asking Huck for the numbers" } }, () => pressed.push(1));
		await act(async () => button.click());
		expect(pressed).toEqual([1]);
		const open = await row({ activity: { phase: "talking", word: "Asking Huck for the numbers" }, open: true });
		expect(open.getAttribute("aria-expanded")).toBe("true");
		expect(open.title).toBe("Hide the path");
	});

	test("Needs you stays the desk's own: amber, with what waits, and its chevron", async () => {
		const button = await row({ activity: { phase: "blocked", word: "Needs you · Allow rm -rf build" } });
		expect(container.querySelector(".status-pill")!.hasAttribute("data-blocked")).toBe(true);
		expect(button.querySelector(".status-pill-word")?.textContent).toBe("Needs you · Allow rm -rf build");
		expect(button.querySelector(".status-pill-chevron")).not.toBeNull();
		expect(button.title).toBe("Show the steps");
	});

	test("helpers at work: the mark rests and the words step back; going to sleep, it fades and takes no press", async () => {
		await row({ activity: { phase: "rest", word: "1 helper working" } });
		expect(container.querySelector(".status-pill")!.hasAttribute("data-resting")).toBe(true);
		await row({ activity: { phase: "rest", word: "" }, sleeping: true });
		expect(container.querySelector(".status-pill")!.hasAttribute("data-sleeping")).toBe(true);
	});

	test("the conversation's pill has no Stop: Stop stays in the message box", async () => {
		await row({ activity: { phase: "thinking", word: "Thinking" } });
		expect(container.querySelector(".status-pill-stop")).toBeNull();
		const { Composer } = await import("../src/components/Composer");
		await act(async () => root.render(<Composer personaId="ada" name="Ada" state="thinking" replyQuote={null} onSend={() => {}} onCancel={() => {}} onClearReply={() => {}} />));
		const composer = container.querySelector(".composer")!;
		expect(composer.querySelector('[aria-label="Interrupt"]')).not.toBeNull();
		// One row: the plus, the words, Stop and the voice keys; the mark is not in the box.
		expect(composer.querySelector(".glyph")).toBeNull();
		expect(composer.hasAttribute("data-rows")).toBe(false);
	});

	test("Stop in the message box is a fuller square: 10px, its corners 2px round", async () => {
		const { Composer } = await import("../src/components/Composer");
		await act(async () => root.render(<Composer personaId="ada" name="Ada" state="thinking" replyQuote={null} onSend={() => {}} onCancel={() => {}} onClearReply={() => {}} />));
		const square = container.querySelector('.composer [aria-label="Interrupt"] svg rect')!;
		expect(container.querySelector('.composer [aria-label="Interrupt"] svg')?.getAttribute("width")).toBe("16");
		expect([square.getAttribute("width"), square.getAttribute("height"), square.getAttribute("rx")]).toEqual(["10", "10", "2"]);
	});

	describe("its row over the message box", () => {
		const thinking = { activity: { phase: "thinking", word: "Thinking" } as Activity, sleeping: false, open: false, onToggle() {} };
		async function rowOf(status: typeof thinking | undefined) {
			const { StatusRow } = await import("../src/components/StatusPill");
			await act(async () => root.render(<StatusRow status={status} />));
			return container.querySelector<HTMLElement>(".status-row")!;
		}
		const wait = (ms: number) => act(async () => new Promise((resolve) => setTimeout(resolve, ms)));

		test("idle, it holds no room: the row is closed and empty", async () => {
			const row = await rowOf(undefined);
			expect(row.hasAttribute("data-open")).toBe(false);
			expect(row.querySelector(".status-pill")).toBeNull();
		});

		test("it opens as work starts and stays open through new words, a handoff and a moment's gap; it closes only once truly idle", async () => {
			const { ROW_CLOSE_MS } = await import("../src/components/StatusPill");
			expect((await rowOf(undefined)).hasAttribute("data-open")).toBe(false);
			expect((await rowOf(thinking)).hasAttribute("data-open")).toBe(true);
			expect((await rowOf({ ...thinking, activity: { phase: "read", word: "Reading the lease" } })).hasAttribute("data-open")).toBe(true);
			expect((await rowOf({ ...thinking, activity: { phase: "rest", word: "1 helper working" } })).hasAttribute("data-open")).toBe(true);
			// A gap between one state and the next, shorter than the close: the row never shuts.
			expect((await rowOf(undefined)).hasAttribute("data-open")).toBe(true);
			await wait(ROW_CLOSE_MS / 2);
			expect((await rowOf({ ...thinking, activity: { phase: "blocked", word: "Needs you" } })).hasAttribute("data-open")).toBe(true);
			await wait(ROW_CLOSE_MS + 50);
			expect(container.querySelector(".status-row")!.hasAttribute("data-open")).toBe(true);
			// Idle for good: it closes after the wait, and the pill is gone at once.
			const idle = await rowOf(undefined);
			expect(idle.querySelector(".status-pill")).toBeNull();
			expect(idle.hasAttribute("data-open")).toBe(true);
			await wait(ROW_CLOSE_MS + 50);
			expect(container.querySelector(".status-row")!.hasAttribute("data-open")).toBe(false);
		});
	});
});
