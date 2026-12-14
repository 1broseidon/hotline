import { afterEach, beforeEach, expect, mock, spyOn, test } from "bun:test";
import { act } from "react";
import type { Root } from "react-dom/client";
import { installDom } from "./dom";

// React decides at load whether this DOM has `input` events, so it loads with one in place.
const boot = installDom();
// The section reads the room only to know when the model list changed; no desk is needed here.
const real = await import("../src/room");
mock.module("../src/room", () => ({ ...real, useModelsRevision: () => 0 }));
const { createRoot } = await import("react-dom/client");
const { GeneralSection } = await import("../src/components/settings/General");
const { wire } = await import("../src/wire");
await boot.teardown();

let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;

beforeEach(() => {
	({ teardown } = installDom());
	spyOn(wire, "command").mockImplementation((async () => []) as typeof wire.command);
	container = document.createElement("div");
	document.body.append(container);
	root = createRoot(container);
});
afterEach(async () => {
	await act(async () => root.unmount());
	await teardown();
});

async function settle() {
	for (let turn = 0; turn < 3; turn++) {
		await act(async () => {
			await new Promise((resolve) => setTimeout(resolve, 5));
		});
	}
}
const press = async (node: HTMLElement | null | undefined) => {
	if (node === null || node === undefined) throw new Error("nothing to press");
	await act(async () => {
		node.click();
	});
	await settle();
};

test("Settings offers when a quiet teammate is archived: never, unless a time is chosen", async () => {
	const chosen: (number | null)[] = [];
	const general = (archiveAfterDays: number | null) => (
		<GeneralSection
			personName=""
			onPersonName={async () => true}
			accent="mint"
			onAccent={() => {}}
			idleHours={8}
			defaultBackendId="hotline"
			defaultModelId={null}
			onIdleHours={async () => true}
			keepDays={30}
			onKeepDays={async () => true}
			quietTurns={20}
			onQuietTurns={async () => true}
			archiveAfterDays={archiveAfterDays}
			onArchiveAfter={(days) => chosen.push(days)}
			linkPreviews
			onLinkPreviews={() => {}}
			onBackend={() => {}}
			onDefaultModel={() => {}}
			onProviders={undefined}
		/>
	);
	const picker = () => container.querySelector<HTMLButtonElement>("[aria-label^='Archive a teammate after']");
	await act(async () => {
		root.render(general(null));
	});
	await settle();
	expect(picker()?.textContent).toContain("Never");
	await act(async () => {
		root.render(general(30));
	});
	await settle();
	expect(picker()?.textContent).toContain("1 month");

	await press(picker());
	const choices = [...document.querySelectorAll<HTMLElement>("[role='menuitem']")];
	expect(choices.map((node) => node.textContent)).toEqual(["Never", "2 weeks", "1 month", "3 months"]);
	await press(choices[3]);
	await press(picker());
	await press([...document.querySelectorAll<HTMLElement>("[role='menuitem']")][0]);
	expect(chosen).toEqual([90, null]);
});
