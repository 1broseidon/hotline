import { afterEach, beforeEach, expect, test } from "bun:test";
import type { Root } from "react-dom/client";
import { installDom } from "./dom";

/*
 * A thread, job or call pane has no name pill, so nothing on it says the desk
 * is away (owner, 2026-12-08: one notice, on the pill). Its Interrupt key must
 * then say when the desk refused it, or a turn that goes on looks stopped.
 */

Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }) } });

let act: typeof import("react").act;
let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;

beforeEach(async () => {
	const installed = installDom({ requestAnimationFrame: () => 0, cancelAnimationFrame: () => {} });
	teardown = installed.teardown;
	Object.assign(globalThis, { ResizeObserver: installed.dom.ResizeObserver });
	act = (await import("react")).act;
	container = document.createElement("div");
	document.body.append(container);
	root = (await import("react-dom/client")).createRoot(container);
});

afterEach(async () => {
	await act(async () => root.unmount());
	await teardown();
});

test("a thread's Interrupt that the desk refuses hands the refusal to its pane, which says it", async () => {
	const { ThreadComposer } = await import("../src/components/thread/ThreadComposer");
	const said: unknown[] = [];
	await act(async () =>
		root.render(
			<ThreadComposer
				thread={{ kind: "side", key: "t1" }}
				name="Ada"
				working
				prompt={async () => null}
				interrupt={() => Promise.reject(new Error("The desk is unreachable. Try again when it reconnects."))}
				onRefused={(error) => said.push(error)}
			/>,
		),
	);
	const interrupt = container.querySelector<HTMLButtonElement>('button[title="Interrupt (Esc)"]');
	if (interrupt === null) throw new Error(`No Interrupt in: ${container.innerHTML}`);
	await act(async () => interrupt.click());
	await act(async () => new Promise((done) => setTimeout(done, 5)));
	expect(said.map((one) => (one as Error).message)).toEqual(["The desk is unreachable. Try again when it reconnects."]);
});
