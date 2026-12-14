import { afterEach, beforeEach, expect, mock, spyOn, test } from "bun:test";
import { act } from "react";
import type { Root } from "react-dom/client";
import { installDom } from "./dom";

// React decides at load whether this DOM has `input` events, so it loads with
// one in place; on its own, with no DOM yet, it would never see the typing.
const boot = installDom();
// The section reads the room only to know when the model list changed; no desk is needed for the name.
const real = await import("../src/room");
mock.module("../src/room", () => ({ ...real, useModelsRevision: () => 0 }));
const { createRoot } = await import("react-dom/client");
const { GeneralSection } = await import("../src/components/settings/General");
const { wire } = await import("../src/wire");
await boot.teardown();

let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;
let saved: string[];
let kept: number[];
let limits: number[];

beforeEach(() => {
	({ teardown } = installDom());
	spyOn(wire, "command").mockImplementation((async () => []) as typeof wire.command);
	saved = [];
	kept = [];
	limits = [];
	container = document.createElement("div");
	document.body.append(container);
	root = createRoot(container);
});
afterEach(async () => {
	await teardown();
});

async function mount(personName: string) {
	await act(async () => {
		root.render(
			<GeneralSection
				personName={personName}
				onPersonName={async (name) => saved.push(name) > 0}
				accent="mint"
				onAccent={() => {}}
				idleHours={24}
				defaultBackendId="hotline"
				defaultModelId={null}
				onIdleHours={async () => true}
				keepDays={30}
				onKeepDays={async (days) => kept.push(days) > 0}
				quietTurns={20}
				onQuietTurns={async (turns) => limits.push(turns) > 0}
				archiveAfterDays={null}
				onArchiveAfter={() => {}}
				linkPreviews
				onLinkPreviews={() => {}}
				onBackend={() => {}}
				onDefaultModel={() => {}}
				onProviders={undefined}
			/>,
		);
	});
}

function type(field: HTMLInputElement, text: string) {
	const setter = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(field), "value")!.set!;
	setter.call(field, text);
	field.dispatchEvent(new window.Event("input", { bubbles: true }));
}

test("a name typed and left by closing Settings, without a blur, is saved", async () => {
	await mount("");
	const field = container.querySelector<HTMLInputElement>("#setting-person-name")!;
	await act(async () => type(field, "  Ada "));
	expect(saved).toEqual([]);
	await act(async () => root.unmount());
	expect(saved).toEqual(["Ada"]);
});

test("leaving with the name unchanged saves nothing", async () => {
	await mount("Ada");
	await act(async () => root.unmount());
	expect(saved).toEqual([]);
});

test("closed messages are kept 30 days by default, and a whole number of days typed is saved", async () => {
	await mount("Ada");
	const field = container.querySelector<HTMLInputElement>("#setting-keep-days")!;
	expect(field.value).toBe("30");
	expect(container.querySelector("label[for=setting-keep-days] .set-row-name")?.textContent).toBe("Keep closed messages");
	// The unit is the row's quiet line; the box stands on the right edge alone.
	expect(container.querySelector("label[for=setting-keep-days] .set-row-detail")?.textContent).toBe("Days after they close");
	await act(async () => type(field, "0"));
	await act(async () => type(field, "7.5"));
	expect(kept).toEqual([]);
	await act(async () => type(field, "60"));
	expect(kept).toEqual([60]);
});

test("a teammate is paused once it works 20 times an hour without you by default, and a whole number typed is saved", async () => {
	await mount("Ada");
	const field = container.querySelector<HTMLInputElement>("#setting-quiet-turns")!;
	expect(field.value).toBe("20");
	expect(container.querySelector("label[for=setting-quiet-turns] .set-row-name")?.textContent).toBe("Pause a teammate after");
	expect(container.querySelector("label[for=setting-quiet-turns] .set-row-detail")?.textContent).toBe("Turns an hour without you");
	await act(async () => type(field, "0"));
	await act(async () => type(field, "2.5"));
	expect(limits).toEqual([]);
	await act(async () => type(field, "40"));
	expect(limits).toEqual([40]);
});
