import { afterEach, beforeEach, expect, test } from "bun:test";
import { act } from "react";
import type { Root } from "react-dom/client";
import { installDom } from "./dom";

// Settings › Appearance: the four themes as cards and the mode under them
// (Appearance.tsx), kept in this computer's storage by theme.ts.

const observer = { ResizeObserver: class { observe() {} unobserve() {} disconnect() {} } };
const boot = installDom(observer);
const { createRoot } = await import("react-dom/client");
const { AppearanceSection } = await import("../src/components/settings/Appearance");
const { startTheme } = await import("../src/theme");
await boot.teardown();

let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;

beforeEach(() => {
	({ teardown } = installDom(observer));
	container = document.createElement("div");
	document.body.append(container);
	root = createRoot(container);
});

afterEach(async () => {
	await act(async () => root.unmount());
	await teardown();
});

async function open(stored?: string) {
	if (stored !== undefined) localStorage.setItem("hotline.palette", stored);
	startTheme();
	await act(async () => root.render(<AppearanceSection />));
}

const group = () => container.querySelector<HTMLElement>('[role="radiogroup"][aria-label="Theme"]');
const radios = () => [...container.querySelectorAll<HTMLButtonElement>('[role="radiogroup"][aria-label="Theme"] [role="radio"]')];
const checked = () => radios().filter((one) => one.getAttribute("aria-checked") === "true").map((one) => one.textContent);
const html = () => document.documentElement.dataset["palette"];
const kept = () => localStorage.getItem("hotline.palette");

test("the four themes by name across the page, then the mode in its own group", async () => {
	await open();
	expect([...container.querySelectorAll(".set-group")].map((one) => one.getAttribute("aria-label"))).toEqual(["Theme", "Mode"]);
	expect([...container.querySelectorAll(".set-row-name")].map((one) => one.textContent)).toEqual(["Mode"]);
	expect(group()).not.toBeNull();
	expect(radios().map((one) => one.textContent)).toEqual(["Slate", "Sand", "Midnight", "Plum"]);
	expect(checked()).toEqual(["Slate"]);
	// One tab stop, on the theme drawn.
	expect(radios().map((one) => one.tabIndex)).toEqual([0, -1, -1, -1]);
	const mode = container.querySelector('[aria-label="Mode"]');
	expect([...(mode?.querySelectorAll(".segment") ?? [])].map((one) => one.textContent)).toEqual(["System", "Light", "Dark"]);
});

test("each card draws its own theme's dark and light halves, whatever the window's theme is", async () => {
	await open("plum");
	for (const radio of radios()) {
		const halves = [...radio.querySelectorAll<HTMLElement>(".set-palette-half")].map((one) => [one.dataset["palette"], one.dataset["theme"]]);
		const id = radio.textContent?.toLowerCase();
		expect(halves).toEqual([
			[id, "light"],
			[id, "dark"],
		]);
	}
});

test("choosing a theme draws it on <html> and keeps it; Slate is kept as no choice", async () => {
	await open();
	expect(html()).toBe("slate");
	await act(async () => radios()[2]!.click());
	expect(html()).toBe("midnight");
	expect(kept()).toBe("midnight");
	expect(checked()).toEqual(["Midnight"]);
	expect(radios().map((one) => one.tabIndex)).toEqual([-1, -1, 0, -1]);
	await act(async () => radios()[0]!.click());
	expect(html()).toBe("slate");
	expect(kept()).toBeNull();
	expect(checked()).toEqual(["Slate"]);
	// Nothing is left holding the window's transitions off.
	expect(document.documentElement.dataset["repaint"]).toBeUndefined();
});

test("the arrows move the choice round the four, as native radios do", async () => {
	await open("sand");
	const sand = radios()[1]!;
	sand.focus();
	await act(async () => {
		sand.dispatchEvent(new window.KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }) as unknown as Event);
	});
	expect(checked()).toEqual(["Midnight"]);
	expect(html()).toBe("midnight");
	const slate = radios()[0]!;
	slate.focus();
	await act(async () => {
		slate.dispatchEvent(new window.KeyboardEvent("keydown", { key: "ArrowLeft", bubbles: true }) as unknown as Event);
	});
	expect(checked()).toEqual(["Plum"]);
});

test("a stored theme this window doesn't know draws as Slate", async () => {
	await open("neon");
	expect(html()).toBe("slate");
	expect(checked()).toEqual(["Slate"]);
});

test("a theme stored before the window opens is drawn before the first render", () => {
	localStorage.setItem("hotline.palette", "sand");
	startTheme();
	expect(html()).toBe("sand");
});

test("a theme chosen in another window of the app is drawn here, and its square shows chosen", async () => {
	await open();
	localStorage.setItem("hotline.palette", "plum");
	await act(async () => {
		window.dispatchEvent(new window.StorageEvent("storage", { key: "hotline.palette", newValue: "plum" }) as unknown as Event);
	});
	expect(html()).toBe("plum");
	expect(checked()).toEqual(["Plum"]);
	// Chosen back to Slate there, the key is gone.
	localStorage.removeItem("hotline.palette");
	await act(async () => {
		window.dispatchEvent(new window.StorageEvent("storage", { key: "hotline.palette", newValue: null }) as unknown as Event);
	});
	expect(html()).toBe("slate");
	expect(checked()).toEqual(["Slate"]);
});

test("the mode is unchanged by a theme, and a theme by the mode", async () => {
	await open("sand");
	const light = [...container.querySelectorAll<HTMLButtonElement>('[aria-label="Mode"] .segment')].find((one) => one.textContent === "Light")!;
	await act(async () => light.click());
	expect(document.documentElement.dataset["theme"]).toBe("light");
	expect(localStorage.getItem("hotline.theme")).toBe("light");
	expect(html()).toBe("sand");
	await act(async () => radios()[3]!.click());
	expect(document.documentElement.dataset["theme"]).toBe("light");
	expect(localStorage.getItem("hotline.theme")).toBe("light");
});
