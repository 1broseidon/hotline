import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import type { Root } from "react-dom/client";
import { installDom } from "./dom";

Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false }) } });
const { CallBar, DeskCallCard, DeskCallKey } = await import("../src/components/Call");
const { Call } = await import("../src/voice/call");
const { forgetAvatars } = await import("../src/avatars");

let act: typeof import("react").act;
let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;

beforeEach(async () => {
	forgetAvatars();
	({ teardown } = installDom());
	act = (await import("react")).act;
	const { createRoot } = await import("react-dom/client");
	container = document.createElement("div");
	document.body.append(container);
	root = createRoot(container);
});

afterEach(async () => {
	await act(async () => root.unmount());
	forgetAvatars();
	await teardown();
});

describe("the call strip's identity", () => {
	test("a direct call names its chosen teammate in words, with no face to fetch", async () => {
		const reads: Record<string, unknown>[] = [];
		const call = new Call({
			command: async (_cmd, params) => {
				reads.push(params);
				return null;
			},
			subscribe: () => () => {},
		}, () => "Mack", undefined, undefined, { deskId: "desk-a", target: { personaId: "mack", name: "Mack", avatarHash: "mack-call-face" } });
		let opened = "";
		await act(async () => {
			root.render(<CallBar call={call} names={() => "Someone on another desk"} roster={[]} onOpenTeammate={(id) => (opened = id)} />);
		});
		await act(async () => { await new Promise((resolve) => setTimeout(resolve, 0)); });
		expect(container.querySelector("section")?.getAttribute("aria-label")).toBe("Call with Mack");
		expect(container.querySelector(".call-bar-status")?.textContent).toBe("MackCalling");
		expect(container.querySelector(".avatar")).toBeNull();
		expect(reads).toEqual([]);
		// The name opens their conversation.
		await act(async () => container.querySelector<HTMLButtonElement>("button.call-bar-name")?.click());
		expect(opened).toBe("mack");
	});

	test("a desk call keeps the desk identity instead of borrowing the selected teammate", async () => {
		const call = new Call({ command: async () => null, subscribe: () => () => {} });
		await act(async () => root.render(<CallBar call={call} names={() => "Mack"} roster={[]} onOpenTeammate={() => {}} />));
		expect(container.querySelector("section")?.getAttribute("aria-label")).toBe("Call with the desk");
		expect(container.querySelector(".avatar")).toBeNull();
		expect(container.querySelector(".call-bar-name")?.textContent).toBe("Desk");
		expect(container.querySelector("button.call-bar-name")).toBeNull();
		expect(container.textContent).not.toContain("Mack");
	});

	test("under the teammate's own band it leaves the name to the band, and atop another pane it says it", async () => {
		const call = new Call({ command: async () => null, subscribe: () => () => {} }, () => "Mack", undefined, undefined, { target: { personaId: "mack", name: "Mack" } });
		await act(async () => root.render(<CallBar call={call} names={() => "Mack"} roster={[]} onOpenTeammate={() => {}} bare />));
		expect(container.querySelector(".call-bar-name")).toBeNull();
		expect(container.querySelector(".call-bar-status")?.textContent).toBe("Calling");
		expect(container.querySelector('[aria-label="Hang up"]')).not.toBeNull();
		await act(async () => root.render(<CallBar call={call} names={() => "Mack"} roster={[]} onOpenTeammate={() => {}} />));
		expect(container.querySelector(".call-bar-name")?.textContent).toBe("Mack");
		// Dialling, the voice and the clock have nothing to show yet.
		expect(container.querySelector(".call-voice")).toBeNull();
		expect(container.querySelector(".call-bar-clock")).toBeNull();
		// Live, it holds and hangs up, and does not fold.
		expect(container.querySelector('[aria-label="Hang up"]')).not.toBeNull();
		expect(container.querySelector("section")?.hasAttribute("data-folding")).toBe(false);
	});

	test("its transcript key opens what was said under it, labelled, and closes it again", async () => {
		const call = new Call({ command: async () => null, subscribe: () => () => {} }, () => "Mack", undefined, undefined, { target: { personaId: "mack", name: "Mack" } });
		await act(async () => root.render(<CallBar call={call} names={() => "Mack"} roster={[]} onOpenTeammate={() => {}} bare />));
		const key = container.querySelector<HTMLButtonElement>('[aria-label="What was said"]');
		expect(key?.getAttribute("aria-pressed")).toBe("false");
		expect(key?.title).toBe("What was said");
		expect(container.querySelector(".call-transcript")).toBeNull();
		await act(async () => key?.click());
		expect(key?.getAttribute("aria-pressed")).toBe("true");
		expect(key?.title).toBe("Hide what was said");
		expect(container.querySelector(".call-said-label")?.textContent).toBe("What was said");
		expect(container.querySelector(".call-transcript")?.textContent).toBe("Nothing said yet.");
		await act(async () => key?.click());
		expect(container.querySelector(".call-said")).toBeNull();
	});
});

