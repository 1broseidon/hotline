import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import type { Window } from "happy-dom";
import type { Root } from "react-dom/client";
import { installDom } from "./dom";

// A markdown file opened in the viewer is never cut: a table wider than the
// reading column scrolls across in its own box, which the keyboard can reach,
// and a heading with a word longer than the column wraps. What only a layout
// engine can show (the box really scrolling, the heading really wrapping) was
// checked in Chromium and WebKit against the real viewer; here, the parts
// that make it so.

class NoResize {
	observe() {}
	unobserve() {}
	disconnect() {}
}

let act: typeof import("react").act;
let MarkdownDocument: typeof import("../src/components/Markdown").MarkdownDocument;
let Markdown: typeof import("../src/components/Markdown").Markdown;
let OpenFull: typeof import("../src/components/Sheet").OpenFull;
let dom: Window;
let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;

beforeEach(async () => {
	({ dom, teardown } = installDom({ ResizeObserver: NoResize, matchMedia: () => ({ matches: false }) }));
	act = (await import("react")).act;
	({ MarkdownDocument, Markdown } = await import("../src/components/Markdown"));
	({ OpenFull } = await import("../src/components/Sheet"));
	container = document.createElement("div");
	document.body.append(container);
	root = (await import("react-dom/client")).createRoot(container);
});

afterEach(async () => {
	await act(async () => root.unmount());
	await teardown();
});

/** Every box 900 wide in a column of 500, as the reviewer shortlist's seven columns are in the viewer's reading column. */
function tooWide() {
	const proto = dom.HTMLElement.prototype as unknown as HTMLElement;
	const was = { scroll: Object.getOwnPropertyDescriptor(proto, "scrollWidth"), client: Object.getOwnPropertyDescriptor(proto, "clientWidth") };
	Object.defineProperty(proto, "scrollWidth", { configurable: true, get: () => 900 });
	Object.defineProperty(proto, "clientWidth", { configurable: true, get: () => 500 });
	return () => {
		if (was.scroll) Object.defineProperty(proto, "scrollWidth", was.scroll);
		else delete (proto as { scrollWidth?: number }).scrollWidth;
		if (was.client) Object.defineProperty(proto, "clientWidth", was.client);
		else delete (proto as { clientWidth?: number }).clientWidth;
	};
}

const SHORTLIST = [
	"| # | Reviewer | Outlet | Audience | Why they fit | Contact route | Status |",
	"|---|---|---|---|---|---|---|",
	"| 1 | Simon Willison | simonwillison.net | Developers who run local models | Writes about personal assistants | Email from the blog | Not contacted |",
].join("\n");

/** The rules a stylesheet gives a selector, as written. */
function rulesFor(file: string, selector: RegExp): string[] {
	const css = readFileSync(new URL(`../src/${file}`, import.meta.url), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
	return [...css.matchAll(/([^{}]+)\{([^}]*)\}/g)].filter(([, head]) => head!.split(",").some((one) => selector.test(one.trim()))).map(([, , body]) => body!);
}

