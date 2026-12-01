import { afterEach, beforeEach, expect, test } from "bun:test";
import { installDom } from "./dom";

let teardown: () => Promise<void>;
beforeEach(() => {
	({ teardown } = installDom());
});
afterEach(async () => {
	await teardown();
});

const typed = (field: HTMLElement, data: string, inputType = "insertText") => {
	const event = new window.InputEvent("beforeinput", { bubbles: true, cancelable: true, inputType, data });
	field.dispatchEvent(event);
	return !event.defaultPrevented;
};

test("an arrow key's own character never lands in a field, and ordinary typing does", async () => {
	const { dropStrayKeyText } = await import("../src/strayKeys");
	const field = document.createElement("textarea");
	document.body.append(field);
	const stop = dropStrayKeyText();
	// The right arrow as macOS names it, the other three, and a function key's private character.
	for (const stray of ["\u001d", "\u001c", "\u001e", "\u001f", ""]) expect(typed(field, stray)).toBe(false);
	for (const kept of ["a", "→", "\n", "\t", "é", "a\u001db"]) expect(typed(field, kept)).toBe(true);
	// A paste that happens to hold one among its words is the person's text.
	expect(typed(field, "one\u001dtwo", "insertFromPaste")).toBe(true);
	stop();
	expect(typed(field, "\u001d")).toBe(true);
});