describe("a call to the desk, over the rail's dock", () => {
	test("is the call's card, and in the faces-only rail the ringed handset over Hang up", async () => {
		const desk = new Call({ command: async () => null, subscribe: () => () => {} });
		await act(async () => root.render(<DeskCallCard call={desk} roster={[]} compact={false} />));
		expect(container.querySelector(".desk-call .call-bar-status")?.textContent).toBe("DeskCalling");
		expect(container.querySelector('[aria-label="What was said"]')).not.toBeNull();
		expect(container.querySelector('[aria-label="Hang up"]')).not.toBeNull();
		await act(async () => root.render(<DeskCallCard call={desk} roster={[]} compact />));
		expect(container.querySelector(".desk-call-compact .desk-call-mark")).not.toBeNull();
		expect(container.querySelector(".desk-call-compact .call-bar-status")).toBeNull();
	});
});

describe("the desk's call key", () => {
	test("calls the desk at rest", async () => {
		let called = 0;
		await act(async () => root.render(<DeskCallKey call={null} available onCall={() => called++} />));
		const key = container.querySelector<HTMLButtonElement>('[aria-label="Call the desk"]');
		expect(key?.disabled).toBe(false);
		await act(async () => key?.click());
		expect(called).toBe(1);
	});

	test("waits, disabled, while a teammate is on the line; is absent where the desk cannot talk", async () => {
		const teammate = new Call({ command: async () => null, subscribe: () => () => {} }, () => "Mack", undefined, undefined, { target: { personaId: "mack", name: "Mack" } });
		await act(async () => root.render(<DeskCallKey call={teammate} available onCall={() => {}} />));
		const key = container.querySelector<HTMLButtonElement>('[aria-label="Call the desk"]');
		expect(key?.disabled).toBe(true);
		expect(key?.title).toBe("On a call with Mack");
		await act(async () => root.render(<DeskCallKey call={null} available={false} onCall={() => {}} />));
		expect(container.querySelector(".desk-call-key")).toBeNull();
	});

	test("is green on a call to the desk, and hangs it up", async () => {
		const desk = new Call({ command: async () => null, subscribe: () => () => {} });
		await act(async () => root.render(<DeskCallKey call={desk} available onCall={() => {}} />));
		const key = container.querySelector<HTMLButtonElement>(".desk-call-key");
		expect(key?.hasAttribute("data-on")).toBe(true);
		expect(key?.getAttribute("aria-label")).toBe("Hang up on the desk");
	});
});

describe("a call's trouble", () => {
	test("is named in two or three words, with the whole sentence behind its info key", async () => {
		const { troubleWords } = await import("../src/components/Call");
		expect(troubleWords("No microphone found. Connect one or pick it in your computer's sound settings, then try again.")).toBe("No microphone");
		expect(troubleWords("The microphone is busy or not working. If another app is using it, close it, then try again.")).toBe("Microphone busy");
		expect(troubleWords("Hotline can't use the microphone. Turn it on for Hotline in System Settings › Privacy & Security › Microphone, then try again.")).toBe("Microphone blocked");
		expect(troubleWords("Hotline can't hear the microphone any more. Call again when it's back.")).toBe("Microphone lost");
		expect(troubleWords("This desk needs an update before it can call a teammate directly.")).toBe("Desk needs update");
		expect(troubleWords("Hotline hears your voice but no words. Allow Hotline under Speech Recognition in System Settings › Privacy & Security.")).toBe("No words heard");
		expect(troubleWords("Something nobody planned for.")).toBe("Call failed");
		for (const words of ["No microphone", "Microphone busy", "Desk needs update", "Call failed"]) expect(words.split(" ").length).toBeLessThanOrEqual(3);
	});
});
