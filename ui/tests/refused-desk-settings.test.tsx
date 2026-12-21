import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test";
import type { Window } from "happy-dom";
import type { Root } from "react-dom/client";
import type { Handlers } from "../src/wire";
import { installDom } from "./dom";

/*
 * A desk that is away refuses every change. Settings has no notice of the
 * connection, so each control says it where the change was made, and goes
 * back to what the desk still has: none may read as if the change took.
 */

// React and the window's modules read the DOM when they first load, so they load with one in place.
const observer = { ResizeObserver: class { observe() {} unobserve() {} disconnect() {} } };
const boot = installDom(observer);
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { Settings } = await import("../src/components/Settings");
const { ProvidersSection } = await import("../src/components/settings/Providers");
const { LOCAL_DESK, replaceDesks, setActiveDesk } = await import("../src/desks");
const { Wire } = await import("../src/wire");
await boot.teardown();

const AWAY = "Hotline is not connected.";
const LOCAL = { id: LOCAL_DESK, name: "This computer", kind: "local" as const, origin: "ws://local", token: "t" };
const REPOSITORY = "ghcr.io/x/computer";

let dom: Window;
let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;
/** Every command sent, in order, with what it carried. */
let sent: { cmd: string; params: Record<string, unknown> }[];
/** What the room holds when a page opens. */
let room: Record<string, unknown>;
/** The commands the desk refuses, as one that is away does. */
let refusing: Set<string>;
/** What the desk answers to the rest. */
let answers: Record<string, unknown>;

const anthropic = (id: string, label: string) => ({ id, providerId: "anthropic", credentialKind: "api_key", label, revoked: false, createdAt: 0, updatedAt: 0 });

beforeEach(() => {
	({ dom, teardown } = installDom(observer));
	sent = [];
	room = { personName: "Pat", chapterIdleHours: 24, inboxKeepDays: 30, quietTurnsPerHour: 20, computerImage: null };
	refusing = new Set(["settings.update"]);
	answers = {
		"backends.list": [
			{ id: "hotline", name: "Hotline Agent", kind: "hotline", available: true },
			{ id: "claude", name: "Claude Code", kind: "acp", available: true },
		],
		"models.list": [],
		"computer.runtimes": [{ runtime: "docker", state: "ready", rootless: false }],
		"computer.releases": { floor: "v3", repository: REPOSITORY, newest: "v3.2.0", releases: ["v3.2.0"], checkedAt: 1 },
		"providers.list": [{ id: "anthropic", name: "Anthropic", credentialKinds: ["api_key"], modelDiscovery: false, does: ["chat"] }],
		"credential.list": [anthropic("c1", "Anthropic")],
		"models.catalog": [
			{ id: "m1", name: "Model One", enabled: true },
			{ id: "m2", name: "Model Two", enabled: false },
		],
		"capabilities.options": null,
	};
	spyOn(Wire.prototype, "subscribe").mockImplementation(((target: unknown, handlers: Handlers<unknown, unknown>) => {
		if (target === "room") handlers.snapshot(Object.entries(room).map(([id, value]) => ({ kind: "setting", id, value })));
		else handlers.snapshot([]);
		return () => {};
	}) as InstanceType<typeof Wire>["subscribe"]);
	spyOn(Wire.prototype, "command").mockImplementation((async (cmd: string, params: Record<string, unknown>) => {
		sent.push({ cmd, params });
		if (refusing.has(cmd)) throw new Error(AWAY);
		if (cmd === "credential.create") return anthropic("c2", "Anthropic");
		return cmd in answers ? answers[cmd] : [];
	}) as InstanceType<typeof Wire>["command"]);
	replaceDesks([LOCAL]);
	setActiveDesk(LOCAL.id);
	container = document.createElement("div");
	document.body.append(container);
	root = createRoot(container);
});
afterEach(async () => {
	await act(async () => root.unmount());
	replaceDesks([]);
	await teardown();
});

