import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import type { Root } from "react-dom/client";
import { installDom } from "./dom";

let act: typeof import("react").act;
let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;
let shape: { mockRestore(): void } | undefined;

beforeEach(async () => {
	const installed = installDom();
	teardown = installed.teardown;
	Object.assign(globalThis, { ResizeObserver: installed.dom.ResizeObserver, MutationObserver: installed.dom.MutationObserver });
	act = (await import("react")).act;
	container = document.createElement("div");
	container.id = "root";
	document.body.append(container);
	root = (await import("react-dom/client")).createRoot(container);
});
afterEach(async () => {
	await act(async () => root.unmount());
	delete (window as { __hotlineDesk?: unknown }).__hotlineDesk;
	shape?.mockRestore();
	shape = undefined;
	await teardown();
});

/** Where each thing stands in a 1280px window whose menu pane is its last 300px. */
const BOXES: Record<string, [left: number, right: number, top: number]> = {
	"chrome-controls": [1142, 1280, 0],
	"in-menu": [980, 1280, 0],
	"in-conversation": [240, 980, 0],
	"lower-down": [980, 1280, 300],
};

const place = () => {
	for (const el of container.querySelectorAll<HTMLElement>("[data-box], .chrome-controls")) {
		const [left, right, top] = BOXES[el.dataset["box"] ?? "chrome-controls"]!;
		el.getBoundingClientRect = () => ({ left, right, top, bottom: top + 40, width: right - left, height: 40, x: left, y: top, toJSON() {} }) as DOMRect;
	}
};

const mount = async (os: string) => {
	(window as { __hotlineDesk?: unknown }).__hotlineDesk = { platform: os };
	// The shell is not there to say when the window is maximised.
	shape?.mockRestore();
	shape = spyOn(await import("../src/native"), "watchWindowShape").mockImplementation(() => () => {});
	const { FlushChrome } = await import("../src/ui/Titlebar");
	const { Band } = await import("../src/ui/Band");
	const Boxed = ({ box, children }: { box: string; children: React.ReactNode }) => (
		<div
			ref={(el) => {
				const band = el?.querySelector<HTMLElement>(".band");
				if (band != null) band.dataset["box"] = box;
			}}
		>
			<Band>{children}</Band>
		</div>
	);
	await act(async () =>
		root.render(
			<>
				<FlushChrome rail={{ open: true, onToggle() {} }} width={240} search={null} />
				<section className="conversation">
					<Boxed box="in-conversation">
						<button type="button">Keys</button>
					</Boxed>
				</section>
				<aside className="menu-pane">
					<div data-kind="root">
						<Boxed box="in-menu">
							<span />
						</Boxed>
					</div>
					<div data-kind="page">
						<Boxed box="in-menu">
							<button type="button">Back</button>
						</Boxed>
					</div>
					<div data-kind="lower">
						<Boxed box="lower-down">
							<button type="button">Back</button>
						</Boxed>
					</div>
				</aside>
			</>,
		),
	);
	place();
	// The chrome fits at most once a frame; a resize asks it to fit again with the boxes in place.
	await act(async () => {
		window.dispatchEvent(new window.Event("resize"));
		await new Promise((resolve) => setTimeout(resolve, 60));
	});
	const band = (kind: string) => container.querySelector<HTMLElement>(`[data-kind="${kind}"] .band`)!;
	return { root: band("root"), page: band("page"), lower: band("lower"), conversation: container.querySelector<HTMLElement>(".conversation .band")! };
};

test("where the page draws the window's controls, a menu page's row drops below them; the menu's own empty band, a band lower down and the conversation's do not", async () => {
	for (const os of ["linux", "windows"]) {
		const bands = await mount(os);
		expect(bands.page.hasAttribute("data-dropped")).toBe(true);
		// The room is still measured, so nothing else that reads it moves.
		expect(bands.page.style.getPropertyValue("--controls-room")).toBe("138px");
		expect(bands.root.hasAttribute("data-dropped")).toBe(false);
		expect(bands.lower.hasAttribute("data-dropped")).toBe(false);
		expect(bands.conversation.hasAttribute("data-dropped")).toBe(false);
		await act(async () => root.render(null));
	}
});

test("on macOS, where the window draws its own controls at the other corner, nothing drops", async () => {
	const bands = await mount("macos");
	for (const band of Object.values(bands)) expect(band.hasAttribute("data-dropped")).toBe(false);
});
