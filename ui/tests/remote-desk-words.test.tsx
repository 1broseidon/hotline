import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test";
import type { Root } from "react-dom/client";
import type { Handlers, RemoteKind } from "../src/wire";
import { installDom } from "./dom";

/*
 * A desk on another computer may be a server or another desktop app
 * (task-608): the window names it by the name the rail calls it, never "the
 * server", and says a server's commands only to a server, a desktop app's
 * own page only to a desktop app, and neutral words while it has not said.
 */

const observer = { ResizeObserver: class { observe() {} unobserve() {} disconnect() {} } };
const boot = installDom(observer);
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { Settings } = await import("../src/components/Settings");
const { NewTeammate } = await import("../src/components/NewTeammate");
const { CookieSourcesGroup } = await import("../src/components/settings/CookieSettings");
const { BackupSection } = await import("../src/components/settings/Backup");
const { LOCAL_DESK, replaceDesks, setActiveDesk } = await import("../src/desks");
const { openDeskName, remoteKind } = await import("../src/deskWords");
const { revealLabel } = await import("../src/serverFiles");
const { Wire } = await import("../src/wire");
await boot.teardown();

let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;
/** What the open desk's hello said it is, as the window's Wire reads it. */
let kind: RemoteKind | null;

/* Ids of this file's own, so a name another file's links kept for a desk never reads here. */
const LOCAL = { id: LOCAL_DESK, name: "This computer", kind: "local" as const, origin: "ws://local", token: "t" };
const GRIZZLY = { id: "rw-grizzly", name: "grizzly.example.net", kind: "remote" as const, origin: "ws://grizzly", token: "t", state: "open" as const };

