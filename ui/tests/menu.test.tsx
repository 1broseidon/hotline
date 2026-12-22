import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import type { Root } from "react-dom/client";
import { installDom } from "./dom";

let act: typeof import("react").act;
let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;

beforeEach(async () => {
	({ teardown } = installDom());
	act = (await import("react")).act;
	const { createRoot } = await import("react-dom/client");
	container = document.createElement("div");
	document.body.append(container);
	root = createRoot(container);
});

afterEach(async () => {
	await act(async () => root.unmount());
	await teardown();
});

describe("a dropdown's tooltip", () => {
	test("a picker's is gone while its menu is open, so it covers no item", async () => {
		const { Picker } = await import("../src/ui/Menu");
		await act(async () => {
			root.render(
				<Picker value="" choices={[{ id: "", name: "Automatic" }, { id: "off", name: "Off" }]} placeholder="Automatic" label="Model for images" onChange={() => {}} />,
			);
		});
		const trigger = container.querySelector<HTMLButtonElement>('[aria-label="Model for images"]')!;
		expect(trigger.getAttribute("title")).toBe("Automatic");
		await act(async () => trigger.click());
		expect(document.querySelector('[role="menu"]')).not.toBeNull();
		expect(trigger.hasAttribute("title")).toBe(false);
		await act(async () => trigger.click());
		expect(document.querySelector('[role="menu"]')).toBeNull();
		expect(trigger.getAttribute("title")).toBe("Automatic");
	});

	test("a menu button's is gone while its menu is open", async () => {
		const { MenuButton } = await import("../src/ui/Menu");
		await act(async () => {
			root.render(
				<MenuButton entries={[{ kind: "item", id: "rename", text: "Rename", onSelect: () => {} }]} className="control" label="More">
					…
				</MenuButton>,
			);
		});
		const trigger = container.querySelector<HTMLButtonElement>('[aria-label="More"]')!;
		expect(trigger.getAttribute("title")).toBe("More");
		await act(async () => trigger.click());
		expect(document.querySelector('[role="menu"]')).not.toBeNull();
		expect(trigger.hasAttribute("title")).toBe(false);
	});
});

describe("a menu grows from its key (design.md, Motion: menus grow from their key)", () => {
	test("from the corner nearest the key: the top edge below it, the bottom edge above it, on the side of the key's middle", async () => {
		const { menuOrigin } = await import("../src/ui/Menu");
		// A pull-down under its key, on the key's left edge.
		expect(menuOrigin({ top: 100, left: 40, width: 120 }, { top: 132, left: 40, width: 200 })).toBe("top left");
		// The overflow key at a band's right end, its menu hanging right-aligned under it.
		expect(menuOrigin({ top: 10, left: 572, width: 28 }, { top: 42, left: 400, width: 200 })).toBe("top right");
		// The composer's model chip near the window's foot: the menu stands above it, from its bottom.
		expect(menuOrigin({ top: 700, left: 16, width: 90 }, { top: 560, left: 16, width: 220 })).toBe("bottom left");
		expect(menuOrigin({ top: 700, left: 500, width: 28 }, { top: 560, left: 328, width: 200 })).toBe("bottom right");
	});

	test("a split key's menu stands on the whole key, edge to edge, though there is room below; under it only when the top is too near", async () => {
		const { MenuButton } = await import("../src/ui/Menu");
		const { HTMLElement } = window;
		const offset = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetHeight");
		Object.defineProperty(HTMLElement.prototype, "offsetHeight", { configurable: true, get: () => 140 });
		try {
			for (const [top, placed] of [[300, 156], [60, 92]] as const) {
				const on = { current: document.createElement("span") };
				on.current.getBoundingClientRect = () => ({ left: 40, right: 170, top, bottom: top + 28, width: 130, height: 28, x: 40, y: top }) as DOMRect;
				await act(async () =>
					root.render(
						<MenuButton key={top} on={on} align="start" entries={[{ kind: "item", id: "once", text: "Once", onSelect: () => {} }]} className="control" label="Times">
							…
						</MenuButton>,
					),
				);
				await act(async () => container.querySelector<HTMLButtonElement>('[aria-label="Times"]')!.click());
				const menu = document.querySelector<HTMLElement>('[role="menu"]')!;
				expect([menu.style.left, menu.style.width, menu.style.top]).toEqual(["40px", "130px", `${placed}px`]);
			}
		} finally {
			if (offset) Object.defineProperty(HTMLElement.prototype, "offsetHeight", offset);
			else delete (HTMLElement.prototype as { offsetHeight?: number }).offsetHeight;
		}
	});

	test("the menu is placed with that origin, and closing keeps it for the time it takes to shrink, giving focus back to its key at once", async () => {
		document.documentElement.style.setProperty("--dur-press", "30ms");
		const { MenuButton } = await import("../src/ui/Menu");
		await act(async () => {
			root.render(
				<MenuButton entries={[{ kind: "item", id: "rename", text: "Rename", onSelect: () => {} }]} className="control" label="More">
					…
				</MenuButton>,
			);
		});
		const key = container.querySelector<HTMLButtonElement>('[aria-label="More"]')!;
		// A key at the window's foot, so the menu stands above it.
		const foot = window.innerHeight;
		key.getBoundingClientRect = () => ({ left: 40, right: 68, top: foot - 32, bottom: foot - 4, width: 28, height: 28, x: 40, y: foot - 32 }) as DOMRect;
		await act(async () => key.click());
		const menu = document.querySelector<HTMLElement>(".menu")!;
		expect(menu.style.transformOrigin).toBe("bottom left");
		expect(menu.hasAttribute("data-closing")).toBe(false);
		await act(async () => key.click());
		expect(key.getAttribute("aria-expanded")).toBe("false");
		expect(document.querySelector(".menu")?.hasAttribute("data-closing")).toBe(true);
		expect(document.activeElement).toBe(key);
		await act(async () => new Promise((done) => setTimeout(done, 60)));
		expect(document.querySelector(".menu")).toBeNull();
		document.documentElement.style.removeProperty("--dur-press");
	});
});