async function settle() {
	await act(async () => {
		await new Promise((resolve) => setTimeout(resolve, 0));
	});
}
async function draw(node: React.ReactNode) {
	await act(async () => root.render(node));
	await settle();
}
async function press(element: Element | null | undefined) {
	if (!element) throw new Error(`Nothing to press: ${container.textContent}`);
	await act(async () => (element as HTMLElement).click());
	await settle();
}
const openRow = (text: string) => [...container.querySelectorAll(".set-open")].find((one) => one.textContent?.includes(text));
const field = (selector: string) => container.querySelector<HTMLInputElement>(selector)!;
/** Types into a field as a person does, then leaves it (as Enter does, or a click elsewhere). */
async function type(input: HTMLInputElement, text: string, leave = true) {
	await act(async () => {
		input.focus();
		Object.getOwnPropertyDescriptor(dom.HTMLInputElement.prototype, "value")!.set!.call(input, text);
		input.dispatchEvent(new window.Event("input", { bubbles: true }));
	});
	if (leave) await act(async () => input.blur());
	await settle();
}
/** Chooses `item` from the picker labelled `label`; the menu opens over the whole document. */
async function pick(label: string, item: string) {
	await press(container.querySelector(`[aria-label="${label}"]`));
	await press([...document.querySelectorAll('[role="menuitem"]')].find((one) => one.textContent?.startsWith(item)));
}
const refusals = () => [...container.querySelectorAll(".refusal-message")].map((one) => one.textContent);
const updates = () => sent.filter((one) => one.cmd === "settings.update").map((one) => one.params["patch"]);

describe("General, with the desk away", () => {
	test("Your name refused shows the name the desk has, and says so on General", async () => {
		await draw(<Settings section="general" />);
		await type(field("#setting-person-name"), "Ada");
		expect(updates()).toEqual([{ personName: "Ada" }]);
		expect(field("#setting-person-name").value).toBe("Pat");
		expect(refusals()).toEqual(["Couldn't save your name"]);
	});

	test("Your name refused as General is left is said on General when it opens again, never on Computer", async () => {
		await draw(<Settings section="general" />);
		await type(field("#setting-person-name"), "Ada", false);
		await draw(<Settings section="computer" />);
		expect(updates()).toEqual([{ personName: "Ada" }]);
		expect(refusals()).toEqual([]);
		await draw(<Settings section="general" />);
		expect(field("#setting-person-name").value).toBe("Pat");
		expect(refusals()).toEqual(["Couldn't save your name"]);
	});

	for (const [title, id, typed, kept, words] of [
		["New chapter after", "#setting-idle", "48", "24", "Couldn't save chapter hours"],
		["Keep closed messages", "#setting-keep-days", "60", "30", "Couldn't save the days"],
		["Pause a teammate after", "#setting-quiet-turns", "40", "20", "Couldn't save the pause"],
	] as const) {
		test(`${title} refused shows the number the desk has, and says so`, async () => {
			await draw(<Settings section="general" />);
			await type(field(id), typed, false);
			expect(updates()).toHaveLength(1);
			expect(field(id).value).toBe(kept);
			expect(refusals()).toEqual([words]);
		});
	}

});

describe("Providers' new teammates, with the desk away", () => {
	test("a default agent refused is said on the Agent page, which still has the agent the desk has", async () => {
		await draw(<Settings section="providers" />);
		await press(openRow("Agent"));
		// An agent of its own is folded under More agents.
		await press([...container.querySelectorAll("button")].find((one) => one.textContent?.startsWith("More agents")));
		const radio = (id: string) => container.querySelector<HTMLInputElement>(`input[data-backend-id="${id}"]`)!;
		await press(radio("claude"));
		expect(updates()).toEqual([{ defaultBackendId: "claude" }]);
		expect(radio("hotline").checked).toBe(true);
		expect(radio("claude").checked).toBe(false);
		expect(refusals()).toEqual(["Couldn't change the agent"]);
	});
});

describe("Computer, with the desk away", () => {
	test("a runtime refused is said on the Runtime page, which still has the runtime the desk has", async () => {
		await draw(<Settings section="computer" />);
		await press(openRow("Runtime"));
		const radios = [...container.querySelectorAll<HTMLInputElement>('input[name="setting-computer-runtime"]')];
		await press(radios[1]);
		expect(updates()).toEqual([{ computerRuntime: "docker" }]);
		expect(radios.map((one) => one.checked)).toEqual([true, false]);
		expect(refusals()).toEqual(["Couldn't change the runtime"]);
	});

	test("a custom image refused shows the image the desk has, and is not sent again on leaving", async () => {
		room["computerImage"] = "my/image:1";
		await draw(<Settings section="computer" />);
		await type(field("#setting-computer-image"), "other/image:2");
		expect(updates()).toEqual([{ computerImage: "other/image:2" }]);
		expect(field("#setting-computer-image").value).toBe("my/image:1");
		expect(refusals()).toEqual(["Couldn't change the image"]);
		await draw(null);
		expect(updates()).toHaveLength(1);
	});

	test("a release picked over a custom image and refused leaves the custom image in its field, and leaving sends nothing", async () => {
		room["computerImage"] = "my/image:1";
		await draw(<Settings section="computer" />);
		await pick("Release", "v3.2.0");
		expect(updates()).toEqual([{ computerImage: `${REPOSITORY}:v3.2.0` }]);
		expect(container.querySelector('[aria-label="Release"]')?.textContent).toBe("Custom image");
		expect(field("#setting-computer-image").value).toBe("my/image:1");
		expect(refusals()).toEqual(["Couldn't change the image"]);
		await draw(null);
		expect(updates()).toHaveLength(1);
	});
});

