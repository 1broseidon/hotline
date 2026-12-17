/**
 * The two objects a teammate hands over in a reply besides a table, code and
 * a diagram, each as a fenced block so every agent can write one with no new
 * tool, and a window that does not know them shows the words as code:
 *
 * - ```draft: text the person will copy out and send or paste, such as an
 *   email, a message, a post or notes. `Name: value` lines at its top, then a
 *   blank line, then the body in markdown (DraftSheet.tsx).
 * - ```card: an object read at a glance, as JSON: a label and a detail for
 *   its head and blocks in order (CardSheet.tsx). The teammate picks and
 *   fills the blocks; the window draws them, so a card always looks like
 *   Hotline and a teammate cannot draw its own interface.
 *
 * Both are read here, as plain data, with nothing drawn: what does not fit
 * the shape is left out or, for a card, refused whole, and the block is then
 * shown as the code it was written as.
 */

/** A fence's language for each, as a teammate writes it. */
export const DRAFT = "draft";
export const CARD = "card";

/* ---------------------------------------------------------------- draft */

export type DraftField = { name: string; value: string };

export type Draft = {
	/** What it is, from `Kind:` (Email, Release notes, Message); not a field. */
	kind: string | undefined;
	/** The other header lines, in the order written: To, Subject, and any other name. */
	fields: DraftField[];
	/** The body as markdown, each line break kept as one. */
	body: string;
	/** The body as plain text, which Copy takes: marks removed, lines as written, a blank line between paragraphs. */
	plain: string;
	words: number;
	paragraphs: number;
	/** About how many lines of words the body takes at the draft's measure; the gap between paragraphs is not one. */
	lines: number;
};

/** A header line: a name of at most three words, a colon, a value. */
const HEADER = /^([A-Za-z][A-Za-z0-9-]*(?: [A-Za-z0-9-]+){0,2}):[ \t]+(\S.*)$/;

/** More fields than this and the lines were not a header but the body's first words. */
export const MOST_FIELDS = 4;

/** Characters a line of the body holds at its measure (72ch at reading size). */
const LINE_CHARS = 84;

/**
 * Past this many lines a draft folds in the bubble and opens whole. An email
 * of a few paragraphs reads whole in the bubble; release notes do not.
 */
export const FOLD_LINES = 16;

/** A draft from its fence's text: header lines, if a blank line closes them, then the body. */
export function parseDraft(source: string): Draft {
	const lines = source.replace(/\r\n?/g, "\n").split("\n");
	while (lines.length > 0 && lines[0]!.trim() === "") lines.shift();
	const gap = lines.findIndex((line) => line.trim() === "");
	const head = gap > 0 ? lines.slice(0, gap) : [];
	const named = head.map((line) => HEADER.exec(line.trim()));
	let kind: string | undefined;
	let fields: DraftField[] = [];
	let rest = lines;
	if (head.length > 0 && named.every((match) => match !== null)) {
		for (const match of named) {
			const name = match![1]!;
			const value = match![2]!.trim();
			if (name.toLowerCase() === "kind" && kind === undefined) kind = value;
			else fields.push({ name, value });
		}
		if (fields.length <= MOST_FIELDS) rest = lines.slice(gap + 1);
		else {
			kind = undefined;
			fields = [];
		}
	}
	const body = rest.join("\n").trim();
	const plain = plainText(body);
	const blocks = plain === "" ? [] : plain.split(/\n\n+/);
	const headings = body === "" ? 0 : body.split(/\n\s*\n/).filter((block) => /^#{1,6}\s/.test(block.trim()) && !block.trim().includes("\n")).length;
	return {
		kind,
		fields,
		body: withBreaks(body),
		plain,
		words: plain.split(/\s+/).filter((word) => /[\p{L}\p{N}]/u.test(word)).length,
		paragraphs: Math.max(0, blocks.length - headings),
		lines: plain.split("\n").reduce((sum, line) => sum + Math.ceil([...line].length / LINE_CHARS), 0),
	};
}

const LIST_ITEM = /^\s*(?:[-*+]|\d+[.)])\s/;
const HEADING = /^\s*#{1,6}\s/;

/**
 * The body with each line break a break: in a draft, "Best,\nGeorge" is two
 * lines, as it was written and as it will be sent. A list item and a heading
 * keep markdown's own lines.
 */
function withBreaks(body: string): string {
	const lines = body.split("\n");
	return lines
		.map((line, index) => {
			const next = lines[index + 1];
			if (next === undefined || line.trim() === "" || next.trim() === "") return line;
			if (HEADING.test(line) || LIST_ITEM.test(next) || HEADING.test(next)) return line;
			return line.endsWith("  ") || line.endsWith("\\") ? line : `${line.trimEnd()}  `;
		})
		.join("\n");
}

/**
 * Markdown as the plain text a person pastes into an email: headings and
 * emphasis lose their marks, a link is its words and its address, a list
 * item starts with "- " (a numbered one keeps its number), lines stay as
 * written and paragraphs are a blank line apart.
 */
