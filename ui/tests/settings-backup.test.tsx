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
const { Wire, wire } = await import("../src/wire");
await boot.teardown();

type Shell = import("../src/components/settings/Backup").BackupShell;

let dom: Window;
let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;
let sent: { cmd: string; params: unknown }[];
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
	spyOn(wire, "command").mockImplementation((async (cmd: string, params: unknown) => {
		sent.push({ cmd, params });
		const answer = answers[cmd];
		if (answer === undefined) return [];
		return answer(params);
	}) as typeof wire.command);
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
	test("replaces Import in the rail, and nothing says Toad or an earlier edition", async () => {
		replaceDesks([LOCAL]);
		await act(async () => root.render(<SettingsRail section="backup" onSection={() => {}} onBack={() => {}} />));
		const rows = [...container.querySelectorAll(".rail-row")].map((row) => row.textContent);
		expect(rows).toContain("Backup");
		expect(rows).not.toContain("Import");
		await act(async () => root.render(<Settings section="backup" />));
		await settle();
		expect(container.querySelector(".settings-flat")).not.toBeNull();
		expect(container.textContent).not.toMatch(/toad|earlier edition|previous edition/i);
		expect([...container.querySelectorAll(".flat-group .spine-rule-title")].map((one) => one.textContent)).toEqual(["Back up", "Restore"]);
	});

	test("backing up asks where in the save dialog, makes the file there and shows it", async () => {
		answers["backup.create"] = () => MADE;
		await mount();
		expect(container.querySelector('[data-testid="last-backup"]')).toBeNull();
		await act(async () => button("Back up…").click());
		await settle();
		expect(calls).toEqual(["save dialog"]);
		expect(sent.find((one) => one.cmd === "backup.create")?.params).toEqual({ path: MADE.path });
		const last = container.querySelector('[data-testid="last-backup"]')!;
		expect(last.textContent).toContain("Saved");
		expect(last.textContent).toContain("Hotline-backup-beastie.hotlinebackup");
		expect(last.textContent).toContain("879 KB");
		await act(async () => button("Show").click());
		expect(calls).toContain(`reveal ${MADE.path}`);
	});

	test("a dismissed save dialog makes nothing", async () => {
		shell.chooseDestination = async () => null;
		await mount();
		await act(async () => button("Back up…").click());
		await settle();
		expect(sent.some((one) => one.cmd === "backup.create")).toBe(false);
	});

	test("the last backup the desk remembers is shown when the page opens", async () => {
		answers["backup.status"] = () => ({ lastBackup: MADE }) satisfies BackupStatus;
		await mount();
		expect(container.querySelector('[data-testid="last-backup"]')?.textContent).toContain("Last backup");
	});

	test("a backup the desk refuses says why", async () => {
		answers["backup.create"] = () => {
			throw new Error("/Users/g/Backups cannot be written: Permission denied");
		};
		await mount();
		await act(async () => button("Back up…").click());
		await settle();
		expect(container.textContent).toContain("cannot be written");
		expect(container.querySelector('[data-testid="last-backup"]')).toBeNull();
	});

	test("restoring shows what the file holds and what it replaces, and restores only on the explicit yes", async () => {
		answers["backup.inspect"] = () => SUMMARY;
		await mount();
		await act(async () => button("Choose…").click());
		await settle();
		expect(sent.find((one) => one.cmd === "backup.inspect")?.params).toEqual({ path: "/Users/g/Backups/old.hotlinebackup" });
		const confirm = container.querySelector('[data-testid="restore-confirm"]')!;
		expect(confirm.textContent).toContain("old.hotlinebackup");
		expect(confirm.textContent).toContain("From beastie");
		expect(confirm.textContent).toContain("Hotline 0.50.3");
		expect(confirm.textContent).toContain("3 teammates · 3 conversations · 1 thread · 2 schedules");
		expect(confirm.textContent).toContain("github-mcp");
		expect(confirm.textContent).toContain("replaces this desk's teammates, conversations");
		expect(confirm.textContent).toContain("Keys, sign-ins, secrets, paired devices and linked desks stay");
		expect(calls).toEqual(["pick"]);

		await act(async () => button("Cancel").click());
		expect(container.querySelector('[data-testid="restore-confirm"]')).toBeNull();
		expect(calls).toEqual(["pick"]);

		await act(async () => button("Choose…").click());
		await settle();
		await act(async () => button("Restore and restart").click());
		await settle();
		expect(calls).toEqual(["pick", "pick", "restore /Users/g/Backups/old.hotlinebackup abc123"]);
	});

	test("a file that is not a backup is refused before any confirmation", async () => {
		answers["backup.inspect"] = () => {
			throw new Error("This is not a Hotline backup that can be restored: its name climbs out of its folder.");
		};
		await mount();
		await act(async () => button("Choose…").click());
		await settle();
		expect(container.querySelector('[data-testid="restore-confirm"]')).toBeNull();
		expect(container.textContent).toContain("not a Hotline backup");
		expect(button("Choose…")).toBeDefined();
	});

	test("a restore the desk refuses keeps the confirmation and says why", async () => {
		answers["backup.inspect"] = () => SUMMARY;
		shell.restore = async () => {
			throw new Error("Teammates are still working. Wait for them to finish or stop their turns, then try again.");
		};
		await mount();
		await act(async () => button("Choose…").click());
		await settle();
		await act(async () => button("Restore and restart").click());
		await settle();
		expect(container.textContent).toContain("Teammates are still working");
		expect(button("Restore and restart").disabled).toBe(false);
	});

	test("after a restore, the page says what was restored and what is entered again", async () => {
		answers["backup.status"] = () =>
			({
				lastRestore: { at: Date.UTC(2026, 11, 4, 10, 0), file: "old.hotlinebackup", summary: SUMMARY, safetyBackup: "/room/backups/Hotline-before-restore.hotlinebackup", madeHere: true },
			}) satisfies BackupStatus;
		await mount();
		const row = container.querySelector('[data-testid="last-restore"]')!;
		expect(row.textContent).toContain("Restored old.hotlinebackup");
		expect(row.textContent).toContain("entered again");
		expect(row.textContent).toContain("whose provider is not connected waits");
		await act(async () => button("Show").click());
		expect(calls).toContain("reveal /room/backups/Hotline-before-restore.hotlinebackup");
	});

	test("a desk on another computer says to back up there, with no buttons", async () => {
		await mount(true);
		const note = container.querySelector('[data-testid="backup-elsewhere"]')!;
		expect(note.textContent).toContain("runs on s223265");
		expect(note.textContent).toContain("hotline backup");
		expect(note.textContent).toContain("hotline restore <file>");
		expect(container.querySelectorAll("button").length).toBe(0);
		expect(sent).toEqual([]);
	});

	test("Settings routes a remote desk to the note and this computer's desk to the page", async () => {
		replaceDesks([LOCAL, SERVER]);
		setActiveDesk(SERVER.id);
		await act(async () => root.render(<Settings section="backup" />));
		await settle();
		expect(container.querySelector('[data-testid="backup-elsewhere"]')?.textContent).toContain("runs on s223265");
		await act(async () => setActiveDesk(LOCAL.id));
		await settle();
		expect(container.querySelector('[data-testid="backup-elsewhere"]')).toBeNull();
		expect(button("Back up…")).toBeDefined();
	});

	test("the page says a backup is not encrypted and that files go in as they are", async () => {
		await mount();
		expect(container.textContent).toContain("A backup is not encrypted.");
		expect(container.textContent).toContain("teammates' files are in it as they are, including any key written in one");
		expect(container.textContent).not.toMatch(/safe to keep|cloud folder/i);
	});

	test("a file not made on this desk says so before the yes, in place of its programs", async () => {
		answers["backup.inspect"] = () => ({ ...SUMMARY, madeHere: false });
		await mount();
		await act(async () => button("Choose…").click());
		await settle();
		const confirm = container.querySelector('[data-testid="restore-confirm"]')!;
		const warning = confirm.querySelector('[data-testid="not-made-here"]')!;
		expect(warning.textContent).toContain("Not made on this desk");
		expect(warning.textContent).toContain("cannot tell who made it or whether it was changed");
		expect(warning.textContent).toContain("no secrets, granted folders, computer or background work");
		expect(warning.textContent).toContain("schedules come back ended");
		expect(confirm.textContent).not.toContain("Programs it starts");
		// The yes is still the person's.
		await act(async () => button("Restore and restart").click());
		await settle();
		expect(calls).toContain("restore /Users/g/Backups/old.hotlinebackup abc123");
	});

	test("a file made on this desk names the programs its tool sources start", async () => {
		answers["backup.inspect"] = () => SUMMARY;
		await mount();
		await act(async () => button("Choose…").click());
		await settle();
		expect(container.querySelector('[data-testid="not-made-here"]')).toBeNull();
		expect(container.textContent).toContain("Programs it starts");
	});

	test("what this desk would lose by restoring is named before the yes", async () => {
		answers["backup.inspect"] = () => ({ ...SUMMARY, lostHere: ["workspaces/ada/node_modules/.bin/vite (a link or a device, not a file)"] });
		await mount();
		await act(async () => button("Choose…").click());
		await settle();
		const lost = container.querySelector('[data-testid="lost-here"]')!;
		expect(lost.textContent).toContain("Lost by restoring");
		expect(lost.textContent).toContain("node_modules/.bin/vite");
	});

	test("after restoring a file not made here, the page says what to turn back on", async () => {
		answers["backup.status"] = () =>
			({
				lastRestore: { at: Date.UTC(2026, 11, 4, 10, 0), file: "old.hotlinebackup", summary: SUMMARY, safetyBackup: "/room/backups/x.hotlinebackup", madeHere: false },
			}) satisfies BackupStatus;
		await mount();
		const row = container.querySelector('[data-testid="last-restore"]')!;
		expect(row.textContent).toContain("turn back on what you trust");
		expect(row.textContent).toContain("Settings › Tools");
	});

	test("a restore found waiting and not made is said, and the desk is as it was", async () => {
		answers["backup.status"] = () =>
			({ restoreProblem: { at: Date.UTC(2026, 11, 4, 10, 0), message: "A restore found waiting was not made: it has no room stream to restore." } }) satisfies BackupStatus;
		await mount();
		const row = container.querySelector('[data-testid="restore-problem"]')!;
		expect(row.textContent).toContain("Restore not made");
		expect(row.textContent).toContain("no room stream");
		expect(row.textContent).toContain("The desk opened as it was.");
	});

	test("a desk held after a restore says so, and Let them work releases it", async () => {
		answers["backup.status"] = () => ({ heldSince: Date.UTC(2026, 11, 4, 10, 0) }) satisfies BackupStatus;
		answers["backup.release"] = () => ({}) satisfies BackupStatus;
		await mount();
		const held = container.querySelector('[data-testid="held"]')!;
		expect(held.textContent).toContain("Restored teammates are held");
		expect(held.textContent).toContain("A message you send one runs as usual");
		await act(async () => button("Let them work").click());
		await settle();
		expect(sent.some((one) => one.cmd === "backup.release")).toBe(true);
		expect(container.querySelector('[data-testid="held"]')).toBeNull();
	});

	test("the not-made-here warning says teammates come back on Hotline Agent, and claims nothing it cannot hold", async () => {
		answers["backup.inspect"] = () => ({ ...SUMMARY, madeHere: false });
		await mount();
		await act(async () => button("Choose…").click());
		await settle();
		const warning = container.querySelector('[data-testid="not-made-here"]')!.textContent ?? "";
		expect(warning).toContain("on Hotline Agent");
		expect(warning).toContain("new ids");
		expect(warning).toContain("search and spending settings reset");
		expect(warning).toContain("Nothing it brings starts by itself until you let its teammates work");
		expect(warning).not.toContain("working in their own folders only");
	});

	test("the page is drawn with the shared flat rows, no cards", async () => {
		answers["backup.status"] = () => ({ lastBackup: MADE }) satisfies BackupStatus;
		await mount();
		expect(container.querySelector(".grouped")).toBeNull();
		expect(container.querySelectorAll(".flat-group").length).toBe(2);
		expect(container.querySelectorAll(".flat-list-row").length).toBeGreaterThanOrEqual(3);
		expect([...container.querySelectorAll(".flat-key")].map((key) => key.textContent)).toEqual(["Back up…", "Show", "Choose…"]);
	});
});
