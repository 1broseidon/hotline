import { useSyncExternalStore } from "react";
import { setNativeTheme } from "./native";

/**
 * How the window draws: a mode (the system's, light or dark) and a theme
 * (the colour lane its surfaces and inks sit in). Both are this computer's
 * preference, not the room's, so they live in localStorage beside the
 * rail's, and the phone keeps its own.
 *
 * tokens.css holds every palette; this module only says which one by setting
 * `data-theme` on <html> to "light" or "dark" and `data-palette` to the
 * theme's id. System follows the OS as it changes, without a reload. (The
 * code says Theme for the mode, as it did before there were themes; the
 * page calls it Mode.)
 */
export type Theme = "system" | "light" | "dark";

export const THEMES: { id: Theme; name: string }[] = [
	{ id: "system", name: "System" },
	{ id: "light", name: "Light" },
	{ id: "dark", name: "Dark" },
];

/** The four curated themes (ui/design.md, Theme). Slate is the designed one and the default. */
export type Palette = "slate" | "sand" | "midnight" | "plum";

export const PALETTES: { id: Palette; name: string }[] = [
	{ id: "slate", name: "Slate" },
	{ id: "sand", name: "Sand" },
	{ id: "midnight", name: "Midnight" },
	{ id: "plum", name: "Plum" },
];

const KEY = "hotline.theme";
const PALETTE_KEY = "hotline.palette";
const SYSTEM_LIGHT = window.matchMedia("(prefers-color-scheme: light)");
const listeners = new Set<() => void>();

function stored(): Theme {
	const raw = localStorage.getItem(KEY);
	return raw === "light" || raw === "dark" ? raw : "system";
}

/** The stored theme, or Slate for none and for a name this window doesn't know. */
function storedPalette(): Palette {
	const raw = localStorage.getItem(PALETTE_KEY);
	return PALETTES.find((one) => one.id === raw)?.id ?? "slate";
}

let current: Theme = stored();
let palette: Palette = storedPalette();

function apply() {
	const light = current === "light" || (current === "system" && SYSTEM_LIGHT.matches);
	document.documentElement.dataset["theme"] = light ? "light" : "dark";
}

/**
 * Draws the theme at once. A control that fades its colours (a key's fill, a
 * ring) would otherwise reach the new theme after everything round it, so
 * every transition is held off (index.css, data-repaint) while the new
 * colours are worked out, and given back once they are.
 */
function applyPalette() {
	const root = document.documentElement;
	root.dataset["repaint"] = "";
	root.dataset["palette"] = palette;
	void document.body?.offsetHeight;
	delete root.dataset["repaint"];
}

function changed() {
	for (const listener of listeners) listener();
}

/** The window's own chrome follows the choice too, or the system's on System. */
function pinChrome() {
	void setNativeTheme(current === "system" ? null : current);
}

/** Draws the stored choices. Called once, before the first render, so the window never flashes another palette. */
export function startTheme() {
	current = stored();
	palette = storedPalette();
	apply();
	applyPalette();
	pinChrome();
	SYSTEM_LIGHT.addEventListener("change", () => {
		if (current === "system") apply();
	});
	// Another window of the same app changed one.
	window.addEventListener("storage", (event) => {
		if (event.key === KEY) {
			current = stored();
			apply();
		} else if (event.key === PALETTE_KEY) {
			palette = storedPalette();
			applyPalette();
		} else {
			return;
		}
		changed();
	});
}

export function setTheme(theme: Theme) {
	current = theme;
	if (theme === "system") localStorage.removeItem(KEY);
	else localStorage.setItem(KEY, theme);
	apply();
	pinChrome();
	changed();
}

/** Picks a theme; Slate, the default, is kept as no choice at all. */
export function setPalette(next: Palette) {
	palette = next;
	if (next === "slate") localStorage.removeItem(PALETTE_KEY);
	else localStorage.setItem(PALETTE_KEY, next);
	applyPalette();
	changed();
}

function subscribe(listener: () => void) {
	listeners.add(listener);
	return () => {
		listeners.delete(listener);
	};
}

export function useTheme(): Theme {
	return useSyncExternalStore(subscribe, () => current);
}

export function usePalette(): Palette {
	return useSyncExternalStore(subscribe, () => palette);
}