export function plainText(markdown: string): string {
	const out: string[] = [];
	for (const raw of markdown.replace(/\r\n?/g, "\n").split("\n")) {
		const line = raw.replace(/[ \t]+$/, "").replace(/\\$/, "");
		if (line.trim() === "") {
			if (out.length > 0 && out.at(-1) !== "") out.push("");
			continue;
		}
		if (/^\s*(```|~~~)/.test(line)) continue;
		const indent = /^\s*/.exec(line)![0];
		let words = line.slice(indent.length);
		let lead = "";
		const bullet = /^[-*+]\s+(?:\[[ xX]\]\s+)?/.exec(words);
		const number = /^(\d+[.)])\s+/.exec(words);
		if (bullet !== null) {
			lead = "- ";
			words = words.slice(bullet[0].length);
		} else if (number !== null) {
			lead = `${number[1]} `;
			words = words.slice(number[0].length);
		} else {
			words = words.replace(/^#{1,6}\s+/, "").replace(/^>\s?/, "");
		}
		out.push(`${lead === "" ? "" : indent.replace(/\t/g, "  ")}${lead}${inlinePlain(words)}`);
	}
	while (out.at(-1) === "") out.pop();
	return out.join("\n");
}

/** One line's inline marks removed. */
function inlinePlain(text: string): string {
	return text
		.replace(/!\[([^\]]*)\]\([^)]*\)/g, "$1")
		.replace(/\[([^\]]+)\]\(([^)\s]+)(?:\s+"[^"]*")?\)/g, (_, words: string, href: string) => (words === href || `mailto:${words}` === href ? words : `${words} (${href})`))
		.replace(/<((?:https?|mailto):[^>\s]+)>/g, "$1")
		.replace(/`([^`]+)`/g, "$1")
		.replace(/(\*\*|__)(?=\S)(.+?)(?<=\S)\1/g, "$2")
		.replace(/~~(?=\S)(.+?)(?<=\S)~~/g, "$1")
		.replace(/(^|[^\p{L}\p{N}*_])([*_])(?=\S)(.+?)(?<=\S)\2(?![\p{L}\p{N}])/gu, "$1$3")
		.replace(/\\([\\`*_{}[\]()#+\-.!>~|])/g, "$1");
}

/* ----------------------------------------------------------------- card */

type Tone = "up" | "warn";
export type Figure = { value: string; unit?: string | undefined; label: string; change?: string | undefined; tone?: Tone | undefined };
type Row = { title: string; note?: string | undefined; value?: string | undefined };
type Column = { name: string; value: string; unit?: string | undefined; lines: string[]; pick: boolean };

export type CardBlock =
	| { type: "title"; text: string }
	| { type: "badge"; text: string; sub?: string | undefined; tone?: "up" | "warn" | undefined }
	| { type: "figure"; value: string; unit?: string | undefined; label?: string | undefined }
	| { type: "figures"; items: Figure[] }
	| { type: "text"; text: string }
	| { type: "progress"; value: number; left?: string | undefined; right?: string | undefined }
	| { type: "rows"; items: Row[] }
	| { type: "columns"; items: Column[] };

export type Card = { label: string | undefined; detail: string | undefined; blocks: CardBlock[] };

/** What a card may hold. Past any of these it is not drawn, and its source is shown. */
export const CARD_LIMITS = {
	/** Blocks in one card, counting those this window does not draw. */
	blocks: 12,
	figures: 4,
	rows: 8,
	columns: 3,
	/** Lines under one column. */
	lines: 8,
	/** A label, a value, a name, a unit, a caption. */
	short: 80,
	/** A title, a row, a column's line. */
	line: 140,
	/** A paragraph of text. */
	text: 480,
	/** The whole source. */
	source: 16_000,
} as const;

/** Refused: the card breaks a limit, and is shown as its source. */
class Refused extends Error {}

/**
 * A card from its fence's JSON, or null when it is not one this window can
 * draw: it does not parse, it breaks a limit, or nothing in it is drawable.
 * A block of a type this window does not know, or missing what its type
 * needs, is left out.
 */
export function parseCard(source: string): Card | null {
	if (source.length > CARD_LIMITS.source) return null;
	let data: unknown;
	try {
		data = JSON.parse(source);
	} catch {
		return null;
	}
	if (!isObject(data) || !Array.isArray(data["blocks"])) return null;
	try {
		const raw = data["blocks"];
		if (raw.length > CARD_LIMITS.blocks) throw new Refused();
		const blocks = raw.map(blockOf).filter((block): block is CardBlock => block !== null);
		if (blocks.length === 0) return null;
		return { label: text(data["label"], CARD_LIMITS.short), detail: text(data["detail"], CARD_LIMITS.short), blocks };
	} catch (error) {
		if (error instanceof Refused) return null;
		throw error;
	}
}

function blockOf(raw: unknown): CardBlock | null {
	if (!isObject(raw)) return null;
	const { short, line } = CARD_LIMITS;
	switch (raw["type"]) {
		case "title": {
			const words = text(raw["text"], line);
			return words === undefined ? null : { type: "title", text: words };
		}
		case "text": {
			const words = text(raw["text"], CARD_LIMITS.text);
			return words === undefined ? null : { type: "text", text: words };
		}
		case "badge": {
			const words = text(raw["text"], short);
			const tone = raw["tone"] === "up" || raw["tone"] === "warn" ? raw["tone"] : undefined;
			return words === undefined ? null : { type: "badge", text: words, sub: text(raw["sub"], short), tone };
		}
		case "figure": {
			const value = text(raw["value"], short);
			return value === undefined ? null : { type: "figure", value, unit: text(raw["unit"], short), label: text(raw["label"], short) };
		}
		case "figures": {
			const items = list(raw["items"], CARD_LIMITS.figures, (item): Figure | null => {
				const value = text(item["value"], short);
				const label = text(item["label"], short);
				if (value === undefined || label === undefined) return null;
				const tone = item["tone"] === "up" || item["tone"] === "warn" ? item["tone"] : undefined;
				return { value, unit: text(item["unit"], short), label, change: text(item["change"], short), tone };
			});
			return items.length === 0 ? null : { type: "figures", items };
		}
		case "progress": {
			const value = raw["value"];
			if (typeof value !== "number" || !Number.isFinite(value)) return null;
			return { type: "progress", value: Math.min(1, Math.max(0, value)), left: text(raw["left"], short), right: text(raw["right"], short) };
		}
		case "rows": {
			const items = list(raw["items"], CARD_LIMITS.rows, (item): Row | null => {
				const title = text(item["title"], line);
				return title === undefined ? null : { title, note: text(item["note"], short), value: text(item["value"], short) };
			});
			return items.length === 0 ? null : { type: "rows", items };
		}
		case "columns": {
			const items = list(raw["items"], CARD_LIMITS.columns, (item): Column | null => {
				const name = text(item["name"], short);
				const value = text(item["value"], short);
				if (name === undefined || value === undefined) return null;
				const lines = item["lines"] === undefined ? [] : item["lines"];
				if (!Array.isArray(lines)) return null;
				if (lines.length > CARD_LIMITS.lines) throw new Refused();
				return { name, value, unit: text(item["unit"], short), lines: lines.map((one) => text(one, line)).filter((one): one is string => one !== undefined), pick: item["pick"] === true };
			});
			return items.length === 0 ? null : { type: "columns", items };
		}
		default:
			return null;
	}
}

const isObject = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null && !Array.isArray(value);

/** A string, or a number as written; nothing for anything else or for an empty one. Too long refuses the card. */
function text(value: unknown, most: number): string | undefined {
	const words = typeof value === "string" ? value.trim() : typeof value === "number" && Number.isFinite(value) ? String(value) : undefined;
	if (words === undefined || words === "") return undefined;
	if ([...words].length > most) throw new Refused();
	return words;
}

/** A block's items: more than `most` refuses the card; an item missing what it needs is left out. */
function list<T>(value: unknown, most: number, item: (raw: Record<string, unknown>) => T | null): T[] {
	if (!Array.isArray(value)) return [];
	if (value.length > most) throw new Refused();
	return value.map((one) => (isObject(one) ? item(one) : null)).filter((one): one is T => one !== null);
}

/** A value and its unit as one string: "9 of 9", "$29 / mo". */
const withUnit = (value: string, unit: string | undefined) => (unit === undefined ? value : `${value} ${unit}`);

/** A column's line that says what the option lacks, written with a leading "~". */
export const lacks = (line: string) => line.startsWith("~");
export const lineWords = (line: string) => (lacks(line) ? line.slice(1).trim() : line);

/**
 * What Copy takes from a card: its figures, rows and columns as tab-separated
 * lines, which paste into a spreadsheet's cells; nothing when it has none.
 */
export function cardTable(card: Card): string | undefined {
	const parts: string[] = [];
	for (const block of card.blocks) {
		if (block.type === "figures") parts.push(block.items.map((one) => [one.label, withUnit(one.value, one.unit), one.change ?? ""].join("\t").trimEnd()).join("\n"));
		else if (block.type === "rows") parts.push(block.items.map((one) => [one.title, one.note ?? "", one.value ?? ""].join("\t").trimEnd()).join("\n"));
		else if (block.type === "columns") {
			const depth = Math.max(0, ...block.items.map((one) => one.lines.length));
			const lines = [block.items.map((one) => one.name), block.items.map((one) => withUnit(one.value, one.unit))];
			for (let at = 0; at < depth; at++) lines.push(block.items.map((one) => (one.lines[at] === undefined ? "" : lineWords(one.lines[at]!))));
			parts.push(lines.map((cells) => cells.join("\t")).join("\n"));
		}
	}
	return parts.length === 0 ? undefined : parts.join("\n\n");
}
