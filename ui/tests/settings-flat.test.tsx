import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test";
import type { Window } from "happy-dom";
import type { Root } from "react-dom/client";
import type { Handlers } from "../src/wire";
import { installDom } from "./dom";

// React and the window's modules read the DOM when they first load, so they load with one in place.
const observer = { ResizeObserver: class { observe() {} unobserve() {} disconnect() {} } };
const boot = installDom(observer);
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { Settings, SettingsRail } = await import("../src/components/Settings");
const { LOCAL_DESK, replaceDesks, setActiveDesk } = await import("../src/desks");
const { Wire, wire } = await import("../src/wire");
await boot.teardown();

let dom: Window;
let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;

/* Ids of this file's own, so a name another file's links kept for a desk never reads here. */
const LOCAL = { id: LOCAL_DESK, name: "This computer", kind: "local" as const, origin: "ws://local", token: "t" };
const SERVER = { id: "sf-server", name: "s223265.wholesaleinternet.net", kind: "remote" as const, origin: "ws://server", token: "t", state: "open" as const };
const AWAY = { id: "sf-away", name: "beastie.local", kind: "remote" as const, origin: "ws://away", token: "t", state: "unreachable" as const };
const GONE = { id: "sf-gone", name: "old-box", kind: "remote" as const, origin: "ws://gone", token: "t", state: "revoked" as const };

beforeEach(() => {
	({ dom, teardown } = installDom(observer));
	// The shell's door: a desktop window on a Mac, at 0.51.0.
	(dom as unknown as { __hotlineDesk: unknown }).__hotlineDesk = { platform: "macos", origin: "ws://local", token: "t", version: "0.51.0" };
	spyOn(Wire.prototype, "subscribe").mockImplementation(((target: unknown, handlers: Handlers<unknown, unknown>) => {
		if (target === "room") handlers.snapshot([{ kind: "setting", id: "personName", value: "Ada" }]);
		return () => {};
	}) as InstanceType<typeof Wire>["subscribe"]);
	spyOn(wire, "command").mockImplementation((async () => []) as typeof wire.command);
	container = document.createElement("div");
	document.body.append(container);
	root = createRoot(container);
});
afterEach(async () => {
	await act(async () => root.unmount());
	replaceDesks([]);
	await teardown();
});

/** Each group's name on its rule, with where it is kept at the rule's end, if anything is said there. */
function rules(): [string, string | null][] {
	return [...container.querySelectorAll(".flat-group > h3")].map((head) => [
		head.querySelector(".spine-rule-title")?.textContent ?? "",
		head.querySelector(".flat-where")?.textContent?.replace(", kept on ", "") ?? null,
	]);
}

describe("Settings › General is flat", () => {
	test("its groups are ruled labels, not cards", async () => {
		replaceDesks([LOCAL]);
		await act(async () => root.render(<Settings section="general" />));
		expect(container.querySelector(".settings-flat")).not.toBeNull();
		expect(container.querySelector(".grouped")).toBeNull();
		expect(container.querySelector("h3.group-title")).toBeNull();
		expect(rules().map(([title]) => title)).toEqual(["You", "Appearance", "Shortcuts", "New teammates", "Conversations"]);
		// The theme is a segmented control, the one in use pressed.
		const theme = container.querySelector('fieldset.segmented[aria-label="Theme"]')!;
		expect([...theme.querySelectorAll(".segment")].map((one) => one.textContent)).toEqual(["System", "Light", "Dark"]);
		expect(theme.querySelectorAll('.segment[aria-pressed="true"]').length).toBe(1);
		// A number ends its sentence, a real field.
		const hours = container.querySelector<HTMLInputElement>("input#setting-idle.flat-number")!;
		expect(hours.type).toBe("number");
		expect(hours.parentElement?.textContent).toBe("quiet hours");
		// The agent opens as it did, from a row that shows its value and a chevron.
		const agent = container.querySelector<HTMLButtonElement>(".nt-fold-head")!;
		expect(agent.querySelector(".nt-fold-chevron")).not.toBeNull();
		expect(agent.querySelector(".nt-fold-action")).toBeNull();
		await act(async () => agent.click());
		expect(agent.getAttribute("aria-expanded")).toBe("true");
	});

	test("with one desk in the window, no group says where it is kept", async () => {
		replaceDesks([LOCAL]);
		await act(async () => root.render(<Settings section="general" />));
		expect(container.querySelector(".flat-where")).toBeNull();
		expect(rules().every(([, where]) => where === null)).toBe(true);
	});

	test("with another desk, each group says where it is kept: the desk's short name, or this Mac", async () => {
		replaceDesks([LOCAL, SERVER]);
		setActiveDesk(SERVER.id);
		await act(async () => root.render(<Settings section="general" />));
		expect(rules()).toEqual([
			["You", "s223265"],
			["Appearance", "this Mac"],
			["Shortcuts", "this Mac"],
			["New teammates", "s223265"],
			["Conversations", "s223265"],
		]);
		// Your name and the accent are the desk's; the theme is this window's.
		const you = container.querySelectorAll(".flat-group")[0]!;
		expect(you.querySelector("#setting-person-name")).not.toBeNull();
		expect(you.querySelector('fieldset[aria-label="Accent"]')).not.toBeNull();
		expect(container.querySelectorAll(".flat-group")[1]!.querySelector('fieldset[aria-label="Theme"]')).not.toBeNull();
	});

	test("on this computer's own desk, the desk's groups say this Mac too", async () => {
		replaceDesks([LOCAL, SERVER]);
		setActiveDesk(LOCAL.id);
		await act(async () => root.render(<Settings section="general" />));
		expect(new Set(rules().map(([, where]) => where))).toEqual(new Set(["this Mac"]));
	});
});

