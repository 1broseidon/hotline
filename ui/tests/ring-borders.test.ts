import { expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";

/**
 * A ring round a filled, rounded control is a border, never an inset box
 * shadow. WebKit snaps a box's border and its fill to the screen's pixels
 * together; a shadow is drawn apart from them, and on a 1x screen a ring a
 * half pixel wide (1.5px) came out a pixel thicker on one side, the fill
 * showing past it on the other (owner, 2026-12-11: "you've done this many
 * times"). At 2x none of it shows, which is how it kept shipping. With the
 * ring a border, its width is given back out of the padding so the words
 * stand where they did, and a state (hover, focus, checked) changes only its
 * colour, so nothing changes size.
 */

type Rule = { file: string; selector: string; decls: Map<string, string>; layers: string[] };

const SRC = new URL("../src/", import.meta.url);

/** Every style rule in the window's CSS, with the at-rules it sits in. */
function rules(): Rule[] {
	const out: Rule[] = [];
	for (const file of readdirSync(SRC).filter((name) => name.endsWith(".css"))) {
		const css = readFileSync(new URL(file, SRC), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
		const stack: string[] = [];
		let at = 0;
		let head = "";
		while (at < css.length) {
			const ch = css[at];
			if (ch === "{") {
				const header = head.trim();
				head = "";
				if (header.startsWith("@")) {
					stack.push(header);
					at++;
					continue;
				}
				// A style rule: its declarations run to the matching brace (no nesting in this CSS).
				const end = css.indexOf("}", at);
				const decls = new Map<string, string>();
				for (const part of css.slice(at + 1, end).split(";")) {
					const colon = part.indexOf(":");
					if (colon > 0) decls.set(part.slice(0, colon).trim(), part.slice(colon + 1).trim().replace(/\s+/g, " "));
				}
				out.push({ file, selector: header.replace(/\s+/g, " "), decls, layers: [...stack] });
				at = end + 1;
				continue;
			}
			if (ch === "}") {
				stack.pop();
				head = "";
			} else if (ch === ";") {
				head = "";
			} else {
				head += ch;
			}
			at++;
		}
	}
	return out;
}

/** An inset ring: `inset 0 0 0 <width> <colour>`, with a width that is not zero. */
const INSET_RING = /(?:^|,)\s*inset\s+0(?:px)?\s+0(?:px)?\s+0(?:px)?\s+(?!0(?:px)?\s)(var\([^)]*\)|calc\((?:[^()]|\([^()]*\))*\)|[\d.]+px)\s/;
/** A state the pointer or the keyboard puts a control in, which is not how it rests. */
const STATE = /:(?:hover|focus|focus-visible|focus-within|active)\b/;
const fills = (rule: Rule) => [rule.decls.get("background"), rule.decls.get("background-color")].some((value) => value !== undefined && !/^(?:none|transparent)$/.test(value));
const resting = (rule: Rule) => rule.selector.split(",").some((one) => !STATE.test(one));

/**
 * Rings that stay shadows, each for a reason a border cannot meet. A new one
 * belongs here only with its reason; otherwise draw the ring as a border.
 */
const KEPT: Record<string, string> = {
	// Its width is its content's (fit-content) and its padding lives on its children, so a border would widen it.
	".status-pill": "content-sized, padding on its children",
	// Rows fill it edge to edge and their hover fill covers the shadow at the sides; a border would inset every row.
	".nt-folds": "rows fill it edge to edge",
	// Teammate.tsx sizes it to its scrollHeight, which leaves a border out: a border would clip its last line.
	".profile-goal, .profile-goal:hover, .profile-goal:focus": "sized by script from scrollHeight",
	// Not a ring: 32px of inset shadow is the pressed fill, laid over the key's own.
	'.call-strip .call-button[aria-pressed="true"]': "a fill, not a ring",
};

test("a resting ring on a filled control is a border, never an inset shadow", () => {
	const found = rules()
		.filter((rule) => rule.layers.some((layer) => /^@layer\s+components\b/.test(layer)))
		.filter((rule) => INSET_RING.test(rule.decls.get("box-shadow") ?? "") && fills(rule) && resting(rule))
		.map((rule) => rule.selector)
		.filter((selector) => !(selector in KEPT));
	expect(found).toEqual([]);
});

test("every ring kept as a shadow is still there, so the list says what the CSS does", () => {
	const selectors = new Set(rules().map((rule) => rule.selector));
	expect(Object.keys(KEPT).filter((selector) => !selectors.has(selector))).toEqual([]);
});

test("no ring is a fraction of a pixel wide, which a 1x screen draws on one side only", () => {
	// 1.5px, 0.5px, 3.5px: a border floors to the pixel; a shadow does not, so its width is a whole
	// pixel at 1x (calc(2px - var(--hairline)) is 1 there and 1.5 at 2x) or the hairline itself.
	const found = rules()
		.filter((rule) => /(?:^|,)\s*(?:inset\s+)?0(?:px)?\s+0(?:px)?\s+0(?:px)?\s+\d*\.\d+px/.test(rule.decls.get("box-shadow") ?? ""))
		.map((rule) => `${rule.file}: ${rule.selector}`);
	expect(found).toEqual([]);
});

test("a ring that is a border takes its width back out of the padding, so the words do not move", () => {
	const css = readFileSync(new URL("index.css", SRC), "utf8");
	const field = css.match(/\n\t\.field \{([^}]*)\}/)?.[1] ?? "";
	expect(field).toMatch(/border: var\(--hairline\) solid var\(--line\)/);
	expect(field).toMatch(/padding: calc\(5px - var\(--hairline\)\) calc\(8px - var\(--hairline\)\)/);
	const focus = css.match(/\n\t\.field:focus \{([^}]*)\}/)?.[1] ?? "";
	expect(focus).not.toMatch(/box-shadow/);
	expect(focus).toMatch(/border-color/);
});
