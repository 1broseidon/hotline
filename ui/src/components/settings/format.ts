import { isDesktop, platform } from "../../native";

/*
 * How Settings writes a date, a time, a size and a host: one way each, on
 * every page ("Dec 4", "6:01 PM", "29.9 MB", "linear.app").
 */

/** "Dec 4", with the year only when it is not this one ("Dec 4, 2025"). */
export function shortDate(ms: number, now: number = Date.now()): string {
	const date = new Date(ms);
	const sameYear = date.getFullYear() === new Date(now).getFullYear();
	return date.toLocaleDateString("en-US", sameYear ? { month: "short", day: "numeric" } : { month: "short", day: "numeric", year: "numeric" });
}

/** "6:01 PM": no leading zero on the hour. */
export function clockTime(ms: number): string {
	return new Date(ms).toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" });
}

/** "29.9 MB", "1.0 GB". */
export function size(bytes: number): string {
	if (bytes >= 1e9) return `${(bytes / 1e9).toFixed(1)} GB`;
	if (bytes >= 1e6) return `${(bytes / 1e6).toFixed(1)} MB`;
	if (bytes >= 1e3) return `${Math.round(bytes / 1e3)} KB`;
	return `${bytes} B`;
}

/** A URL as its host ("https://mcp.linear.app/mcp" → "mcp.linear.app"); what is not a URL comes back as it was. */
export function hostOf(url: string): string {
	try {
		return new URL(url.includes("://") ? url : `https://${url}`).host || url;
	} catch {
		return url;
	}
}

/** "1,284": a count with its thousands parted, the system's way. */
export function number(n: number): string {
	return n.toLocaleString("en-US");
}

/** "1 server", "3 servers". */
export function count(n: number, one: string, many = `${one}s`): string {
	return `${n} ${n === 1 ? one : many}`;
}

/**
 * The computer this window runs on, in the word Settings says it ("this Mac"
 * on a Mac, "this browser" in a tab), so the scope a page names and the desk
 * the rail's switcher names are the same words.
 */
export function computerWord(): string {
	return !isDesktop() ? "this browser" : platform() === "macos" ? "this Mac" : "this computer";
}

/** The same, at the start of a name: "This Mac". */
export function ComputerWord(): string {
	const word = computerWord();
	return word.charAt(0).toUpperCase() + word.slice(1);
}