describe("the desk switcher", () => {
	let opened: string[];
	let added: number;

	async function mount() {
		await act(async () =>
			root.render(
				<SettingsRail section="general" onSection={() => {}} onBack={() => {}} onDesk={(id) => opened.push(id)} onAddDesk={() => added++} />,
			),
		);
	}
	const items = () => [...document.body.querySelectorAll<HTMLButtonElement>('.menu [role="menuitem"]')];

	beforeEach(() => {
		opened = [];
		added = 0;
	});

	test("one desk shows no switcher", async () => {
		replaceDesks([LOCAL]);
		await mount();
		expect(container.querySelector(".desk-switch")).toBeNull();
	});

	test("one quiet line with the short name opens every desk, its state, its version or why not, and Add a desk", async () => {
		spyOn(Wire.prototype, "deskVersion").mockImplementation(function (this: { endpoint: { origin: string } }) {
			return this.endpoint.origin === SERVER.origin ? "0.51.1" : null;
		});
		replaceDesks([LOCAL, SERVER, AWAY, GONE]);
		setActiveDesk(SERVER.id);
		await mount();
		const line = container.querySelector<HTMLButtonElement>(".desk-switch")!;
		// The short name, never the host name.
		expect(line.textContent).toBe("s223265");
		expect(line.getAttribute("aria-haspopup")).toBe("menu");
		expect(line.querySelector(".desk-dot")?.getAttribute("data-state")).toBe("open");
		await act(async () => line.click());
		const rows = items().map((item) => ({
			name: item.querySelector(".menu-item-text")?.textContent,
			state: item.querySelector(".desk-dot")?.getAttribute("data-state") ?? null,
			aside: item.querySelector(".menu-shortcut")?.textContent ?? null,
			ticked: item.querySelector(".menu-item-check svg") !== null,
		}));
		expect(rows).toEqual([
			{ name: "This computer", state: "open", aside: "0.51.0", ticked: false },
			{ name: "s223265", state: "open", aside: "0.51.1", ticked: true },
			{ name: "beastie", state: "unreachable", aside: "can't reach", ticked: false },
			{ name: "old-box", state: "revoked", aside: "revoked", ticked: false },
			{ name: "Add a desk…", state: null, aside: null, ticked: false },
		]);
		await act(async () => items()[2]!.click());
		expect(opened).toEqual([AWAY.id]);
		await act(async () => line.click());
		await act(async () => items()[4]!.click());
		expect(added).toBe(1);
	});

	test("a desk whose version the window was never told shows none", async () => {
		spyOn(Wire.prototype, "deskVersion").mockImplementation(() => null);
		replaceDesks([LOCAL, SERVER]);
		setActiveDesk(LOCAL.id);
		await mount();
		await act(async () => container.querySelector<HTMLButtonElement>(".desk-switch")!.click());
		const server = items()[1]!;
		expect(server.querySelector(".menu-item-text")?.textContent).toBe("s223265");
		expect(server.querySelector(".menu-shortcut")).toBeNull();
		// Choosing the desk already open goes nowhere.
		await act(async () => items()[0]!.click());
		expect(opened).toEqual([]);
	});
});
