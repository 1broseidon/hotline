import { inOneSpace } from "./spaceFixture";
import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test";
import { readFileSync } from "node:fs";
import type { Window } from "happy-dom";
import type { Root } from "react-dom/client";
import type { Handlers } from "../src/wire";
import { installDom } from "./dom";

/*
 * Settings' one system (settings/Page.tsx, Group.tsx, Rows.tsx,
 * settings.css): each shared control on its own, then the rail, its
 * Space at the head and its desk key.
 */

// React and the window's modules read the DOM when they first load, so they load with one in place.
const observer = { ResizeObserver: class { observe() {} unobserve() {} disconnect() {} } };
const boot = installDom(observer);
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { SettingsRail } = await import("../src/components/Settings");
const { SettingsPage } = await import("../src/components/settings/Page");
const { Group } = await import("../src/components/settings/Group");
const Rows = await import("../src/components/settings/Rows");
const { DangerButton } = await import("../src/components/settings/Rows");
const { clockTime, hostOf, shortDate, size } = await import("../src/components/settings/format");
const { LOCAL_DESK, replaceDesks, setActiveDesk } = await import("../src/desks");
const { Wire, wire } = await import("../src/wire");
await boot.teardown();

let dom: Window;
let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;

const LOCAL = { id: LOCAL_DESK, name: "This computer", kind: "local" as const, origin: "ws://local", token: "t" };
const SERVER = { id: "ss-server", name: "s223265.wholesaleinternet.net", kind: "remote" as const, origin: "ws://server", token: "t", state: "open" as const };
const AWAY = { id: "ss-away", name: "beastie.local", kind: "remote" as const, origin: "ws://away", token: "t", state: "unreachable" as const };
const GONE = { id: "ss-gone", name: "old-box", kind: "remote" as const, origin: "ws://gone", token: "t", state: "revoked" as const };