beforeEach(() => {
	({ teardown } = installDom(observer));
	kind = null;
	spyOn(Wire.prototype, "deskKind").mockImplementation(() => kind);
	spyOn(Wire.prototype, "subscribe").mockImplementation(((_target: unknown, handlers: Handlers<unknown, unknown>) => {
		handlers.snapshot([]);
		return () => {};
	}) as InstanceType<typeof Wire>["subscribe"]);
	spyOn(Wire.prototype, "command").mockImplementation((async () => []) as InstanceType<typeof Wire>["command"]);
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
	await act(async () => {
		await new Promise((resolve) => setTimeout(resolve, 0));
	});
}

/** Each row's title and detail, as the page reads top to bottom. */
function rows(): [string, string][] {
	return [...container.querySelectorAll(".set-row")].map((row) => [row.querySelector(".set-row-name")?.textContent ?? "", row.querySelector(".set-row-detail")?.textContent ?? ""]);
}

function groupTitle(): string | null | undefined {
	return container.querySelector(".spine-rule-title")?.textContent;
}

function onGrizzly(said: RemoteKind | null) {
	kind = said;
	replaceDesks([LOCAL, GRIZZLY]);
	setActiveDesk(GRIZZLY.id);
}

describe("files on a desk elsewhere", () => {
	test("are shown on the desk by its short name, a server's and a desktop app's alike", () => {
		for (const said of ["server", "desktop", null] as const) {
			onGrizzly(said);
			expect(openDeskName()).toBe("grizzly");
			expect(revealLabel()).toBe("Show on grizzly");
			expect(revealLabel()).not.toContain("server");
		}
	});

	test("this computer's own desk still reveals in the file manager, and has no kind", () => {
		replaceDesks([LOCAL, GRIZZLY]);
		setActiveDesk(LOCAL.id);
		kind = "server";
		expect(revealLabel()).toBe("Reveal in the file manager");
		expect(remoteKind(LOCAL.id)).toBeNull();
		expect(remoteKind(GRIZZLY.id)).toBe("server");
	});
});

describe("Settings › Connection on a desk elsewhere", () => {
	test("a server's gives the commands to run there, under its name", async () => {
		onGrizzly("server");
		await draw(<Settings section="remote" />);
		expect(groupTitle()).toBe("On grizzly");
		expect(rows().map(([title]) => title)).toEqual(["hotline pair", "hotline devices", "hotline revoke"]);
		expect(container.textContent).not.toMatch(/the server/i);
	});

	test("a desktop app's points to its own Space & Devices page, with no command it does not have", async () => {
		onGrizzly("desktop");
		await draw(<Settings section="remote" />);
		expect(groupTitle()).toBe("On grizzly");
		expect(rows()).toEqual([["Settings › Space & Devices", "Pair or revoke phones"]]);
		expect(container.textContent).not.toContain("hotline pair");
	});

	test("one that has not said what it is only says it is done there", async () => {
		onGrizzly(null);
		await draw(<Settings section="remote" />);
		expect(groupTitle()).toBe("On grizzly");
		expect(rows()).toEqual([["Pair and revoke phones", "Only on that desk"]]);
		expect(container.textContent).not.toMatch(/hotline pair|server/i);
	});
});

describe("Settings › Backup on a desk elsewhere", () => {
	test("a server's gives its two commands; a desktop app's its own Backup page; unknown, neutral words", async () => {
		await draw(<BackupSection remote deskName="grizzly" deskKind="server" />);
		expect(groupTitle()).toBe("Run on grizzly");
		expect(rows().map(([title]) => title)).toEqual(["hotline backup <file>", "hotline restore <file>"]);

		await draw(<BackupSection remote deskName="grizzly" deskKind="desktop" />);
		expect(groupTitle()).toBe("On grizzly");
		expect(rows()).toEqual([["Settings › Backup", "Back up or restore"]]);
		expect(container.textContent).not.toContain("hotline backup");

		await draw(<BackupSection remote deskName="grizzly" deskKind={null} />);
		expect(groupTitle()).toBe("On grizzly");
		expect(rows()).toEqual([["Back up and restore", "Only on that desk"]]);
	});

	test("Settings hands the page what the open desk said it is", async () => {
		onGrizzly("desktop");
		await draw(<Settings section="backup" />);
		expect(rows()).toEqual([["Settings › Backup", "Back up or restore"]]);
		await draw(null);
		onGrizzly("server");
		await draw(<Settings section="backup" />);
		expect(rows().map(([title]) => title)).toEqual(["hotline backup <file>", "hotline restore <file>"]);
	});
});

describe("New teammate's desk picker", () => {
	test("Runs on offers tagged desks by their rail name and explains a missing agent", async () => {
		onGrizzly("desktop");
		const { inOneSpace } = await import("./spaceFixture");
		await inOneSpace();
		spyOn(Wire.prototype, "can").mockImplementation((feature) => feature === "deskTags");
		spyOn(Wire.prototype, "onConnection").mockImplementation((watch) => { watch("open"); return () => {}; });
		spyOn(Wire.prototype, "command").mockImplementation((async (cmd: string) => cmd === "desks.tags" ? { teammates: true } : []) as InstanceType<typeof Wire>["command"]);
		await draw(<NewTeammate models={[]} onCreated={() => {}} onClose={() => {}} onDesk={() => {}} />);
		const picker = container.querySelector<HTMLButtonElement>('button[aria-label="Runs on"]')!;
		expect(picker.textContent).toBe("grizzly");
		await act(async () => picker.click());
		const rows = [...document.querySelectorAll('[role="menuitem"]')].map((one) => one.textContent);
		expect(rows).toHaveLength(2);
		expect(rows[0]).toContain("This computer");
		expect(rows[1]).toContain("grizzly");
		expect(rows[1]).toContain("No agent installed");
		expect(document.body.textContent).not.toContain("Remote");
	});
});

describe("Cookie sources on a desk elsewhere", () => {
	test("a desktop app looks for its browsers as this one does; a server, and one not yet said, wait quietly", async () => {
		spyOn(Wire.prototype, "command").mockImplementation((() => new Promise(() => {})) as InstanceType<typeof Wire>["command"]);
		onGrizzly("desktop");
		await draw(<CookieSourcesGroup />);
		expect(container.textContent).toContain("Looking for browsers…");
		for (const said of ["server", null] as const) {
			await draw(null);
			onGrizzly(said);
			await draw(<CookieSourcesGroup />);
			expect(container.textContent).toBe("");
		}
	});
});
