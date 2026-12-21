import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import { readFileSync } from "node:fs";
import type { Root } from "react-dom/client";
import type { CapabilityOptions, Credential, Provider, SpeechModel } from "../src/generated/contract";
import type { Handlers } from "../src/wire";
import { installDom } from "./dom";

const observer = { ResizeObserver: class { observe() {} unobserve() {} disconnect() {} } };
const boot = installDom(observer);
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { Settings, SettingsRail } = await import("../src/components/Settings");
const { replaceDesks } = await import("../src/desks");
const { DICTATION_UNAVAILABLE } = await import("../src/voice/dictation");
const { Wire, wire } = await import("../src/wire");
await boot.teardown();

const DESK = { providerId: "local", providerName: "On the desk", onDevice: true, cost: "free" };

/** The desk's catalogue: Parakeet and the desk's voice installed, Whisper offered. */
function catalogue(): SpeechModel[] {
	const base = { credit: "", licenceUrl: "https://example.com/licence", downloadBytes: 0, diskBytes: 0 };
	return [
		{ ...base, id: "parakeet-tdt-0.6b-v3", name: "Parakeet", detail: "25 European languages", diskBytes: 670_000_000, credit: "NVIDIA Parakeet TDT 0.6B v3, CC BY 4.0", state: "installed" },
		{ ...base, id: "whisper-large-v3-turbo", name: "Whisper", detail: "99 languages, slower", downloadBytes: 1_040_000_000, state: "available" },
		{ ...base, id: "phonon-31m-en", name: "Phonon", detail: "Speaks English", diskBytes: 66_000_000, credit: "Gradium Phonon 31M English, Apache 2.0", state: "installed" },
	];
}

function capabilities(): CapabilityOptions {
	return {
		images: { options: [{ providerId: "openai", providerName: "OpenAI", models: [{ id: "gpt-image-1" }] }] },
		stt: {
			automatic: { providerId: "local", providerName: "On the desk", modelId: "parakeet-tdt-0.6b-v3" },
			options: [{ ...DESK, models: [{ id: "parakeet-tdt-0.6b-v3", label: "Parakeet TDT 0.6B" }] }],
		},
		tts: {
			automatic: { providerId: "local", providerName: "On the desk", modelId: "phonon-31m-en" },
			options: [{ ...DESK, models: [{ id: "phonon-31m-en", label: "Phonon", voices: ["Edwin"] }] }],
		},
		dispatcher: { options: [{ providerId: "openai", providerName: "OpenAI", models: [{ id: "gpt-5-mini" }] }] },
		spending: { budgets: [] },
		deviceName: "this computer",
	};
}

const credential: Credential = { id: "one", providerId: "openai", credentialKind: "api_key", label: "OpenAI", revoked: false, createdAt: 1, updatedAt: 1 };
const providers: Provider[] = [{ id: "openai", name: "OpenAI", credentialKinds: ["api_key"], modelDiscovery: false, does: ["chat"] }];

let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;
let desks = 0;
let models: SpeechModel[];
let asked: { cmd: string; params: unknown }[];

beforeEach(() => {
	({ teardown } = installDom(observer));
	models = catalogue();
	asked = [];
	spyOn(Wire.prototype, "subscribe").mockImplementation(((target: unknown, handlers: Handlers<unknown, unknown>) => {
		if (target === "room") handlers.snapshot([{ kind: "setting", id: "voice", value: { front: { provider: "turn-by-turn" }, listenFor: ["Ophelia"] } }]);
		return () => {};
	}) as InstanceType<typeof Wire>["subscribe"]);
	spyOn(wire, "command").mockImplementation((async (cmd: string, params: unknown) => {
		asked.push({ cmd, params });
		const id = (params as { modelId?: string }).modelId;
		if (cmd === "voice.model_install") models = models.map((one) => (one.id === id ? { ...one, state: "downloading", receivedBytes: 0 } : one));
		if (cmd === "voice.model_cancel") models = models.map((one) => (one.id === id ? { ...one, state: "available" } : one));
		if (cmd === "voice.model_remove") models = models.map((one) => (one.id === id ? { ...one, state: "available" } : one));
		if (cmd.startsWith("voice.model")) return models;
		if (cmd === "capabilities.options") return capabilities();
		if (cmd === "credential.list") return [credential];
		if (cmd === "providers.list") return providers;
		if (cmd === "backends.list" || cmd === "models.list") return [];
		return {};
	}) as typeof wire.command);
	// A desk of its own for each test, so each starts from its own room.
	replaceDesks([{ id: `settings-voice-${++desks}`, kind: "local", name: "Test", origin: "ws://localhost", token: "test" }]);
	container = document.createElement("div");
	document.body.append(container);
	root = createRoot(container);
});