beforeEach(() => {
	({ dom, teardown } = installDom(observer));
	(dom as unknown as { __hotlineDesk: unknown }).__hotlineDesk = { platform: "macos", origin: "ws://local", token: "t", version: "0.51.0" };
	spyOn(Wire.prototype, "subscribe").mockImplementation(((_target: unknown, handlers: Handlers<unknown, unknown>) => {
		handlers.snapshot([]);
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

async function draw(node: React.ReactNode) {
	await act(async () => root.render(node));
}

describe("the page", () => {
	test("its head: a sub-page's back line, the title, the live state in mono, and the scope and Docs on the title's line", async () => {
		let back = 0;
		await draw(
			<SettingsPage title="Linear" back={{ label: "Tools", onBack: () => back++ }} meta="mcp.linear.app · account" scope="s223265" docs="setup/tools/">
				<p className="body">body</p>
			</SettingsPage>,
		);
		const head = container.querySelector(".set-head")!;
		expect(head.querySelector(".set-back")?.textContent).toBe("Tools");
		expect(head.querySelector("h2.set-title")?.textContent).toBe("Linear");
		expect(head.querySelector(".set-meta")?.textContent).toBe("mcp.linear.app · account");
		expect(head.querySelector(".set-title-row .set-scope")?.textContent).toBe("Kept on s223265");
		expect(head.querySelector(".set-title-row .set-docs")?.textContent).toBe("Docs ↗");
		// The floating back arrow is gone: a sub-page goes back from its head.
		expect(container.querySelector('button[aria-label="Back to the team"]')).toBeNull();
		await act(async () => head.querySelector<HTMLButtonElement>(".set-back")!.click());
		expect(back).toBe(1);
		expect(container.querySelector(".set-column > p.body")).not.toBeNull();
	});

	test("a page with no live state to say has no meta line, and with one desk no scope", async () => {
		await draw(<SettingsPage title="General">{null}</SettingsPage>);
		expect(container.querySelector(".set-meta")).toBeNull();
		expect(container.querySelector(".set-scope")).toBeNull();
		expect(container.querySelector(".set-back")).toBeNull();
	});
});

describe("the group", () => {
	test("its label sits over its panel, and beside it at most one thing: a differing scope, a fact or a group key, never a count", async () => {
		await draw(
			<SettingsPage title="General" scope="s223265">
				<Group title="You" where="s223265" aside="2 ready">
					<Rows.Row title="Your name" />
					<Rows.Footnote>Kept for every teammate</Rows.Footnote>
				</Group>
				<Group title="Appearance" where="this Mac">
					<Rows.Row title="Theme" />
				</Group>
				<Group title="Your skills" action={<Rows.TextKey>Make all available</Rows.TextKey>}>
					<Rows.Row title="brainfile" />
				</Group>
			</SettingsPage>,
		);
		const [you, look, skills] = [...container.querySelectorAll("section.set-group")];
		expect(you!.querySelector("h3.set-group-label .set-group-title")?.textContent).toBe("You");
		// Kept where the page says: the label says nothing of it.
		expect(you!.querySelector(".set-where")).toBeNull();
		expect(you!.querySelector(".set-group-aside")?.textContent).toBe("2 ready");
		expect(container.querySelector(".set-group-count")).toBeNull();
		// A plain closing note stands under the panel, not in it.
		expect(you!.querySelector(".set-rows .set-foot")).toBeNull();
		expect(you!.querySelector(":scope > .set-group-foot > .set-foot")?.textContent).toBe("Kept for every teammate");
		expect(look!.querySelector(".set-where")?.textContent).toBe(", kept on this Mac");
		expect(skills!.querySelector(".set-group-head .set-key")?.textContent).toBe("Make all available");
		// Rows sit in one inset panel under the label.
		expect([...container.querySelectorAll("section.set-group > .set-rows")]).toHaveLength(3);
	});
});

describe("the row and its controls", () => {
	test("a row is its title over one line of detail that never wraps: the whole line is its tooltip", async () => {
		await draw(<Rows.Row title="Anthropic" tag="added" detail="Signed in · 2 models · Chat" />);
		const row = container.querySelector(".set-row")!;
		expect(row.querySelector(".set-row-name")?.textContent).toBe("Anthropic");
		expect(row.querySelector(".set-tag")?.textContent).toBe("added");
		expect(row.querySelector(".set-row-detail")?.getAttribute("title")).toBe("Signed in · 2 models · Chat");
		const css = readFileSync(new URL("../src/settings.css", import.meta.url), "utf8");
		const rule = css.slice(css.indexOf(".set-row-detail {"), css.indexOf("}", css.indexOf(".set-row-detail {")));
		expect(rule).toContain("white-space: nowrap");
		expect(rule).toContain("text-overflow: ellipsis");
	});

	test("a state glyph hangs in the gutter: on, off, warn or broken, named for a screen reader", async () => {
		await draw((["on", "off", "warn", "broken"] as const).map((state) => <Rows.Row key={state} glyph={<Rows.Glyph state={state} />} title={state} />));
		const glyphs = [...container.querySelectorAll(".set-row > .set-glyph")];
		expect(glyphs.map((one) => one.getAttribute("data-state"))).toEqual(["on", "off", "warn", "broken"]);
		expect(glyphs.map((one) => one.getAttribute("aria-label"))).toEqual(["On", "Off", "Needs attention", "Broken"]);
	});

	test("a row that goes somewhere is one key: its words, a quiet value, and ›; ↗ when it leaves Hotline", async () => {
		const opened: string[] = [];
		await draw(
			<>
				<Rows.OpenRow title="Agent" value="Hotline Agent" onOpen={() => opened.push("agent")} />
				<Rows.OpenRow external title="Hotline on GitHub" onOpen={() => opened.push("github")} />
			</>,
		);
		const [agent, github] = [...container.querySelectorAll<HTMLButtonElement>("button.set-row.set-open")];
		expect(agent!.querySelector(".set-value")?.textContent).toBe("Hotline Agent");
		expect(agent!.querySelector("svg.set-slot")).not.toBeNull();
		expect(github!.querySelector(".set-slot")?.textContent).toBe("↗");
		await act(async () => agent!.click());
		await act(async () => github!.click());
		expect(opened).toEqual(["agent", "github"]);
	});

	test("a switch row turns from anywhere on it, its knob a real switch", async () => {
		const turned: boolean[] = [];
		await draw(<Rows.SwitchRow title="Link previews" checked onChange={(on) => turned.push(on)} />);
		const row = container.querySelector("label.set-row")!;
		const box = row.querySelector<HTMLInputElement>('input[role="switch"]')!;
		expect(box.getAttribute("aria-label")).toBe("Link previews");
		await act(async () => box.click());
		expect(turned).toEqual([false]);
	});

	test("a text key reads as a key at rest; a destructive one is the same key until the pointer is on it, and red text in the removal group", async () => {
		await draw(
			<Rows.Row title="Remove server">
				<Rows.TextKey danger>Remove</Rows.TextKey>
			</Rows.Row>,
		);
		const key = container.querySelector<HTMLButtonElement>("button.set-key")!;
		expect(key.classList.contains("set-key-danger")).toBe(true);
		const css = readFileSync(new URL("../src/settings.css", import.meta.url), "utf8");
		// A surface at rest, so a key never reads as a value; red only under the pointer.
		expect(css.slice(css.indexOf("	.set-key {"), css.indexOf("}", css.indexOf("	.set-key {")))).toContain("background: var(--fill-hover)");
		expect(css).toContain(".set-key-danger:hover:not(:disabled)");
		// Only the removal group's one action is red at rest.
		expect(css.match(/[^\n]*\.set-key-danger\s*\{/g)?.map((one) => one.trim())).toEqual([".set-removal .set-key-danger {"]);
	});

	test("the one primary greys when it cannot act, rather than dimming the accent", async () => {
		await draw(<Rows.PrimaryButton disabled>Store</Rows.PrimaryButton>);
		expect(container.querySelector<HTMLButtonElement>("button.btn-primary.set-primary")!.disabled).toBe(true);
		const css = readFileSync(new URL("../src/settings.css", import.meta.url), "utf8");
		expect(css).toContain(".set-pane .btn-primary:disabled");
	});

	test("a number is a real field in a box, mono, its unit after it", async () => {
		const typed: string[] = [];
		await draw(<Rows.NumberField id="n" value="8" unit="quiet hours" onChange={(raw) => typed.push(raw)} />);
		const field = container.querySelector<HTMLInputElement>("input#n.set-number-box")!;
		expect(field.type).toBe("number");
		expect(field.parentElement?.querySelector(".set-number-unit")?.textContent).toBe("quiet hours");
	});

	test("keys are a keycap; unset reads Off in the same cap", async () => {
		await draw(
			<>
				<Rows.Keycap>⌃⌥H</Rows.Keycap>
				<Rows.Keycap off>Off</Rows.Keycap>
			</>,
		);
		const caps = [...container.querySelectorAll("kbd.set-keycap")];
		expect(caps.map((one) => [one.textContent, one.hasAttribute("data-off")])).toEqual([
			["⌃⌥H", false],
			["Off", true],
		]);
	});

	test("adding is the group's one key on its label's line, on the rows' right edge", async () => {
		let added = 0;
		await draw(
			<Group title="MCP servers" action={<Rows.TextKey onClick={() => added++}>Add server</Rows.TextKey>}>
				<Rows.Row title="Linear" />
			</Group>,
		);
		const add = container.querySelector<HTMLButtonElement>(".set-group-head > button.set-key")!;
		expect(add.textContent).toBe("Add server");
		expect(container.querySelector(".set-add")).toBeNull();
		await act(async () => add.click());
		expect(added).toBe(1);
	});

	test("a row's … is a real menu of its actions", async () => {
		const done: string[] = [];
		await draw(
			<Rows.Row title="s223265">
				<Rows.MoreKey
					label="More for s223265"
					entries={[
						{ kind: "item", id: "rename", text: "Rename…", onSelect: () => done.push("rename") },
						{ kind: "item", id: "forget", text: "Forget…", danger: true, onSelect: () => done.push("forget") },
					]}
				/>
			</Rows.Row>,
		);
		await act(async () => container.querySelector<HTMLButtonElement>('button.set-more[aria-label="More for s223265"]')!.click());
		const items = [...document.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')];
		expect(items.map((one) => one.textContent)).toEqual(["Rename…", "Forget…"]);
		await act(async () => items[1]!.click());
		expect(done).toEqual(["forget"]);
	});

	test("a form's row labels its field in a mono column; its foot holds a note, Cancel and the primary", async () => {
		await draw(
			<>
				<Rows.FormRow label="Name" htmlFor="ss-name">
					<input id="ss-name" className="field" />
				</Rows.FormRow>
				<Rows.FormFoot note="Not shown again">
					<Rows.TextKey>Cancel</Rows.TextKey>
					<Rows.PrimaryButton>Store</Rows.PrimaryButton>
				</Rows.FormFoot>
			</>,
		);
		expect(container.querySelector('label.set-form-label[for="ss-name"]')?.textContent).toBe("Name");
		expect(container.querySelector(".set-form-control > input#ss-name")).not.toBeNull();
		expect(container.querySelector(".set-form-foot .set-form-note")?.textContent).toBe("Not shown again");
		expect([...container.querySelectorAll(".set-form-foot > button")].map((one) => one.textContent)).toEqual(["Cancel", "Store"]);
	});

	test("taking something away is asked in place: the row becomes the question, Cancel and the danger button", async () => {
		const done: string[] = [];
		await draw(<Rows.RemoveFoot label="Remove server" question="Remove Linear?" note="Gone at next start" onRemove={() => done.push("remove")} />);
		expect(container.querySelector(".set-confirm")).toBeNull();
		await act(async () => container.querySelector<HTMLButtonElement>(".set-removal .set-key-danger")!.click());
		const ask = container.querySelector(".set-row.set-confirm")!;
		expect(ask.querySelector(".set-row-name")?.textContent).toBe("Remove Linear?");
		expect([...ask.querySelectorAll("button")].map((one) => one.textContent)).toEqual(["Cancel", "Remove server"]);
		// Cancel goes back to the key, nothing taken.
		await act(async () => ask.querySelector<HTMLButtonElement>(".set-key")!.click());
		expect(container.querySelector(".set-confirm")).toBeNull();
		expect(done).toEqual([]);
		await act(async () => container.querySelector<HTMLButtonElement>(".set-removal .set-key-danger")!.click());
		await act(async () => container.querySelector<HTMLButtonElement>(".set-confirm .set-danger")!.click());
		expect(done).toEqual(["remove"]);
		// While it is under way, Cancel can wait.
		await draw(<Rows.ConfirmRow question="Forget beastie?" act="Forget" busy onCancel={() => {}} onAct={() => {}} />);
		expect([...container.querySelectorAll<HTMLButtonElement>(".set-confirm button")].map((one) => one.disabled)).toEqual([true, true]);
	});

	test("the danger button does the taking-away, once asked, and waits while it is under way", async () => {
		let done = 0;
		await draw(<DangerButton onClick={() => done++}>Forget</DangerButton>);
		const button = container.querySelector<HTMLButtonElement>("button.control.set-danger")!;
		await act(async () => button.click());
		expect(done).toBe(1);
		await draw(<DangerButton disabled onClick={() => done++}>Forget</DangerButton>);
		expect(container.querySelector<HTMLButtonElement>("button.set-danger")!.disabled).toBe(true);
	});

	test("an empty list says so on a quiet row, and a group's closing words carry no period", async () => {
		await draw(
			<>
				<Rows.EmptyRow>No servers yet</Rows.EmptyRow>
				<Rows.Footnote>Allowed per teammate</Rows.Footnote>
			</>,
		);
		expect(container.querySelector("p.set-row.set-empty")?.textContent).toBe("No servers yet");
		expect(container.querySelector("p.set-foot")?.textContent).toBe("Allowed per teammate");
	});
});

describe("an update's notes", () => {
	test("each bullet a line, its marks and its period gone; headings left out", async () => {
		const { noteLines } = await import("../src/components/UpdatesSection");
		expect(noteLines("### Fixed\n\n- Settings pages are **flat**, like General.\n- A paired phone shows when it was [paired](https://x).\n")).toEqual([
			"Settings pages are flat, like General",
			"A paired phone shows when it was paired",
		]);
		expect(noteLines("One line of notes.")).toEqual(["One line of notes"]);
	});
});

describe("a budget's page", () => {
	test("says what it went on by source only when there is more than one, and a limit unset is an empty box", async () => {
		const { BudgetPage } = await import("../src/components/Budgets");
		const one = { kind: "chat" as const, dayUsd: null, monthUsd: null, spentDayUsd: 3.42, spentMonthUsd: 61.1, lines: [{ kind: "teammates" as const, dayUsd: 3.42, monthUsd: 61.1 }] };
		const two = { kind: "voice" as const, dayUsd: null, monthUsd: null, spentDayUsd: 0.12, spentMonthUsd: 2.3, lines: [{ kind: "transcription" as const, dayUsd: 0.02, monthUsd: 0.4 }, { kind: "speech" as const, dayUsd: 0.1, monthUsd: 1.9 }] };
		const titles = () => [...container.querySelectorAll(".set-row-name")].map((node) => node.textContent);
		await draw(<BudgetPage budget={one} spending={{ budgets: [one] }} where={undefined} onBack={() => {}} onChanged={() => {}} />);
		expect(titles()).not.toContain("Teammates");
		const box = container.querySelector<HTMLInputElement>('input[aria-label="Chat daily limit"]')!;
		expect(box.value).toBe("");
		expect(box.placeholder).toBe("None");
		expect(container.querySelector(".set-number-unit")).toBeNull();
		await draw(<BudgetPage budget={two} spending={{ budgets: [two] }} where={undefined} onBack={() => {}} onChanged={() => {}} />);
		expect(titles()).toContain("Transcription");
		expect(titles()).toContain("Speech");
		expect(container.textContent).toContain("$0.10 today · $1.90 this month");
	});
});

describe("an address phones reach", () => {
	test("says what kind it is only when its range says so", async () => {
		const { addressKind } = await import("../src/components/ConnectionSection");
		expect(addressKind("192.168.1.20:9451")).toBe("Local network");
		expect(addressKind("10.0.0.4")).toBe("Local network");
		expect(addressKind("172.20.1.1:9451")).toBe("Local network");
		expect(addressKind("100.64.0.3:9451")).toBe("Tailscale or VPN");
		expect(addressKind("[fd7a:115c::1]:9451")).toBe("Local network");
		expect(addressKind("203.0.113.9:9451")).toBeUndefined();
	});
});

describe("one way to write a date, a time, a size and a host", () => {
	test("Dec 4, 6:01 PM, 29.9 MB, linear.app", () => {
		const now = new Date(2026, 11, 4, 18, 1).getTime();
		expect(shortDate(now, now)).toBe("Dec 4");
		expect(shortDate(new Date(2025, 11, 4).getTime(), now)).toBe("Dec 4, 2025");
		expect(clockTime(now)).toBe("6:01 PM");
		expect(clockTime(new Date(2026, 11, 4, 5, 6).getTime())).toBe("5:06 AM");
		expect(size(29_900_000)).toBe("29.9 MB");
		expect(size(1_000_000_000)).toBe("1.0 GB");
		expect(hostOf("https://mcp.linear.app/mcp")).toBe("mcp.linear.app");
		expect(hostOf("http://localhost:11434")).toBe("localhost:11434");
	});
});

describe("the rail", () => {
	const items = () => [...container.querySelectorAll<HTMLButtonElement>(".set-rail-item")];

	test("every page in three groups, each with its glyph; About is one of them", async () => {
		const opened: string[] = [];
		replaceDesks([LOCAL]);
		await draw(<SettingsRail section="about" onSection={(one) => opened.push(one)} onBack={() => {}} />);
		// What is the Space's stands first (its desks, and General, which it keeps for every desk), then what this desk keeps, then the app.
		expect(items().map((one) => one.querySelector("span")?.textContent)).toEqual(["Space", "General", "Agents", "Providers", "Voice", "Tools", "Computers", "Skills", "Secrets", "Inbound", "Appearance", "Updates", "Backup", "About"]);
		expect(items().every((one) => one.querySelector("svg") !== null)).toBe(true);
		// The Space's pages stand first, the desk's are boxed under the desk key, and this computer's are under its word.
		const groups = [...container.querySelectorAll<HTMLElement>(".set-rail-group")];
		const pages = (group: HTMLElement | undefined) => [...(group?.querySelectorAll(".set-rail-item > span") ?? [])].map((one) => one.textContent);
		expect(groups.map((one) => pages(one))).toEqual([["Space", "General"], ["Agents", "Providers", "Voice", "Tools", "Computers", "Skills", "Secrets", "Inbound"], ["Appearance", "Updates", "Backup", "About"]]);
		expect(groups[1]?.classList.contains("set-desk-box")).toBe(true);
		expect(groups[1]?.firstElementChild?.classList.contains("set-desk-key")).toBe(true);
		// Only this computer's group carries a label, the computer's word, and the group is named by it.
		const labels = [...container.querySelectorAll(".set-rail-label")];
		expect(labels.map((one) => one.textContent)).toEqual(["This Mac"]);
		expect(groups[2]?.getAttribute("aria-labelledby")).toBe(labels[0]?.id ?? "");
		expect(groups[0]?.getAttribute("aria-label")).toBe("Space");
		// No page or group is called Remote or Room.
		expect(container.textContent).not.toMatch(/Remote|Room/);
		expect(container.querySelector('.set-rail-item[aria-current="true"]')?.textContent).toBe("About");
		// The ids are the ones links, hotkeys and the menu open: Space is `desks`, Connection `remote`, Tools `tools`.
		for (const index of [0, 1, 5]) await act(async () => items()[index]!.click());
		expect(opened).toEqual(["desks", "general", "tools"]);
	});

	test("up and down walk the pages", async () => {
		const opened: string[] = [];
		replaceDesks([LOCAL]);
		await draw(<SettingsRail section="general" onSection={(one) => opened.push(one)} onBack={() => {}} />);
		items()[0]!.focus();
		await act(async () => items()[0]!.dispatchEvent(new window.KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true })));
		expect(opened).toEqual(["general"]);
	});
});

describe("the Space at the rail's head", () => {
	const OTHER = { id: "ss-other", name: "studio.local", kind: "remote" as const, origin: "ws://other", token: "t", state: "open" as const };

	test("with one Space it is only the Space's tile and name, never a key, and says no desk", async () => {
		replaceDesks([LOCAL]);
		await draw(<SettingsRail section="general" onSection={() => {}} onBack={() => {}} onAddDesk={() => {}} />);
		const head = container.querySelector(".set-rail-head")!;
		expect(head.querySelector("button")).toBeNull();
		expect(head.querySelector(".set-rail-chevron")).toBeNull();
		expect(head.querySelector(".set-space-tile")?.textContent).toBe(head.querySelector(".set-space-name")?.textContent?.[0]?.toUpperCase());
		expect(head.querySelector(".desk-dot")).toBeNull();
	});

	test("with more than one it is a key that opens the Spaces alone, no desks among them", async () => {
		replaceDesks([LOCAL, OTHER]);
		setActiveDesk(LOCAL.id);
		await draw(<SettingsRail section="general" onSection={() => {}} onBack={() => {}} onDesk={() => {}} onAddDesk={() => {}} />);
		const key = container.querySelector<HTMLButtonElement>(".set-rail-head button.set-space")!;
		expect(key.querySelector(".set-rail-chevron")).not.toBeNull();
		expect(key.getAttribute("aria-haspopup")).toBe("menu");
		await act(async () => key.click());
		const rows = [...document.body.querySelectorAll<HTMLButtonElement>('.menu [role="menuitem"]')];
		expect(rows.length).toBe(2);
		expect(rows.every((row) => row.querySelector(".space-initial") !== null)).toBe(true);
		expect(document.body.querySelector(".menu")?.textContent).not.toContain("Add a desk");
	});
});

describe("the desk key", () => {
	let opened: string[];
	let added: number;

	async function mount(section: "general" | "remote" = "general") {
		await draw(<SettingsRail section={section} onSection={() => {}} onBack={() => {}} onDesk={(id) => opened.push(id)} onAddDesk={() => added++} />);
	}
	/** The menu's desk rows and Add a desk. */
	const items = () => [...document.body.querySelectorAll<HTMLButtonElement>('.menu [role="menuitem"]')];
	const key = () => container.querySelector<HTMLElement>(".set-desk-key")!;

	beforeEach(() => {
		opened = [];
		added = 0;
	});

	test("it heads the desk's pages, and with one desk it still names this desk and offers Add a desk", async () => {
		replaceDesks([LOCAL]);
		await mount();
		expect(container.querySelectorAll(".set-desk-key")).toHaveLength(1);
		expect(key().closest(".set-desk-box")?.querySelector(".set-rail-item > span")?.textContent).toBe("Agents");
		expect(key().querySelector(".set-desk-name")?.textContent).toBe("This Mac");
		// The kind is said only when it says more than the name.
		expect(key().querySelector(".set-desk-kind")).toBeNull();
		await act(async () => key().click());
		expect(items().map((item) => item.querySelector(".menu-item-text")?.textContent)).toContain("Add a desk…");
	});

	test("with one desk and no way to add one there is nothing to choose: its name, no key, no chevron", async () => {
		replaceDesks([LOCAL]);
		await draw(<SettingsRail section="general" onSection={() => {}} onBack={() => {}} />);
		expect(key().tagName).toBe("DIV");
		expect(key().querySelector(".set-desk-name")?.textContent).toBe("This Mac");
		expect(key().querySelector(".desk-dot")?.getAttribute("data-state")).toBe("open");
		expect(key().querySelector(".set-rail-chevron")).toBeNull();
	});

	test("the key with the short name opens each desk in this Space, its state, its version or why not, and Add a desk", async () => {
		spyOn(Wire.prototype, "deskVersion").mockImplementation(function (this: { endpoint: { origin: string } }) {
			return this.endpoint.origin === SERVER.origin ? "0.51.1" : null;
		});
		replaceDesks([LOCAL, SERVER, { ...AWAY, state: "open" }]);
		await inOneSpace();
		replaceDesks([LOCAL, SERVER, AWAY, GONE]);
		setActiveDesk(SERVER.id);
		await mount();
		// The head goes by the Space the open desk is in; the key by the desk, its dot and its kind.
		expect(container.querySelector(".set-rail-head .set-space-name")?.textContent).toBe("Personal");
		const line = container.querySelector<HTMLButtonElement>("button.set-desk-key")!;
		expect(line.querySelector(".set-desk-name")?.textContent).toBe("s223265");
		expect(line.querySelector(".desk-dot")?.getAttribute("data-state")).toBe("open");
		expect(line.getAttribute("aria-label")).toBe("Desk: s223265");
		expect(line.closest(".set-desk-box")?.getAttribute("aria-label")).toBe("s223265");
		await act(async () => line.click());
		const rows = items().map((item) => ({
			name: item.querySelector(".menu-item-text")?.textContent,
			state: item.querySelector(".desk-dot")?.getAttribute("data-state") ?? null,
			aside: item.querySelector(".menu-shortcut")?.textContent ?? null,
		}));
		// The local desk goes by the computer's word, as every page's scope does.
		expect(rows).toEqual([
			{ name: "This Mac", state: "open", aside: "0.51.0" },
			{ name: "s223265", state: "open", aside: "0.51.1" },
			{ name: "beastie", state: "unreachable", aside: "can't reach" },
			{ name: "Add a desk…", state: null, aside: null },
		]);
		await act(async () => items()[2]!.click());
		expect(opened).toEqual([AWAY.id]);
		await act(async () => line.click());
		await act(async () => items()[3]!.click());
		expect(added).toBe(1);
	});

	test("the kind stands under the name on a line of its own, so the name has the whole width", async () => {
		spyOn(Wire.prototype, "deskKind").mockReturnValue("server");
		replaceDesks([LOCAL, SERVER]);
		setActiveDesk(SERVER.id);
		await mount();
		const words = key().querySelector(".set-desk-words")!;
		expect([...words.children].map((one) => [one.className, one.textContent])).toEqual([
			["set-desk-name", "s223265"],
			["set-desk-kind", "Server"],
		]);
		expect(key().getAttribute("aria-label")).toBe("Desk: s223265 · Server");
	});

	test("a member desk that has not accepted this computer yet says waiting in the menu, not a version", async () => {
		spyOn(Wire.prototype, "deskVersion").mockImplementation(() => "0.53.0");
		const WAITING = { ...AWAY, state: "notAdmitted" as const };
		replaceDesks([LOCAL, SERVER, WAITING, GONE]);
		await inOneSpace();
		replaceDesks([LOCAL, SERVER, WAITING, GONE]);
		setActiveDesk(SERVER.id);
		await mount();
		await act(async () => key().click());
		const row = items().find((item) => item.querySelector(".menu-item-text")?.textContent === "beastie")!;
		expect(row.querySelector(".desk-dot")?.getAttribute("data-state")).toBe("notAdmitted");
		expect(row.querySelector(".menu-shortcut")?.textContent).toBe("waiting");
	});

	test("it says the same desk on every page, a Mac-scoped one too", async () => {
		replaceDesks([LOCAL, SERVER]);
		await inOneSpace();
		setActiveDesk(SERVER.id);
		await mount("general");
		const general = container.querySelector(".set-desk-name")?.textContent;
		await mount("remote");
		expect(container.querySelector(".set-desk-name")?.textContent).toBe(general);
		setActiveDesk(LOCAL.id);
		await mount("remote");
		expect(container.querySelector(".set-desk-name")?.textContent).toBe("This Mac");
	});
});