describe("a markdown document is never cut", () => {
	test("a table scrolls across in its own box, which takes the keyboard's focus and is named for a screen reader", async () => {
		await act(async () => root.render(<MarkdownDocument text={`## Shortlist\n\n${SHORTLIST}`} />));
		const box = container.querySelector<HTMLElement>("article.md-doc .sheet > .md-table");
		expect(box).not.toBeNull();
		expect(box!.querySelector("table")).not.toBeNull();
		expect(box!.tabIndex).toBe(0);
		expect(box!.tagName).toBe("SECTION");
		expect(box!.getAttribute("aria-label")).toBe("Table");
		// The box is the one that scrolls across; nothing on its sheet is cut or opens.
		expect(rulesFor("inline-objects.css", /^\.md-table$/).some((body) => /overflow-x:\s*auto/.test(body))).toBe(true);
		expect(container.querySelector(".sheet")?.hasAttribute("data-cut")).toBe(false);
		expect(container.querySelector(".sheet-cut")).toBeNull();
	});

	test("a table wider than the column says which edges it goes on past, and the stylesheet fades each", async () => {
		const restore = tooWide();
		try {
			await act(async () => root.render(<MarkdownDocument text={SHORTLIST} />));
			const box = container.querySelector<HTMLElement>(".md-doc .md-table")!;
			expect(box.dataset["more"]).toBe("after");
			box.scrollLeft = 200;
			await act(async () => box.dispatchEvent(new dom.Event("scroll") as unknown as Event));
			expect(box.dataset["more"]).toBe("before after");
			box.scrollLeft = 400;
			await act(async () => box.dispatchEvent(new dom.Event("scroll") as unknown as Event));
			expect(box.dataset["more"]).toBe("before");
		} finally {
			restore();
		}
		for (const more of ["after", "before", "before after"]) {
			const selector = new RegExp(`^\\.md-doc \\.md-table\\[data-more="${more}"\\]$`);
			expect({ more, fades: rulesFor("inline-objects.css", selector).some((body) => /mask-image:\s*linear-gradient/.test(body)) }).toEqual({ more, fades: true });
		}
	});

	test("a table that fits says nothing goes on past it", async () => {
		await act(async () => root.render(<MarkdownDocument text={"| A | B |\n|---|---|\n| 1 | 2 |"} />));
		expect(container.querySelector<HTMLElement>(".md-doc .md-table")!.hasAttribute("data-more")).toBe(false);
	});

	test("a heading with a word longer than the column wraps rather than run past its edge", async () => {
		const long = "reviewer_outreach_plan_for_the_051_launch_final_final_really_final_v3_with_the_budget_split.md";
		await act(async () => root.render(<MarkdownDocument text={`# Saved as ${long}\n\n## ${long}`} />));
		expect(container.querySelector(".md-doc h1")?.textContent).toBe(`Saved as ${long}`);
		const wraps = rulesFor("index.css", /^\.md-doc$/).some((body) => /overflow-wrap:\s*(break-word|anywhere)/.test(body));
		expect(wraps).toBe(true);
		// Nothing gives a document's heading an ellipsis or hides what overflows it.
		const headings = rulesFor("index.css", /^\.md-doc h[1-6]$/).join("\n");
		expect(headings).not.toMatch(/text-overflow|white-space:\s*nowrap|overflow:\s*hidden/);
	});

	test("in a bubble a table is unchanged: no box of its own to focus, and wider than the bubble it is still cut", async () => {
		const restore = tooWide();
		try {
			await act(async () =>
				root.render(
					<OpenFull.Provider value={() => {}}>
						<div className="speech said-them">
							<Markdown text={SHORTLIST} />
						</div>
					</OpenFull.Provider>,
				),
			);
		} finally {
			restore();
		}
		const box = container.querySelector<HTMLElement>(".speech .md-table")!;
		expect(box.hasAttribute("tabindex")).toBe(false);
		expect(box.hasAttribute("role")).toBe(false);
		expect(box.hasAttribute("data-more")).toBe(false);
		expect(container.querySelector(".sheet")?.getAttribute("data-cut")).toContain("wide");
	});
});

describe("a CSV file is never cut either", () => {
	test("its table scrolls across in the same box as a Markdown table's", async () => {
		const { wire } = await import("../src/wire");
		const { SentPreview } = await import("../src/components/SentPreview");
		const csv = "Name,Outlet,Audience,Why,Route,Status\nSimon,blog,devs,writes,email,new\n";
		const was = wire.command;
		(wire as { command: unknown }).command = async () => ({ name: "list.csv", mimeType: "text/csv", size: csv.length, offset: 0, data: Buffer.from(csv).toString("base64") });
		try {
			await act(async () =>
				root.render(<SentPreview sent={{ personaId: "ada", eventId: "list", index: 0, file: { kind: "file", name: "list.csv", path: "/files/list.csv", mimeType: "text/csv", size: csv.length } }} actions={null} onClose={() => {}} />),
			);
			await act(async () => new Promise((resolve) => setTimeout(resolve, 0)));
		} finally {
			(wire as { command: unknown }).command = was;
		}
		const box = document.querySelector<HTMLElement>('[role="dialog"] article.md-doc > .md-table');
		expect(box).not.toBeNull();
		expect(box!.tabIndex).toBe(0);
		expect(box!.tagName).toBe("SECTION");
	});
});
