import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";

// Reads every palette straight from tokens.css, so a token change that drops a
// pairing below WCAG AA fails here before anyone has to see it on screen. A
// palette is the mode's block, Slate's block for that mode (every token a
// theme holds) and, for another theme, that theme's block over Slate's.

type Rgb = [number, number, number];
type Mode = "dark" | "light";

const css = readFileSync(new URL("../src/tokens.css", import.meta.url), "utf8");

/** A rule's body, by its selector's last line, which starts a line of tokens.css. */
function body(selector: string): string {
	const start = css.indexOf(`\n${selector} {`);
	if (start < 0) throw new Error(`no ${selector} block in tokens.css`);
	return css.slice(start, css.indexOf("\n}", start));
}

function block(selector: string): Map<string, string> {
	const tokens = new Map<string, string>();
	for (const [, name, value] of body(selector).matchAll(/--([a-z0-9-]+):\s*(oklch\([^)]*\))\s*;/g)) tokens.set(name!, value!);
	return tokens;
}

/** Every token a block names, whatever its value (a shadow's layers too). */
function names(selector: string): string[] {
	return [...body(selector).matchAll(/^\s*--([a-z0-9-]+):/gm)].map((found) => found[1]!);
}

const THEMES = ["slate", "sand", "midnight", "plum"] as const;
type Theme = (typeof THEMES)[number];

const SLATE: Record<Mode, string> = { dark: '[data-theme="dark"]', light: '[data-theme="light"]' };
const MODE: Record<Mode, string[]> = { dark: [":root"], light: [":root", ':root[data-theme="light"]'] };

/** The block a theme other than Slate re-values its lane in, for a mode. */
function themeBlock(theme: Exclude<Theme, "slate">, mode: Mode): string {
	return mode === "dark" ? `[data-palette="${theme}"]:not([data-theme="light"])` : `[data-palette="${theme}"][data-theme="light"]`;
}

function palette(theme: Theme, mode: Mode): Map<string, string> {
	const selectors = [...MODE[mode], SLATE[mode], ...(theme === "slate" ? [] : [themeBlock(theme, mode)])];
	return new Map(selectors.flatMap((selector) => [...block(selector)]));
}

