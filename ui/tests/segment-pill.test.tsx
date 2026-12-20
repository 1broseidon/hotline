import { afterEach, beforeEach, expect, test } from "bun:test";
import type { Window } from "happy-dom";
import type { Root } from "react-dom/client";
import { installDom } from "./dom";

/*
 * A segmented control's chosen segment is one pill that glides
 * (design.md, Motion: the pill glides; ui/Segmented.tsx). happy-dom lays
 * nothing out, so each segment is given a box: 2px in from the control's
 * edge, each 10px a letter plus 20 of padding, side by side.
 */

let dom: Window;
let act: typeof import("react").act;
let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;

const BOX = { left: 100.5, top: 40 };

beforeEach(async () => {
	({ dom, teardown } = installDom());
	act = (await import("react")).act;
	const { createRoot } = await import("react-dom/client");
	dom.HTMLElement.prototype.getBoundingClientRect = function (this: HTMLElement) {
		const rect = (left: number, top: number, width: number, height: number) =>
			({ left, top, width, height, right: left + width, bottom: top + height, x: left, y: top }) as DOMRect;
		if (this.classList.contains("segmented")) return rect(BOX.left, BOX.top, 300, 28);
		if (!this.classList.contains("segment")) return rect(0, 0, 0, 0);
		let left = BOX.left + 2;
		for (const one of this.parentElement!.querySelectorAll<HTMLElement>(".segment")) {
			const width = (one.textContent ?? "").length * 10 + 20.25;
			if (one === this) return rect(left, BOX.top + 2, width, 24);
			left += width;
		}
		return rect(0, 0, 0, 0);
	} as never;
	container = document.createElement("div");
	document.body.append(container);
	root = createRoot(container);
});

afterEach(async () => {
	await act(async () => root.unmount());
	await teardown();
});

async function theme(value: string) {
	const { Segmented } = await import("../src/ui/Segmented");
	await act(async () =>
		root.render(
			<Segmented
				value={value}
				choices={[
					{ id: "dark", name: "Dark" },
					{ id: "light", name: "Light" },
					{ id: "system", name: "System" },
				]}
				label="Theme"
				onChange={() => {}}
			/>,
		),
	);
	return { pill: container.querySelector<HTMLElement>(".segment-pill")! };
}

test("the pill stands on the chosen segment's box to the fraction of a pixel, and is the control's first child, hidden from a reader", async () => {
	const { pill } = await theme("light");
	expect(pill.parentElement?.firstElementChild).toBe(pill);
	expect(pill.getAttribute("aria-hidden")).toBe("true");
	expect(pill.hidden).toBe(false);
	// Dark is 60.25 wide from 2px in; Light starts after it.
	expect(pill.style.transform).toBe("translate(62.25px, 2px)");
	expect(pill.style.width).toBe("70.25px");
	expect(pill.style.height).toBe("24px");
	// The chosen words are the ink, the others ink-3, by the attribute the CSS reads.
	expect([...container.querySelectorAll(".segment")].map((one) => one.getAttribute("aria-pressed"))).toEqual(["false", "true", "false"]);
});

test("first paint places the pill without moving; a new choice slides it there and takes its width", async () => {
	/* Each time the pill was set down with its transition off: data-still put on (it had none before). */
	const stills: string[] = [];
	const watch = new dom.MutationObserver((changes) => {
		for (const change of changes) if (change.attributeName === "data-still" && change.oldValue === null) stills.push("still");
	});
	const { Segmented } = await import("../src/ui/Segmented");
	const draw = (value: string) =>
		act(async () =>
			root.render(
				<Segmented value={value} choices={[{ id: "dark", name: "Dark" }, { id: "light", name: "Light" }, { id: "system", name: "System" }]} label="Theme" onChange={() => {}} />,
			),
		);
	watch.observe(container as never, { subtree: true, attributes: true, attributeOldValue: true, attributeFilter: ["data-still"] });
	await draw("dark");
	await act(async () => {});
	const pill = container.querySelector<HTMLElement>(".segment-pill")!;
	expect(pill.style.transform).toBe("translate(2px, 2px)");
	expect(stills.length).toBeGreaterThan(0);
	expect(pill.hasAttribute("data-still")).toBe(false);
	stills.length = 0;
	await draw("system");
	await act(async () => {});
	expect(pill.style.transform).toBe("translate(132.5px, 2px)");
	expect(pill.style.width).toBe("80.25px");
	// Moved with the transition on: no still placement on the way.
	expect(stills).toEqual([]);
	watch.disconnect();
});

test("a row of tabs or checked speeds drawn as the window's segmented control gets the same pill, and none with nothing chosen", async () => {
	const { SegmentPill } = await import("../src/ui/Segmented");
	await act(async () =>
		root.render(
			<div className="segmented" role="tablist">
				<SegmentPill />
				<button type="button" role="tab" className="segment" aria-selected={false}>
					Open
				</button>
				<button type="button" role="tab" className="segment" aria-selected>
					Closed
				</button>
			</div>,
		),
	);
	const pill = container.querySelector<HTMLElement>(".segment-pill")!;
	expect(pill.style.transform).toBe("translate(62.25px, 2px)");
	await act(async () =>
		root.render(
			<div className="segmented" role="tablist">
				<SegmentPill />
				<button type="button" role="tab" className="segment" aria-selected={false}>
					Open
				</button>
			</div>,
		),
	);
	expect(container.querySelector<HTMLElement>(".segment-pill")!.hidden).toBe(true);
});

test("measured inside a menu still growing from 94%, the pill takes the size it lands at", async () => {
	const { pillPlace } = await import("../src/ui/Segmented");
	const box = document.createElement("div");
	const chosen = document.createElement("div");
	const rect = (left: number, top: number, width: number, height: number) => ({ left, top, width, height }) as DOMRect;
	box.getBoundingClientRect = () => rect(0, 0, 188, 26.32);
	Object.defineProperty(box, "offsetWidth", { value: 200 });
	chosen.getBoundingClientRect = () => rect(56.4, 1.88, 65.8, 22.56);
	const at = pillPlace(box as never, chosen as never);
	expect([at.x, at.y, at.width, at.height].map((one) => Math.round(one * 100) / 100)).toEqual([60, 2, 70, 24]);
});
