import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import type { Window } from "happy-dom";
import type { Root } from "react-dom/client";
import { installDom } from "./dom";

/*
 * A red way out is held, not confirmed (design.md, Motion: hold to confirm;
 * ui/HoldButton.tsx). The hold's time is the stylesheet's --dur-hold, set
 * short here so a test can wait it out.
 */

let dom: Window;
let act: typeof import("react").act;
let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;

beforeEach(async () => {
	({ dom, teardown } = installDom());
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

const wait = (ms: number) => act(async () => new Promise((done) => setTimeout(done, ms)));

async function draw() {
	const { HoldButton } = await import("../src/ui/HoldButton");
	const said: string[] = [];
	await act(async () =>
		root.render(
			<HoldButton done="Left" onHeld={() => said.push("held")} onAsk={() => said.push("asked")}>
				Leave
			</HoldButton>,
		),
	);
	const key = container.querySelector<HTMLButtonElement>("button.hold")!;
	const pointer = (type: string) =>
		act(async () => {
			key.dispatchEvent(new dom.PointerEvent(type, { bubbles: true, cancelable: true, button: 0, pointerId: 1 }) as never);
		});
	return { key, said, pointer };
}

describe("a held way out", () => {
	beforeEach(() => document.documentElement.style.setProperty("--dur-hold", "40ms"));

	test("pressed, it fills and says Keep holding; let go early, it drains and nothing happens", async () => {
		const { key, said, pointer } = await draw();
		expect(key.textContent).toBe("Leave");
		await pointer("pointerdown");
		expect(key.getAttribute("data-hold")).toBe("holding");
		expect(key.textContent).toBe("Keep holding");
		await wait(10);
		await pointer("pointerup");
		expect(key.getAttribute("data-hold")).toBe("rest");
		expect(key.textContent).toBe("Leave");
		// Long past the hold's time, still nothing.
		await wait(80);
		expect(said).toEqual([]);
	});

	test("held to the end, it acts at once, once, and says what happened; the pointer's click after asks nothing", async () => {
		const { key, said, pointer } = await draw();
		await pointer("pointerdown");
		await wait(70);
		expect(said).toEqual(["held"]);
		expect(key.getAttribute("data-hold")).toBe("done");
		expect(key.textContent).toBe("Left");
		await pointer("pointerup");
		await act(async () => {
			key.dispatchEvent(new dom.MouseEvent("click", { bubbles: true, detail: 1 }) as never);
		});
		expect(said).toEqual(["held"]);
	});

	test("a drift off the key is still the hold: the pointer is captured, and only letting go ends it", async () => {
		const { key, said, pointer } = await draw();
		const captured: number[] = [];
		key.setPointerCapture = (id: number) => void captured.push(id);
		await pointer("pointerdown");
		expect(captured).toEqual([1]);
		await pointer("pointerleave");
		expect(key.getAttribute("data-hold")).toBe("holding");
		await wait(70);
		expect(said).toEqual(["held"]);
	});

	test("nothing under the finger opens a context menu", async () => {
		const { key } = await draw();
		const menu = new dom.MouseEvent("contextmenu", { bubbles: true, cancelable: true });
		key.dispatchEvent(menu as never);
		expect(menu.defaultPrevented).toBe(true);
	});
});

describe("without a pointer", () => {
	test("Enter, Space or a screen reader (a click with no count) gets the page's question, and nothing is held", async () => {
		document.documentElement.style.setProperty("--dur-hold", "40ms");
		const { key, said } = await draw();
		await act(async () => key.click());
		expect(said).toEqual(["asked"]);
		expect(key.getAttribute("data-hold")).toBe("rest");
	});

	test("with no time to hold for (no stylesheet), a press asks too, and holding does nothing", async () => {
		document.documentElement.style.removeProperty("--dur-hold");
		const { key, said, pointer } = await draw();
		await pointer("pointerdown");
		expect(key.getAttribute("data-hold")).toBe("rest");
		await act(async () => {
			key.dispatchEvent(new dom.MouseEvent("click", { bubbles: true, detail: 1 }) as never);
		});
		expect(said).toEqual(["asked"]);
	});
});

test("a page's way out (RemoveFoot) holds its bare verb, no ellipsis, and the keyboard still asks in place", async () => {
	document.documentElement.style.setProperty("--dur-hold", "40ms");
	const { RemoveFoot } = await import("../src/components/settings/Rows");
	const done: string[] = [];
	await act(async () => root.render(<RemoveFoot label="Sign out" question="Sign out of Anthropic?" onRemove={() => done.push("out")} />));
	const key = container.querySelector<HTMLButtonElement>(".set-removal button.hold")!;
	expect(key.textContent).toBe("Sign out");
	await act(async () => {
		key.dispatchEvent(new dom.PointerEvent("pointerdown", { bubbles: true, cancelable: true, button: 0, pointerId: 1 }) as never);
	});
	await wait(70);
	expect(done).toEqual(["out"]);
	expect(key.textContent).toBe("Signed out");
	expect(container.querySelector(".set-confirm")).toBeNull();
});