describe("a provider's page, with the desk away", () => {
	async function openAnthropic() {
		await draw(<ProvidersSection defaultBackendId="hotline" defaultModelId={null} enabledModels={{ anthropic: ["m1"] }} />);
		await press(openRow("Anthropic"));
	}
	const switchFor = (name: string) => container.querySelector<HTMLInputElement>(`input[role="switch"][aria-label="${name}"]`);
	const segment = (name: string) => [...container.querySelectorAll<HTMLButtonElement>(".segment")].find((one) => one.textContent === name)!;

	test("All picked and refused goes back to Chosen, with its switches", async () => {
		await openAnthropic();
		expect(segment("Chosen").getAttribute("aria-pressed")).toBe("true");
		await press(segment("All"));
		expect(updates()).toEqual([{ enabledModels: {} }]);
		expect(segment("Chosen").getAttribute("aria-pressed")).toBe("true");
		expect(switchFor("Model One")?.checked).toBe(true);
		expect(refusals()).toEqual(["Couldn't save the models"]);
	});

	test("a model switched on and refused is off again", async () => {
		await openAnthropic();
		await press(switchFor("Model Two"));
		expect(updates()).toEqual([{ enabledModels: { anthropic: ["m1", "m2"] } }]);
		expect(switchFor("Model Two")?.checked).toBe(false);
		expect(refusals()).toEqual(["Couldn't save the models"]);
	});

	test("Turn all on refused leaves the switches as they were", async () => {
		await openAnthropic();
		await press(container.querySelector('[aria-label="Model list"]'));
		await press([...document.querySelectorAll('[role="menuitem"]')].find((one) => one.textContent?.includes("Turn all on")));
		expect(updates()).toEqual([{ enabledModels: { anthropic: ["m1", "m2"] } }]);
		expect([switchFor("Model One")?.checked, switchFor("Model Two")?.checked]).toEqual([true, false]);
		expect(refusals()).toEqual(["Couldn't save the models"]);
	});

	test("a name refused after its page closed is said on the list, which keeps the name the desk has", async () => {
		refusing.add("credential.rename");
		await draw(<ProvidersSection defaultBackendId="hotline" defaultModelId={null} enabledModels={{}} />);
		await press(openRow("Anthropic"));
		await type(field('input[aria-label="Account name"]'), "Work", false);
		await press(container.querySelector(".set-back"));
		expect(sent.filter((one) => one.cmd === "credential.rename")).toHaveLength(1);
		// The accounts' rows; New teammates' Agent follows them.
		expect([...container.querySelectorAll("section.set-group:first-of-type .set-open .set-row-name")].map((one) => one.textContent)).toEqual(["Anthropic"]);
		expect(refusals()).toEqual(["Couldn't rename the account"]);
	});

	test("a second account the desk would not name is connected, keeps the provider's name, and its page says so", async () => {
		refusing = new Set(["credential.rename"]);
		await draw(<ProvidersSection defaultBackendId="hotline" defaultModelId={null} enabledModels={{}} />);
		await press(container.querySelector(".set-group-head .set-key"));
		await press(openRow("Anthropic"));
		await type(field("#key-secret"), "sk-test", false);
		await press([...container.querySelectorAll("button")].find((one) => one.textContent === "Save key"));
		expect(sent.filter((one) => one.cmd === "credential.rename").map((one) => one.params)).toEqual([{ id: "c2", label: "Anthropic 2" }]);
		// Landed on the new account's page: connected, under the name the desk kept.
		expect(field('input[aria-label="Account name"]').value).toBe("Anthropic");
		expect(refusals()).toEqual(["Couldn't name this account"]);
	});
});
