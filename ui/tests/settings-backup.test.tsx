import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test";
import type { Window } from "happy-dom";
import type { Root } from "react-dom/client";
import type { BackupMade, BackupStatus, BackupSummary } from "../src/generated/contract";
import type { Handlers } from "../src/wire";
import { installDom } from "./dom";

const observer = { ResizeObserver: class { observe() {} unobserve() {} disconnect() {} } };
const boot = installDom(observer);
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { BackupSection } = await import("../src/components/settings/Backup");
const { Settings, SettingsRail } = await import("../src/components/Settings");
const { LOCAL_DESK, replaceDesks, setActiveDesk } = await import("../src/desks");
const { Wire } = await import("../src/wire");
await boot.teardown();

type Shell = import("../src/components/settings/Backup").BackupShell;

let dom: Window;
let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;
/** Each command the page sent, and the desk it went to (by its origin). */
let sent: { cmd: string; params: unknown; to: string }[];
let answers: Record<string, (params: unknown) => unknown>;
let calls: string[];
let shell: Shell;

const LOCAL = { id: LOCAL_DESK, name: "This computer", kind: "local" as const, origin: "ws://local", token: "t" };
const SERVER = { id: "bk-server", name: "s223265.wholesaleinternet.net", kind: "remote" as const, origin: "ws://server", token: "t", state: "open" as const };

const SUMMARY: BackupSummary = {
	deskName: "beastie",
	createdAt: Date.UTC(2026, 11, 1, 9, 30),
	appVersion: "0.50.3",
	teammates: 3,
	conversations: 3,
	threads: 1,
	schedules: 2,
	skills: 0,
	toolSources: 1,
	inboundSources: 0,
	files: 12,
	bytes: 2_500_000,
	programs: ["github-mcp"],
	digest: "abc123",
	madeHere: true,
	lostHere: [],
};
const MADE: BackupMade = { path: "/Users/g/Backups/Hotline-backup-beastie.hotlinebackup", size: 900_000, summary: SUMMARY, leftOut: [] };

beforeEach(() => {
	({ dom, teardown } = installDom(observer));
	(dom as unknown as { __hotlineDesk: unknown }).__hotlineDesk = { platform: "macos", origin: "ws://local", token: "t", version: "0.51.0" };
	spyOn(Wire.prototype, "subscribe").mockImplementation(((_target: unknown, handlers: Handlers<unknown, unknown>) => {
		handlers.snapshot([]);
		return () => {};
	}) as InstanceType<typeof Wire>["subscribe"]);
	sent = [];
	calls = [];
	answers = { "backup.status": () => ({}) };
	// The page asks this computer's desk by its own wire, whichever desk is open, so every wire answers here.
	replaceDesks([LOCAL]);
	spyOn(Wire.prototype, "command").mockImplementation((async function (this: { endpoint: { origin: string } }, cmd: string, params: unknown) {
		sent.push({ cmd, params, to: this.endpoint.origin });
		const answer = answers[cmd];
		if (answer === undefined) return [];
		return answer(params);
	}) as unknown as InstanceType<typeof Wire>["command"]);
	shell = {
		chooseDestination: async () => {
			calls.push("save dialog");
			return "/Users/g/Backups/Hotline-backup-beastie.hotlinebackup";
		},
		pickFile: async () => {
			calls.push("pick");
			return "/Users/g/Backups/old.hotlinebackup";
		},
		restore: async (path, digest) => {
			calls.push(`restore ${path} ${digest}`);
		},
		reveal: async (path) => {
			calls.push(`reveal ${path}`);
		},
	};
	container = document.createElement("div");
	document.body.append(container);
	root = createRoot(container);
});

afterEach(async () => {
	await act(async () => root.unmount());
	replaceDesks([]);
	await teardown();
});

const settle = () =>
	act(async () => {
		await new Promise((resolve) => setTimeout(resolve, 0));
	});

/** The row whose title is `title`, with what follows it in its group. */
function row(title: string): HTMLElement | undefined {
	return [...container.querySelectorAll<HTMLElement>(".set-row")].find((one) => one.querySelector(".set-row-name")?.textContent === title);
}

