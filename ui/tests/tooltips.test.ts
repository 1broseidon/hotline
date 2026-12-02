import { afterEach, beforeEach, expect, test } from "bun:test";
import { installDom } from "./dom";

let teardown: () => Promise<void>;
beforeEach(() => {
	({ teardown } = installDom());
});
afterEach(async () => {
	await teardown();
});

const wait = (ms: number) => new Promise((done) => setTimeout(done, ms));
const pointer = (type: string, init: PointerEventInit = {}) => new window.PointerEvent(type, { bubbles: true, ...init });

test("the window holds a hovered element's title and shows it in its own tip, then gives it back", async () => {
	const { ownTooltips } = await import("../src/tooltips");
	const stop = ownTooltips(document);
	const key = document.createElement("button");
	key.title = "Settings (Ctrl+,)";
	const icon = document.createElement("span");
	key.append(icon);
	document.body.append(key);

	icon.dispatchEvent(pointer("pointerover"));
	expect(key.hasAttribute("title")).toBe(false);
	expect(document.querySelector(".tip")).toBeNull();
	await wait(560);
	expect(document.querySelector(".tip")?.textContent).toBe("Settings (Ctrl+,)");

	// The key becomes another key under the pointer: the tip says the new one.
	key.setAttribute("title", "Back");
	await wait(0);
	expect(key.hasAttribute("title")).toBe(false);
	expect(document.querySelector(".tip")?.textContent).toBe("Back");

	key.dispatchEvent(pointer("pointerout", { relatedTarget: document.body }));
	expect(document.querySelector(".tip")).toBeNull();
	expect(key.getAttribute("title")).toBe("Back");
	stop();
});

test("a press puts the tip away and it stays away until the pointer comes back", async () => {
	const { ownTooltips } = await import("../src/tooltips");
	const stop = ownTooltips(document);
	const key = document.createElement("button");
	key.title = "Goldie (Ctrl+1)";
	document.body.append(key);

	key.dispatchEvent(pointer("pointerover"));
	key.dispatchEvent(pointer("pointerdown"));
	await wait(560);
	expect(document.querySelector(".tip")).toBeNull();
	expect(key.hasAttribute("title")).toBe(false);

	key.dispatchEvent(pointer("pointerout", { relatedTarget: document.body }));
	expect(key.getAttribute("title")).toBe("Goldie (Ctrl+1)");
	key.dispatchEvent(pointer("pointerover"));
	await wait(560);
	expect(document.querySelector(".tip")?.textContent).toBe("Goldie (Ctrl+1)");
	stop();
	expect(document.querySelector(".tip")).toBeNull();
	expect(key.getAttribute("title")).toBe("Goldie (Ctrl+1)");
});