afterEach(async () => {
	await act(async () => root.unmount());
	replaceDesks([]);
	await teardown();
});

async function draw(node: React.ReactNode) {
	await act(async () => root.render(node));
	await act(async () => { await new Promise((resolve) => setTimeout(resolve, 0)); });
}
const settle = () => act(async () => { await new Promise((resolve) => setTimeout(resolve, 0)); });
const heading = () => container.querySelector("h2")?.textContent;
const groupTitles = () => [...container.querySelectorAll(".set-group h3 .set-group-title")].map((node) => node.textContent);
/** Each row's title, without the mono tag beside it. */
const rows = () => [...container.querySelectorAll(".set-row-name")].map((node) => node.textContent);
const button = (name: string) =>
	[...container.querySelectorAll<HTMLButtonElement>("button")].find((node) => node.getAttribute("aria-label") === name || (node.textContent ?? "").startsWith(name));
/** A row's "…" opens a menu of its actions over the whole document. */
const menuItem = async (more: string, item: string) => {
	await act(async () => button(more)!.click());
	return [...document.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')].find((node) => node.textContent?.startsWith(item))!;
};
const allModels = () => [...container.querySelectorAll<HTMLButtonElement>(".set-open")].find((node) => node.textContent?.startsWith("All models"))!;

test("the rail lists Voice directly after Providers", async () => {
	await draw(<SettingsRail section="voice" onSection={() => {}} onBack={() => {}} />);
	const names = [...container.querySelectorAll(".set-rail-item")].map((node) => node.textContent);
	expect(names.slice(names.indexOf("Providers"), names.indexOf("Providers") + 2)).toEqual(["Providers", "Voice"]);
	expect(container.querySelector('.set-rail-item[aria-current="true"]')?.textContent).toBe("Voice");
});

test("Voice holds every call setting in today's order as one group, then the desk's models as a group", async () => {
	await draw(<Settings section="voice" />);
	expect(heading()).toBe("Voice");
	expect(groupTitles()).toEqual(["Calls", "Voice models"]);
	expect(rows()).toEqual(["Model", "Transcription", "Speech", "Call assistant", "Fill the pause", "Words to listen for", "Parakeet", "Phonon", "All models"]);
	// No cards: each installed model is a row that opens the models page, and the group counts them.
	expect(container.querySelectorAll(".grouped").length).toBe(0);
	expect(allModels().querySelector(".set-slot")).not.toBeNull();
	const group = [...container.querySelectorAll(".set-group")].find((node) => node.querySelector(".set-group-title")?.textContent === "Voice models")!;
	expect(group.querySelector(".set-group-count")).toBeNull();
	expect(container.textContent).not.toContain("Models on the desk");
});

test("the models page lists the desk's voice under Speech and Parakeet under Transcription, and goes back to Voice", async () => {
	await draw(<Settings section="voice" />);
	await act(async () => allModels().click());
	expect(heading()).toBe("Voice models");
	expect(groupTitles()).toEqual(["Installed", "Available"]);
	expect(container.querySelector(".set-meta")?.textContent).toBe("2 installed · 736 MB");
	const tagOf = (name: string) =>
		[...container.querySelectorAll(".set-row-title")].find((node) => node.querySelector(".set-row-name")?.textContent === name)?.querySelector(".set-tag")?.textContent;
	expect(tagOf("Phonon")).toBe("speech");
	expect(tagOf("Parakeet")).toBe("transcription");
	expect(tagOf("Whisper")).toBe("transcription");
	const details = [...container.querySelectorAll(".set-row-detail")].map((node) => node.textContent);
	expect(details).toEqual(["25 European languages · Used for calls", "Speaks English · Used for calls", "99 languages, slower"]);
	// Credits wait behind each installed model's "…", with its licence.
	expect(document.body.textContent).not.toContain("NVIDIA Parakeet TDT 0.6B v3, CC BY 4.0");
	const licence = await menuItem("More for Parakeet", "Licence");
	expect(licence.textContent).toContain("NVIDIA Parakeet TDT 0.6B v3, CC BY 4.0");
	await act(async () => document.body.dispatchEvent(new window.KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
	await act(async () => container.querySelector<HTMLButtonElement>(".set-back")!.click());
	expect(heading()).toBe("Voice");
});

test("download, cancel and remove work from the models page, and the row follows", async () => {
	await draw(<Settings section="voice" />);
	await act(async () => allModels().click());
	await act(async () => button("Download Whisper, 1.0 GB")!.click());
	await settle();
	expect(asked.at(-1)).toEqual({ cmd: "voice.model_install", params: { modelId: "whisper-large-v3-turbo" } });
	expect(container.querySelector('[role="progressbar"]')?.getAttribute("aria-label")).toBe("Downloading Whisper");
	expect(container.textContent).toContain("Downloading 1 MB of 1.0 GB");
	await act(async () => button("Stop downloading Whisper")!.click());
	await settle();
	expect(asked.at(-1)).toEqual({ cmd: "voice.model_cancel", params: { modelId: "whisper-large-v3-turbo" } });
	expect(container.querySelector('[role="progressbar"]')).toBeNull();
	const before = asked.filter((one) => one.cmd === "capabilities.options").length;
	// Remove is asked again in place before it goes.
	const remove = await menuItem("More for Phonon", "Remove");
	await act(async () => remove.click());
	expect(asked.some((one) => one.cmd === "voice.model_remove")).toBe(false);
	await act(async () => container.querySelector<HTMLButtonElement>(".set-confirm .set-danger")!.click());
	await settle();
	expect(asked.filter((one) => one.cmd.startsWith("voice.model_")).at(-1)).toEqual({ cmd: "voice.model_remove", params: { modelId: "phonon-31m-en" } });
	// What is installed changed, so what can speak is asked again; the removed voice is offered again, still as Speech.
	expect(asked.filter((one) => one.cmd === "capabilities.options").length).toBe(before + 1);
	const available = [...container.querySelectorAll("section.set-group")].find((node) => node.querySelector(".set-group-title")?.textContent === "Available")!;
	expect(available.textContent).toContain("Phononspeech");
	await act(async () => container.querySelector<HTMLButtonElement>(".set-back")!.click());
	expect(rows()).toContain("Parakeet");
	expect(rows()).not.toContain("Phonon");
});

test("Providers keeps its accounts, what new teammates start with, Images and Budgets, and nothing about calls or the desk's models", async () => {
	await draw(<Settings section="providers" />);
	expect(heading()).toBe("Providers");
	expect(groupTitles()).toEqual(["Accounts", "New teammates", "Use and spending"]);
	expect(rows()).toContain("OpenAI");
	expect(rows()).toContain("Image model");
	for (const gone of ["Calls", "Transcription", "Speech", "Call assistant", "Fill the pause", "Words to listen for", "Models on the desk", "Voice models"]) {
		expect(container.textContent).not.toContain(gone);
	}
	expect(asked.some((one) => one.cmd === "voice.models")).toBe(false);
});

test("what pointed at the call settings under Providers points at Voice", () => {
	expect(DICTATION_UNAVAILABLE).toBe("Dictation isn't available yet. Download a speech model for the desk in Settings › Voice.");
});

test("a lone row keeps its card only when it opens a page, outside the flat settings", () => {
	const css = readFileSync(new URL("../src/index.css", import.meta.url), "utf8");
	expect(css).toContain(".pane-column .grouped:has(> .group-row:only-child:not(.group-row-page))");
});
