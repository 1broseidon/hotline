import type { Attachment, TranscriptEvent } from "./generated/contract";
import { isReactionLine } from "./transcriptFolds";

/*
 * The files and links in a conversation, for the menu's Files and links page:
 * the phone's chat-files.ts (hotline-mobile sharedIn), read off what this
 * window holds of the conversation's tape.
 */

/** A file sent in the conversation, by either side, with where in it to find it. */
export type SharedFile = {
	eventId: string;
	/** Its place among its message's files, as `file.read` names it. */
	index: number;
	ts: number;
	from: "me" | "them";
	file: Attachment;
};

/** A link said in the conversation, once, as it was last said. */
export type SharedLink = {
	eventId: string;
	ts: number;
	from: "me" | "them";
	url: string;
	/** What the link was written as: its words, or its site when it was bare. */
	text: string;
	host: string;
};

/** A link's site as people say it: no `www.`. */
export function hostOf(url: string): string {
	try {
		return new URL(url).hostname.replace(/^www\./, "");
	} catch {
		return url;
	}
}

/**
 * The files and links in the conversation, newest first, read off what is
 * written: a line still being sent has no id yet, and a reaction is no
 * message. A link said again counts once, at its newest. Nothing here asks
 * the desk, so it goes as far back as the window has the conversation.
 */
export function sharedIn(events: readonly TranscriptEvent[]): { files: SharedFile[]; links: SharedLink[] } {
	const files: SharedFile[] = [];
	const links = new Map<string, SharedLink>();
	for (const event of events) {
		if (event.kind !== "user" && event.kind !== "agent") continue;
		if (event.id.startsWith("saying:") || isReactionLine(event)) continue;
		const from = event.kind === "user" ? "me" : "them";
		(event.attachments ?? []).forEach((file, index) => {
			files.push({ eventId: event.id, index, ts: event.ts, from, file });
		});
		for (const link of messageLinks(event.text)) {
			links.delete(link.url);
			links.set(link.url, {
				eventId: event.id,
				ts: event.ts,
				from,
				url: link.url,
				text: link.text !== "" && link.text !== link.url ? link.text : hostOf(link.url),
				host: hostOf(link.url),
			});
		}
	}
	return {
		files: files.sort((a, b) => b.ts - a.ts),
		links: [...links.values()].sort((a, b) => b.ts - a.ts),
	};
}

/** The schemes a message's link opens with; anything else is drawn as words. */
const WEB = /^https?:\/\//i;

/** Trailing marks a bare address does not end in, as GFM leaves them out of it. */
const TRAIL = /[.,:;!?"'*_~]+$/;

/**
 * Every web link a reader can open in a message, in the order written, as
 * the window's Markdown draws them (react-markdown with GFM): `[words](url)`,
 * `<url>`, and an address written out bare, `https://` or `www.`. Code, fenced
 * or inline, holds no links, and a picture `![…](…)` is not one.
 */
export function messageLinks(text: string): { text: string; url: string }[] {
	const prose = text
		.replace(/^ {0,3}(`{3,}|~{3,})[^\n]*\n[\s\S]*?(?:\n {0,3}\1[^\n]*|$)/gm, " ")
		.replace(/(`+)[\s\S]*?\1/g, " ");
	const found: { at: number; text: string; url: string }[] = [];
	// Each link is blanked out once taken, so a later pattern does not take its address again.
	let rest = prose;
	const take = (pattern: RegExp, read: (match: RegExpExecArray) => { text: string; url: string } | null) => {
		rest = rest.replace(pattern, (...args) => {
			const match = args.slice(0, -2) as unknown as RegExpExecArray;
			const at = args.at(-2) as number;
			const link = read(match);
			if (link !== null) found.push({ at, ...link });
			return " ".repeat(match[0].length);
		});
	};
	take(/!\[[^\]]*\]\([^)]*\)/g, () => null);
	take(/\[((?:[^\][]|\[[^\]]*\])*)\]\(\s*<?([^\s)>]+)>?(?:\s+(?:"[^"]*"|'[^']*'))?\s*\)/g, (match) => {
		const url = match[2]!;
		return WEB.test(url) ? { text: plain(match[1]!), url } : null;
	});
	take(/<(https?:\/\/[^\s<>]+)>/gi, (match) => ({ text: match[1]!, url: match[1]! }));
	take(/(?:https?:\/\/|\bwww\.)[^\s<]+/gi, (match) => {
		const url = bareEnd(match[0]);
		const full = /^www\./i.test(url) ? `http://${url}` : url;
		return url.includes(".") ? { text: full, url: full } : null;
	});
	return found.sort((a, b) => a.at - b.at).map(({ text, url }) => ({ text, url }));
}

/** A bare address without the marks after it, and without a `)` it did not open. */
function bareEnd(url: string): string {
	let end = url.replace(TRAIL, "");
	while (end.endsWith(")") && (end.match(/\(/g)?.length ?? 0) < (end.match(/\)/g)?.length ?? 0)) end = end.slice(0, -1).replace(TRAIL, "");
	return end;
}

/** A link's words without the marks around them: `**bold**`, `_this_`, `` `code` ``. */
function plain(words: string): string {
	return words.replace(/(\*\*|__|\*|_|~~|`)(.+?)\1/g, "$2").trim();
}