/** oklch(L% C h / a) to linear sRGB, unclipped, so a colour past its edge shows as a channel below 0 or above 1. */
function linearOf(value: string): Rgb {
	const m = value.match(/oklch\(\s*([\d.]+)%\s+([\d.]+)\s+([\d.]+)/);
	if (!m) throw new Error(`not an oklch colour: ${value}`);
	const [L, C, h] = [Number(m[1]) / 100, Number(m[2]), (Number(m[3]) * Math.PI) / 180];
	const [a, b] = [C * Math.cos(h), C * Math.sin(h)];
	const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3;
	const mm = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3;
	const s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3;
	return [
		4.0767416621 * l - 3.3077115913 * mm + 0.2309699292 * s,
		-1.2684380046 * l + 2.6097574011 * mm - 0.3413193965 * s,
		-0.0041960863 * l - 0.7034186147 * mm + 1.707614701 * s,
	];
}

/** oklch(L% C h / a) to gamma-encoded sRGB in 0..1, and its alpha. */
function parse(value: string): { rgb: Rgb; alpha: number } {
	const m = value.match(/oklch\(\s*([\d.]+)%\s+([\d.]+)\s+([\d.]+)\s*(?:\/\s*([\d.]+))?\s*\)/);
	if (!m) throw new Error(`not an oklch colour: ${value}`);
	const linear = linearOf(value);
	const gamma = (v: number) => {
		const c = Math.min(1, Math.max(0, v));
		return c <= 0.0031308 ? 12.92 * c : 1.055 * c ** (1 / 2.4) - 0.055;
	};
	return { rgb: linear.map(gamma) as Rgb, alpha: m[4] === undefined ? 1 : Number(m[4]) };
}

function colour(palette: Map<string, string>, name: string, under?: Rgb): Rgb {
	const value = palette.get(name);
	if (!value) throw new Error(`--${name} is not an oklch token`);
	const { rgb, alpha } = parse(value);
	if (alpha >= 1) return rgb;
	if (!under) throw new Error(`--${name} is translucent and needs a surface under it`);
	return rgb.map((v, i) => v * alpha + under[i]! * (1 - alpha)) as Rgb;
}

function luminance(rgb: Rgb): number {
	const [r, g, b] = rgb.map((v) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
	return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!;
}

function ratio(palette: Map<string, string>, ink: string, surface: string): number {
	const under = colour(palette, surface);
	const [x, y] = [luminance(colour(palette, ink, under)), luminance(under)].sort((m, n) => n - m);
	return (x! + 0.05) / (y! + 0.05);
}

const planes = ["well", "canvas", "raised", "pop"];

// Every accent preset (decision-42) re-values only the accent's shades, and holds
// the same ratios the mint does, in both palettes.
const presets = ["mint", "teal", "sky", "iris", "orchid", "rose"];
const accentTokens = ["accent", "accent-hover", "on-accent", "accent-soft", "accent-ink", "said-me", "said-me-ink"];

function preset(name: string, dark: Map<string, string>, light: Map<string, string>): { dark: Map<string, string>; light: Map<string, string>; touched: string[] } {
	const both = block(`[data-accent="${name}"]`);
	const lightOnly = block(`:root[data-theme="light"][data-accent="${name}"]`);
	return {
		dark: new Map([...dark, ...both]),
		light: new Map([...light, ...both, ...lightOnly]),
		touched: [...both.keys(), ...lightOnly.keys()],
	};
}

// An object in a message is a sheet sunk into its bubble, and a callout is the
// lifted band on it; both are alpha, so they are checked over every bubble.
function ratioOver(palette: Map<string, string>, ink: string, layer: string, bubble: string): number {
	const under = colour(palette, layer, colour(palette, bubble));
	const [x, y] = [luminance(colour(palette, ink, under)), luminance(under)].sort((m, n) => n - m);
	return (x! + 0.05) / (y! + 0.05);
}
const bubbles = ["said-them", ...["lime", "green", "teal", "blue", "violet", "pink"].map((name) => `bubble-${name}`)];

// The teammate's light (ui/design.md, 2026-11-27): a faint light of the
// teammate's colour at the top of its conversation, drawn over the canvas and
// what is on it, in the dark theme only.
const glows = ["gold", "lime", "green", "teal", "blue", "violet", "pink"];
const sheet = readFileSync(new URL("../src/index.css", import.meta.url), "utf8");
const lightRule = sheet.slice(sheet.indexOf(".conversation[data-glow]::before {"));
const strengths = [...lightRule.slice(0, lightRule.indexOf("}")).matchAll(/var\(--glow\) ([\d.]+)%/g)].map((found) => Number(found[1]) / 100);

/** The blocks a theme's own colours are written in: Slate's two, or the theme's two over them. */
function ownBlocks(theme: Theme): string[] {
	return theme === "slate" ? [SLATE.dark, SLATE.light] : [themeBlock(theme, "dark"), themeBlock(theme, "light")];
}

// Every pairing below holds in every theme, in both modes: a theme moves
// Slate's lane to another hue and keeps its ladder.
for (const theme of THEMES) {
	const dark = palette(theme, "dark");
	const light = palette(theme, "light");
	describe(theme, () => {
		describe("its lane", () => {
			test("body text holds 7:1 on the canvas in both modes", () => {
				for (const [mode, palette] of [["dark", dark], ["light", light]] as const) expect({ mode, ratio: ratio(palette, "ink", "canvas") >= 7 }).toEqual({ mode, ratio: true });
			});

			test("ink-2 holds 4.5:1 on every plane in both modes", () => {
				for (const [mode, palette] of [["dark", dark], ["light", light]] as const)
					for (const plane of planes) expect({ mode, plane, ratio: ratio(palette, "ink-2", plane) >= 4.5 }).toEqual({ mode, plane, ratio: true });
			});

			test("the quiet inks hold 4.5:1 where they sit: light ink-3 on the well, light ink-4 on the canvas, a card and a pop surface, dark ink-3 on the canvas", () => {
				expect(ratio(light, "ink-3", "well")).toBeGreaterThanOrEqual(4.5);
				for (const plane of ["canvas", "raised", "pop"]) expect({ plane, ratio: ratio(light, "ink-4", plane) >= 4.5 }).toEqual({ plane, ratio: true });
				expect(ratio(dark, "ink-3", "canvas")).toBeGreaterThanOrEqual(4.5);
			});

			test("every colour it draws is inside sRGB", () => {
				for (const selector of ownBlocks(theme))
					for (const [value] of body(selector).matchAll(/oklch\([^)]*\)/g)) {
						const inside = linearOf(value).every((channel) => channel >= -1e-4 && channel <= 1 + 1e-4);
						expect({ selector, value, inside }).toEqual({ selector, value, inside: true });
					}
			});

			test("re-values only what Slate holds for the theme, never an accent, amber, red, code, a face, a bubble or a glow", () => {
				for (const mode of ["dark", "light"] as const) {
					const own = names(theme === "slate" ? SLATE[mode] : themeBlock(theme, mode));
					const slate = names(SLATE[mode]);
					for (const token of own) expect({ mode, token, slate: slate.includes(token) }).toEqual({ mode, token, slate: true });
					for (const token of slate) expect({ mode, token, byMode: names(MODE[mode].at(-1)!).includes(token) }).toEqual({ mode, token, byMode: false });
				}
			});
		});

		describe("light mode", () => {
			test("body, secondary and caption text hold 4.5:1 on every plane", () => {
				for (const ink of ["ink", "ink-2", "ink-3"])
					for (const plane of planes) expect({ ink, plane, ratio: ratio(light, ink, plane) >= 4.5 }).toEqual({ ink, plane, ratio: true });
			});

			test("ink-4's small timings and hints hold 4.5:1 where they sit", () => {
				for (const plane of ["canvas", "raised", "pop"]) expect(ratio(light, "ink-4", plane)).toBeGreaterThanOrEqual(4.5);
			});

			test("accent, warning and danger words hold 4.5:1 on the canvas and on a card", () => {
				for (const ink of ["accent-ink", "warn-ink", "danger"])
					for (const plane of ["canvas", "raised"]) expect(ratio(light, ink, plane)).toBeGreaterThanOrEqual(4.5);
			});

			test("words on the mint, the person's bubble and the other side's bubble hold 4.5:1", () => {
				expect(ratio(light, "on-accent", "accent")).toBeGreaterThanOrEqual(4.5);
				expect(ratio(light, "said-me-ink", "said-me")).toBeGreaterThanOrEqual(4.5);
				expect(ratio(light, "ink", "said-them")).toBeGreaterThanOrEqual(4.5);
			});

			test("the mint fill stands off white at 2:1 or more, so the bubble and keys read on the canvas", () => {
				expect(ratio(light, "accent", "canvas")).toBeGreaterThanOrEqual(2);
				expect(ratio(light, "said-me", "canvas")).toBeGreaterThanOrEqual(2);
			});

			test("a field's, a group's and the composer's edge shows on white", () => {
				expect(ratio(light, "line", "pop")).toBeGreaterThanOrEqual(1.35);
				expect(ratio(light, "line-strong", "pop")).toBeGreaterThanOrEqual(1.75);
			});
		});

		describe("a command's terminal", () => {
			test("its output and its quiet lines hold 4.5:1 in both palettes", () => {
				for (const [mode, palette] of [["dark", dark], ["light", light]] as const)
					for (const ink of ["ink-2", "ink-3"]) expect({ mode, ink, ratio: ratio(palette, ink, "terminal") >= 4.5 }).toEqual({ mode, ink, ratio: true });
			});
		});

		describe("dark mode", () => {
			test("body, secondary and caption text hold 4.5:1 on every plane", () => {
				for (const ink of ["ink", "ink-2", "ink-3"])
					for (const plane of planes) expect({ ink, plane, ratio: ratio(dark, ink, plane) >= 4.5 }).toEqual({ ink, plane, ratio: true });
			});

			test("words on the mint and on both bubbles hold 4.5:1", () => {
				expect(ratio(dark, "on-accent", "accent")).toBeGreaterThanOrEqual(4.5);
				expect(ratio(dark, "said-me-ink", "said-me")).toBeGreaterThanOrEqual(4.5);
				expect(ratio(dark, "ink", "said-them")).toBeGreaterThanOrEqual(4.5);
			});

			test("accent, warning and danger words hold 4.5:1 on the canvas and on a card", () => {
				for (const ink of ["accent-ink", "warn-ink", "danger"])
					for (const plane of ["canvas", "raised"]) expect(ratio(dark, ink, plane)).toBeGreaterThanOrEqual(4.5);
			});
		});

		describe("accent presets", () => {
			test("change only the accent's shades, never a surface, an ink, amber, red or a face", () => {
				for (const name of presets) for (const token of preset(name, dark, light).touched) expect({ name, token, accent: accentTokens.includes(token) }).toEqual({ name, token, accent: true });
			});

			test("hold words on the fill and accent words at 4.5:1 in both palettes", () => {
				for (const name of presets) {
					const { dark: d, light: l } = preset(name, dark, light);
					for (const [mode, palette] of [["dark", d], ["light", l]] as const) {
						expect({ name, mode, onFill: ratio(palette, "on-accent", "accent") >= 4.5 }).toEqual({ name, mode, onFill: true });
						expect({ name, mode, bubble: ratio(palette, "said-me-ink", "said-me") >= 4.5 }).toEqual({ name, mode, bubble: true });
						for (const plane of ["canvas", "raised"]) expect({ name, mode, plane, words: ratio(palette, "accent-ink", plane) >= 4.5 }).toEqual({ name, mode, plane, words: true });
					}
				}
			});

			test("stand off the light canvas at 2:1 or more, as the mint does", () => {
				for (const name of presets) expect({ name, fill: ratio(preset(name, dark, light).light, "accent", "canvas") >= 2 }).toEqual({ name, fill: true });
			});
		});

		test("the mint swatch's block draws the palette's own mint, so the default looks the same either way", () => {
			const both = block(`[data-accent="mint"]`);
			const lightOnly = block(`:root[data-theme="light"][data-accent="mint"]`);
			for (const [token, value] of both) expect({ token, value }).toEqual({ token, value: dark.get(token)! });
			for (const [token, value] of lightOnly) expect({ token, value }).toEqual({ token, value: light.get(token)! });
		});

		test("a teammate's bubble colour keeps its words at 12:1 or more in both palettes", () => {
			for (const name of ["lime", "green", "teal", "blue", "violet", "pink"])
				for (const [mode, palette] of [["dark", dark], ["light", light]] as const)
					expect({ name, mode, words: ratio(palette, "ink", `bubble-${name}`) >= 12 }).toEqual({ name, mode, words: true });
		});

		test("words and code's colours on a sheet hold 4.5:1 on every bubble in both palettes", () => {
			for (const ink of ["ink", "ink-2", "ink-3", "code-keyword", "code-string", "code-number", "code-function"])
				for (const bubble of bubbles)
					for (const [mode, palette] of [["dark", dark], ["light", light]] as const)
						expect({ ink, bubble, mode, ok: ratioOver(palette, ink, "sheet", bubble) >= 4.5 }).toEqual({ ink, bubble, mode, ok: true });
		});

		test("a callout's words and its label hold 4.5:1 on every bubble in both palettes", () => {
			for (const ink of ["ink-2", "warn-ink"])
				for (const bubble of bubbles)
					for (const [mode, palette] of [["dark", dark], ["light", light]] as const)
						expect({ ink, bubble, mode, ok: ratioOver(palette, ink, "sheet-head", bubble) >= 4.5 }).toEqual({ ink, bubble, mode, ok: true });
		});

		describe("the teammate's light", () => {
			test("has a colour for every face hue in the dark palette, at one lightness, and none in the light one", () => {
				for (const name of glows) expect({ name, value: dark.get(`glow-${name}`) }).toEqual({ name, value: `oklch(62% ${name === "teal" ? "0.106" : "0.11"} ${70 + glows.indexOf(name) * 43})` });
				expect([...block(':root[data-theme="light"]').keys()].filter((token) => token.startsWith("glow"))).toEqual([]);
				for (const name of glows) expect(css).toContain(`[data-glow="${name}"] {\n\t--glow: var(--glow-${name});\n}`);
			});

			test("is drawn only where the theme is not light: the conversation, the menu and a thread in its place, and a pinned teammate on the rail", () => {
				expect(sheet.match(/^.*\[data-glow\].*[{,]$/gm)).toEqual([
					'\t:root:not([data-theme="light"]) .rail-pin[data-glow]::before {',
					'\t:root:not([data-theme="light"]) .menu-pane[data-glow]::before,',
					'\t:root:not([data-theme="light"]) .thread-place[data-glow]::before,',
					'\t:root:not([data-theme="light"]) .conversation[data-glow]::before {',
				]);
			});

			test("leaves the small grey times at 4.5:1 at its peak and its mid strength, in every colour", () => {
				expect(strengths).toHaveLength(2);
				const [peak, mid] = strengths as [number, number];
				expect(peak).toBeGreaterThan(mid);
				const canvas = colour(dark, "canvas");
				const time = colour(dark, "ink-3");
				for (const name of glows)
					for (const strength of [peak, mid]) {
						// The light lies over the words as well as the canvas, so both take it.
						const lit = (under: Rgb) => colour(dark, `glow-${name}`).map((v, i) => v * strength + under[i]! * (1 - strength)) as Rgb;
						const [x, y] = [luminance(lit(time)), luminance(lit(canvas))].sort((m, n) => n - m);
						expect({ name, strength, ok: (x! + 0.05) / (y! + 0.05) >= 4.5 }).toEqual({ name, strength, ok: true });
					}
			});
		});
	});
}