function button(text: string): HTMLButtonElement {
	const found = [...container.querySelectorAll("button")].find((one) => one.textContent === text);
	if (found === undefined) throw new Error(`No ${text} button in: ${container.textContent}`);
	return found;
}

async function mount(remote = false) {
	await act(async () => root.render(<BackupSection remote={remote} deskName="s223265" shell={shell} />));
	await settle();
}

describe("Settings › Backup", () => {
	test("replaces Import in the rail on its own glyph, and nothing says Toad or an earlier edition", async () => {
		replaceDesks([LOCAL]);
		await act(async () => root.render(<SettingsRail section="backup" onSection={() => {}} onBack={() => {}} />));
		const items = [...container.querySelectorAll(".set-rail-item")];
		const backup = items.find((one) => one.textContent === "Backup")!;
		expect(backup.querySelector("svg")).not.toBeNull();
		expect(items.map((one) => one.textContent)).not.toContain("Import");
		await act(async () => root.render(<Settings section="backup" />));
		await settle();
		expect(container.querySelector(".set-pane .set-head h2.set-title")?.textContent).toBe("Backup");
		expect(container.textContent).not.toMatch(/toad|earlier edition|previous edition/i);
		expect([...container.querySelectorAll("section.set-group .set-group-title")].map((one) => one.textContent)).toEqual(["Back up", "Restore"]);
		expect(container.querySelector(".set-docs")?.textContent).toBe("Docs ↗");
	});

	test("backing up asks where in the save dialog, makes the file there and shows it", async () => {
		answers["backup.create"] = () => MADE;
		await mount();
		expect(row("Saved")).toBeUndefined();
		expect(container.querySelector(".set-meta")?.textContent).toBe("No backup yet");
		await act(async () => button("Back up").click());
		await settle();
		expect(calls).toEqual(["save dialog"]);
		expect(sent.find((one) => one.cmd === "backup.create")?.params).toEqual({ path: MADE.path });
		const saved = row("Saved")!;
		// The file's name is the second line, in mono; never the title.
		expect(saved.querySelector(".set-row-detail .set-mono")?.textContent).toBe("Hotline-backup-beastie.hotlinebackup");
		expect(saved.querySelector(".set-value[data-mono]")?.textContent).toBe("Dec 1 · 900 KB");
		expect(container.querySelector(".set-meta")?.textContent).toBe("Last backup Dec 1");
		await act(async () => button("Reveal").click());
		expect(calls).toContain(`reveal ${MADE.path}`);
	});

	test("what a backup left out is named, and Show opens the rest", async () => {
		answers["backup.create"] = () => ({ ...MADE, leftOut: ["workspaces/ada/node_modules/.bin/vite (a link)", "workspaces/kit/aux.txt (a Windows name)"] });
		await mount();
		await act(async () => button("Back up").click());
		await settle();
		const left = row("Left out")!;
		expect(left.querySelector(".set-row-detail")?.textContent).toBe("workspaces/ada/node_modules/.bin/vite (a link)");
		expect(left.querySelector(".set-value")?.textContent).toBe("2");
		await act(async () => button("Show").click());
		expect([...container.querySelectorAll(".set-list li")].map((one) => one.textContent)).toEqual(["workspaces/ada/node_modules/.bin/vite (a link)", "workspaces/kit/aux.txt (a Windows name)"]);
	});

	test("a dismissed save dialog makes nothing", async () => {
		shell.chooseDestination = async () => null;
		await mount();
		await act(async () => button("Back up").click());
		await settle();
		expect(sent.some((one) => one.cmd === "backup.create")).toBe(false);
	});

	test("the last backup the desk remembers is shown when the page opens", async () => {
		answers["backup.status"] = () => ({ lastBackup: MADE }) satisfies BackupStatus;
		await mount();
		expect(row("Last backup")).toBeDefined();
		expect(container.querySelector(".set-meta")?.textContent).toBe("Last backup Dec 1");
	});

	test("a backup the desk refuses says why", async () => {
		answers["backup.create"] = () => {
			throw new Error("/Users/g/Backups cannot be written: Permission denied");
		};
		await mount();
		await act(async () => button("Back up").click());
		await settle();
		expect(container.textContent).toContain("cannot be written");
		expect(row("Saved")).toBeUndefined();
	});

	test("restoring asks in place: whose backup, what it holds, then the question, and restores only on the explicit yes", async () => {
		answers["backup.inspect"] = () => SUMMARY;
		await mount();
		await act(async () => button("Choose").click());
		await settle();
		expect(sent.find((one) => one.cmd === "backup.inspect")?.params).toEqual({ path: "/Users/g/Backups/old.hotlinebackup" });
		const confirm = container.querySelector<HTMLElement>(".set-callout[data-testid='restore-confirm']")!;
		const first = confirm.querySelector(".set-row")!;
		expect(first.querySelector(".set-row-name")?.textContent).toBe("Backup from beastie");
		expect(first.querySelector(".set-row-detail")?.textContent).toBe("old.hotlinebackup");
		expect(first.querySelector(".set-value")?.textContent).toBe("Dec 1 · 2.5 MB · 0.50.3");
		const counts = [...confirm.querySelectorAll(".set-counts .set-count")].map((one) => `${one.querySelector("dd")?.textContent} ${one.querySelector("dt")?.textContent}`);
		expect(counts).toEqual(["3 teammates", "3 conversations", "1 thread", "2 schedules", "1 tool source", "12 files"]);
		expect(confirm.querySelector("[data-confirm] .set-row-name")?.textContent).toBe("Replace this desk's data?");
		expect(calls).toEqual(["pick"]);

		await act(async () => button("Cancel").click());
		expect(container.querySelector("[data-testid='restore-confirm']")).toBeNull();
		expect(calls).toEqual(["pick"]);

		await act(async () => button("Choose").click());
		await settle();
		await act(async () => button("Restore and restart").click());
		await settle();
		expect(calls).toEqual(["pick", "pick", "restore /Users/g/Backups/old.hotlinebackup abc123"]);
		expect(container.querySelector("[data-confirm] .set-row-name")?.textContent).toBe("Restoring…");
		expect(button("Restore and restart").disabled).toBe(true);
	});

	test("while the file is read the row says so, with its name", async () => {
		answers["backup.inspect"] = () => new Promise(() => {});
		await mount();
		await act(async () => button("Choose").click());
		await settle();
		expect(row("Reading the backup…")?.querySelector(".set-row-detail")?.textContent).toBe("old.hotlinebackup");
	});

	test("a file that is not a backup is refused before any confirmation", async () => {
		answers["backup.inspect"] = () => {
			throw new Error("This is not a Hotline backup that can be restored: its name climbs out of its folder.");
		};
		await mount();
		await act(async () => button("Choose").click());
		await settle();
		expect(container.querySelector("[data-testid='restore-confirm']")).toBeNull();
		expect(container.textContent).toContain("not a Hotline backup");
		expect(button("Choose")).toBeDefined();
	});

	test("a restore the desk refuses keeps the confirmation and says why", async () => {
		answers["backup.inspect"] = () => SUMMARY;
		shell.restore = async () => {
			throw new Error("Teammates are still working. Wait for them to finish or stop their turns, then try again.");
		};
		await mount();
		await act(async () => button("Choose").click());
		await settle();
		await act(async () => button("Restore and restart").click());
		await settle();
		expect(container.textContent).toContain("Teammates are still working");
		expect(button("Restore and restart").disabled).toBe(false);
	});

	test("after a restore, the page says from where and when, and keeps the desk before it", async () => {
		answers["backup.status"] = () =>
			({
				lastRestore: { at: Date.UTC(2026, 11, 4, 10, 0), file: "old.hotlinebackup", summary: SUMMARY, safetyBackup: "/room/backups/Hotline-before-restore.hotlinebackup", madeHere: true },
			}) satisfies BackupStatus;
		await mount();
		expect(row("Restored from beastie")?.querySelector(".set-row-detail")?.textContent).toBe("From this desk");
		expect(container.querySelector(".set-meta")?.textContent).toBe("Restored Dec 4");
		const before = row("Desk before restoring")!;
		expect(before.querySelector(".set-row-detail")?.textContent).toBe("Hotline-before-restore.hotlinebackup");
		await act(async () => button("Reveal").click());
		expect(calls).toContain("reveal /room/backups/Hotline-before-restore.hotlinebackup");
	});

	test("a browser on a served desk gives the two commands to run there, each with Copy", async () => {
		await mount(true);
		const commands = [...container.querySelectorAll("[data-testid='backup-elsewhere'], .set-row")].map((one) => one.querySelector(".set-row-name")?.textContent).filter(Boolean);
		expect(commands).toEqual(["hotline backup <file>", "hotline restore <file>"]);
		expect(container.querySelector(".set-group-title")?.textContent).toBe("Run on s223265");
		expect(container.querySelector(".set-meta")?.textContent).toBe("Made on s223265");
		expect([...container.querySelectorAll("button")].map((one) => one.textContent)).toEqual(["Docs ↗", "Copy", "Copy"]);
		expect(container.querySelector('button[aria-label="Copy hotline backup <file>"]')).not.toBeNull();
		expect(container.querySelector(".group-hint, code, .set-prose")).toBeNull();
		expect(sent).toEqual([]);
	});

	test("Settings backs up this computer's desk whichever desk the rail has chosen, the scope said once", async () => {
		spyOn(Wire.prototype, "deskKind").mockReturnValue("server");
		replaceDesks([LOCAL, SERVER]);
		setActiveDesk(SERVER.id);
		await act(async () => root.render(<Settings section="backup" />));
		await settle();
		// A server chosen in the rail: still this computer's page, asking this computer's desk.
		expect(row("hotline backup <file>")).toBeUndefined();
		expect(button("Back up")).toBeDefined();
		expect(container.querySelector(".set-scope")?.textContent).toBe("Kept on this Mac");
		expect(sent.filter((one) => one.cmd.startsWith("backup.")).map((one) => one.to)).toEqual([LOCAL.origin]);
		await act(async () => setActiveDesk(LOCAL.id));
		await settle();
		expect(row("hotline backup <file>")).toBeUndefined();
		expect(button("Back up")).toBeDefined();
		expect(container.querySelectorAll(".set-scope").length).toBe(1);
		expect(container.querySelector(".set-where")).toBeNull();
	});

	test("the page says a backup is not encrypted and holds no saved keys, nothing longer", async () => {
		await mount();
		expect(row("New backup")?.querySelector(".set-row-detail")?.textContent).toBe("Not encrypted · no saved keys");
		expect(container.textContent).not.toMatch(/no secrets|safe to keep|cloud folder/i);
	});

	test("a file not made on this desk says so on the warn glyph before the yes, in place of its programs", async () => {
		answers["backup.inspect"] = () => ({ ...SUMMARY, madeHere: false });
		await mount();
		await act(async () => button("Choose").click());
		await settle();
		const warning = row("Not made on this desk")!;
		expect(warning.querySelector(".set-glyph")?.getAttribute("data-state")).toBe("warn");
		expect(warning.querySelector(".set-row-detail")?.textContent).toBe("Held · no secrets or folders");
		expect(row("Programs it starts")).toBeUndefined();
		// The yes is still the person's.
		await act(async () => button("Restore and restart").click());
		await settle();
		expect(calls).toContain("restore /Users/g/Backups/old.hotlinebackup abc123");
	});

	test("a file made on this desk names the programs its tool sources start, on a row of their own", async () => {
		answers["backup.inspect"] = () => SUMMARY;
		await mount();
		await act(async () => button("Choose").click());
		await settle();
		expect(row("Not made on this desk")).toBeUndefined();
		const programs = row("Programs it starts")!;
		expect(programs.querySelector(".set-glyph")?.getAttribute("data-state")).toBe("warn");
		expect(programs.querySelector(".set-row-detail")?.textContent).toBe("github-mcp");
		await act(async () => button("Cancel").click());
		answers["backup.inspect"] = () => ({ ...SUMMARY, files: 1284, programs: ["github-mcp", "npx @modelcontextprotocol/server-filesystem", "uvx mcp-sqlite"] });
		await act(async () => button("Choose").click());
		await settle();
		expect(row("Programs it starts")?.querySelector(".set-row-detail")?.textContent).toBe("github-mcp +2 more");
		expect(row("Programs it starts")?.querySelector(".set-value")?.textContent).toBe("3");
		// Thousands parted; each column's numbers as wide as its widest.
		const files = [...container.querySelectorAll<HTMLElement>(".set-count")].find((one) => one.querySelector("dt")?.textContent === "files")!;
		expect(files.querySelector("dd")?.textContent).toBe("1,284");
		expect(files.style.getPropertyValue("--count-width")).toBe("5ch");
		const teammates = [...container.querySelectorAll<HTMLElement>(".set-count")].find((one) => one.querySelector("dt")?.textContent === "teammates")!;
		expect(teammates.style.getPropertyValue("--count-width")).toBe("1ch");
	});

	test("what this desk would lose by restoring is named before the yes", async () => {
		answers["backup.inspect"] = () => ({ ...SUMMARY, lostHere: ["workspaces/ada/node_modules/.bin/vite (a link or a device, not a file)"] });
		await mount();
		await act(async () => button("Choose").click());
		await settle();
		expect(row("Lost by restoring")?.textContent).toContain("node_modules/.bin/vite");
	});

	test("after restoring a file not made here, the page says it came back as data only", async () => {
		answers["backup.status"] = () =>
			({
				lastRestore: { at: Date.UTC(2026, 11, 4, 10, 0), file: "old.hotlinebackup", summary: SUMMARY, safetyBackup: "/room/backups/x.hotlinebackup", madeHere: false },
			}) satisfies BackupStatus;
		await mount();
		expect(row("Restored from beastie")?.querySelector(".set-row-detail")?.textContent).toBe("From another desk");
	});

	test("a restore that failed stands first in the one inset unit, on the red cross, the head saying so in red, its reason under Why", async () => {
		answers["backup.status"] = () =>
			({ lastBackup: MADE, restoreProblem: { at: Date.UTC(2026, 11, 4, 10, 0), message: "A restore found waiting was not made: it has no room stream to restore." } }) satisfies BackupStatus;
		await mount();
		expect(container.querySelector(".set-meta [data-tone='danger']")?.textContent).toBe("Restore failed Dec 4");
		const first = container.querySelector(".set-group .set-callout .set-row")!;
		expect(first.querySelector(".set-row-name")?.textContent).toBe("Restore failed");
		expect(first.querySelector(".set-glyph")?.getAttribute("data-state")).toBe("broken");
		expect(container.textContent).not.toContain("no room stream");
		await act(async () => button("Why").click());
		expect(container.querySelector(".set-why")?.textContent).toContain("no room stream");
	});

	test("a desk held after a restore says so first in the one inset unit, on the amber glyph, and Release releases it", async () => {
		answers["backup.status"] = () => ({ lastBackup: MADE, heldSince: Date.UTC(2026, 11, 4, 10, 0) }) satisfies BackupStatus;
		answers["backup.release"] = () => ({ lastBackup: MADE }) satisfies BackupStatus;
		await mount();
		expect(container.querySelector(".set-meta [data-tone='warn']")?.textContent).toBe("Restored Dec 4 · held");
		const first = container.querySelector(".set-group .set-callout .set-row")!;
		expect(first.querySelector(".set-row-name")?.textContent).toBe("Restored teammates held");
		expect(first.querySelector(".set-glyph")?.getAttribute("data-state")).toBe("warn");
		expect([...first.querySelectorAll("button")].map((one) => one.textContent)).toEqual(["Release"]);
		// The one thing the person must do: the system's primary, not a quiet key.
		expect(first.querySelector("button.set-primary")?.textContent).toBe("Release");
		await act(async () => button("Release").click());
		await settle();
		expect(sent.some((one) => one.cmd === "backup.release")).toBe(true);
		expect(row("Restored teammates held")).toBeUndefined();
		expect(container.querySelector(".set-meta")?.textContent).toBe("Last backup Dec 1");
	});

	test("the page is drawn by the one system: no flat or card markup, one boxed surface only while asking", async () => {
		answers["backup.status"] = () => ({ lastBackup: MADE }) satisfies BackupStatus;
		answers["backup.inspect"] = () => SUMMARY;
		await mount();
		expect(container.querySelector(".settings-flat, .flat-group, .flat-list-row, .grouped, .nt-card")).toBeNull();
		expect(container.querySelector(".set-callout")).toBeNull();
		expect([...container.querySelectorAll(".set-key")].map((key) => key.textContent)).toEqual(["Back up", "Reveal", "Choose"]);
		await act(async () => button("Choose").click());
		await settle();
		expect(container.querySelectorAll(".set-callout").length).toBe(1);
		expect(container.querySelector(".set-danger")?.textContent).toBe("Restore and restart");
	});

	test("held and a failure share the one inset unit, held first, and the head speaks for the hold", async () => {
		answers["backup.status"] = () =>
			({
				lastBackup: MADE,
				heldSince: Date.UTC(2026, 11, 4, 10, 0),
				restoreProblem: { at: Date.UTC(2026, 11, 4, 11, 0), message: "A restore found waiting was not made." },
			}) satisfies BackupStatus;
		await mount();
		const units = container.querySelectorAll(".set-group .set-callout");
		expect(units.length).toBe(1);
		expect([...units[0]!.querySelectorAll(".set-row-name")].map((one) => one.textContent)).toEqual(["Restored teammates held", "Restore failed"]);
		expect(container.querySelector(".set-meta [data-tone='warn']")).not.toBeNull();
	});

	test("in every state, the system's rules hold: one control at rest a row, short words, no period, glyphs only amber or a red cross", async () => {
		answers["backup.status"] = () =>
			({
				lastBackup: MADE,
				heldSince: Date.UTC(2026, 11, 4, 10, 0),
				restoreProblem: { at: Date.UTC(2026, 11, 4, 10, 0), message: "A restore found waiting was not made: it has no room stream to restore." },
				lastRestore: { at: Date.UTC(2026, 11, 4, 9, 0), file: "old.hotlinebackup", summary: SUMMARY, safetyBackup: "/room/backups/x.hotlinebackup", madeHere: false },
			}) satisfies BackupStatus;
		answers["backup.inspect"] = () => ({ ...SUMMARY, madeHere: false, lostHere: ["a (a link)", "b (a link)"] });
		const check = (state: string) => {
			for (const one of container.querySelectorAll(".set-row:not([data-confirm])")) {
				const end = one.querySelector(":scope > .set-end");
				const controls = end === null ? [] : [...end.querySelectorAll("button, input, select, textarea")];
				expect(controls.length, `${state}: ${one.textContent}`).toBeLessThanOrEqual(1);
			}
			for (const title of container.querySelectorAll(".set-row-name")) expect((title.textContent ?? "").trim().split(/\s+/).length, `${state}: ${title.textContent}`).toBeLessThanOrEqual(5);
			for (const key of container.querySelectorAll(".set-key, .set-danger")) expect((key.textContent ?? "").trim().split(/\s+/).length, `${state}: ${key.textContent}`).toBeLessThanOrEqual(3);
			for (const line of container.querySelectorAll(".set-row-detail, .set-meta")) expect((line.textContent ?? "").trim().endsWith("."), `${state}: ${line.textContent}`).toBe(false);
			for (const glyph of container.querySelectorAll(".set-glyph")) expect(["warn", "broken"]).toContain(glyph.getAttribute("data-state")!);
		};
		await mount();
		check("held and failed");
		await act(async () => button("Choose").click());
		await settle();
		check("asking");
		await act(async () => button("Show").click());
		check("asking, list open");
		await mount(true);
		check("remote");
	});

	test("a long file name is cut in its middle, its whole the tooltip", async () => {
		const { middle } = await import("../src/components/settings/Backup");
		const long = "Hotline-backup-Georges-MacBook-Pro-2026-12-04-1801.hotlinebackup";
		const cut = middle(long);
		expect(cut.length).toBe(46);
		expect(cut.startsWith("Hotline-backup-")).toBe(true);
		expect(cut.endsWith("-1801.hotlinebackup")).toBe(true);
		expect(middle("short.hotlinebackup")).toBe("short.hotlinebackup");
	});
});
