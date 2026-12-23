import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test";
import { readFileSync } from "node:fs";
import type { Window } from "happy-dom";
import type { Root } from "react-dom/client";
import type { Handlers } from "../src/wire";
import { installDom } from "./dom";

/*
 * Every settings page drawn by the one system, and its rules held on every
 * page: one control at rest per row, no capsule or badge, no form inserted
 * mid-page, the scope said once per page and never with one desk, short
 * words, and a taking-away asked in place.
 */

// React and the window's modules read the DOM when they first load, so they load with one in place.
const observer = { ResizeObserver: class { observe() {} unobserve() {} disconnect() {} } };
const boot = installDom(observer);
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { Settings } = await import("../src/components/Settings");
const { LOCAL_DESK, replaceDesks, setActiveDesk } = await import("../src/desks");
const { Wire } = await import("../src/wire");
await boot.teardown();

let dom: Window;
let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;
let asked: string[];

/* Ids of this file's own, so a name another file's links kept for a desk never reads here. */
const LOCAL = { id: LOCAL_DESK, name: "This computer", kind: "local" as const, origin: "ws://local", token: "t" };
const SERVER = { id: "sp-server", key: "sp-pin", name: "s223265.wholesaleinternet.net", kind: "remote" as const, origin: "ws://server", token: "t", state: "open" as const };

/** What a desk answers, enough for every page to draw its lists. */
const ANSWERS: Record<string, unknown> = {
	"backends.list": [
		{ id: "hotline", name: "Hotline Agent", description: "" },
		{ id: "claude", name: "Claude Code", description: "", installed: true },
		{ id: "codex", name: "Codex", description: "", installed: true },
		{ id: "antigravity-acp", name: "Google Antigravity", description: "", installed: true, signIn: true },
		{ id: "grok-build", name: "Grok Build", description: "", unavailable: "Not installed" },
	],
	"models.list": [],
	"providers.list": [{ id: "anthropic", name: "Anthropic", credentialKinds: ["api_key"], modelDiscovery: true, does: ["chat"] }],
	"credential.list": [
		{ id: "c1", providerId: "anthropic", credentialKind: "api_key", label: "Anthropic", revoked: false, createdAt: 0, updatedAt: 0 },
		{ id: "c2", providerId: "openai", credentialKind: "oauth", label: "OpenAI", revoked: true, createdAt: 0, updatedAt: 0 },
	],
	"models.catalog": [{ id: "claude-opus-5-5", name: "Claude Opus 5.5", enabled: true, contextLimit: 1000000, outputLimit: 128000 }],
	"capabilities.options": {
		images: { options: [] },
		stt: { options: [] },
		tts: { options: [] },
		dispatcher: { options: [] },
		spending: { budgets: [{ kind: "chat", dayUsd: 20, monthUsd: null, spentDayUsd: 3.42, spentMonthUsd: 61.1, lines: [] }] },
	},
	"websearch.status": {
		providers: [
			{ provider: "exa", name: "Exa", enabled: true, hasKey: false },
			{ provider: "searxng", name: "SearXNG", enabled: false, hasKey: false, takesUrl: true },
		],
	},
	"skills.list": [
		{ source: "home", name: "brainfile", description: "Read and move tasks.", path: "~/.agents/skills/brainfile", offered: false },
		{ source: "home", name: "broken", description: "", path: "~/.agents/skills/broken", invalid: "No SKILL.md in this folder" },
		{ source: "gateway", name: "pdf", description: "Read PDF files.", path: "/desk/skills/pdf", version: "1.4.0" },
		{ source: "builtin", name: "hotline", description: "How to work here.", path: "/w/hotline" },
	],
	"secrets.list": [
		{ name: "GITHUB_TOKEN", updatedAt: 0, kind: "variable", use: "auto" },
		{ name: "LINEAR_LOGIN", updatedAt: 0, kind: "login", use: "ask", sites: ["https://linear.app"], username: "ada@example.com" },
	],
	"secrets.services": [],
	"computer.cookies.sources": { sources: [{ browserId: "chrome", profileId: "p1", browserName: "Chrome", profileName: "Personal", on: true }], blocked: [] },
	"computer.cookies.holders": [],
	"computer.runtimes": [{ runtime: "docker", state: "ready", rootless: false }],
	"computer.releases": { floor: "v3", repository: "ghcr.io/x/computer", newest: "v3.2.0", releases: ["v3.2.0"], checkedAt: 1 },
	"inbound.list": [{ id: "i1", type: "github", name: "hotline repo", teammates: ["quill"], maxLevel: "note", rate: 10, createdAt: 0 }],
	"remote.status": {
		enabled: true,
		host: "all",
		endpoint: "https://192.0.2.1:9451",
		endpoints: ["https://192.0.2.1:9451"],
		addresses: ["192.0.2.1"],
		devices: [
			{ id: "d1", name: "Phone", pairedAt: 0, role: "owner", publicKey: "k" },
			{ id: "d2", name: "iPad", pairedAt: 0, role: "companion" },
		],
		error: null,
		relay: null,
		publicUrl: null,
	},
	"remote.relays": [],
	"desks.links": [{ deskId: "sp-server", key: "sp-pin", name: "s223265", dials: true, state: "connected", teammates: [], takesMessages: true }],
	"harness.updates": {
		checkedAt: 1,
		harnesses: [
			{ backendId: "claude", name: "Claude Code", state: "available", version: "2.1.3", latest: "2.1.5", canUpdate: true },
			{ backendId: "codex", name: "Codex", state: "upToDate", version: "0.174.0", canUpdate: true },
		],
	},
	"voice.models": [],
	"mcp.auth_status": { status: "signed_in" },
};

beforeEach(() => {
	({ dom, teardown } = installDom(observer));
	(dom as unknown as { __hotlineDesk: unknown }).__hotlineDesk = { platform: "macos", origin: "ws://local", token: "t", version: "0.51.0", dataDir: "/Users/ada/Library/Application Support/Hotline" };
	asked = [];
	spyOn(Wire.prototype, "subscribe").mockImplementation(((target: unknown, handlers: Handlers<unknown, unknown>) => {
		if (target === "room")
			handlers.snapshot([
				{ kind: "setting", id: "mcpServers", value: [
					{ id: "m1", type: "http", name: "Linear", url: "https://mcp.linear.app/mcp", auth: { mode: "oauth" } },
					{ id: "m2", type: "stdio", name: "Filesystem", command: "npx", args: ["-y", "@modelcontextprotocol/server-filesystem", "/Users/ada"] },
				] },
			]);
		else handlers.snapshot([]);
		return () => {};
	}) as InstanceType<typeof Wire>["subscribe"]);
	spyOn(Wire.prototype, "command").mockImplementation((async (cmd: string) => {
		asked.push(cmd);
		return ANSWERS[cmd] ?? [];
	}) as InstanceType<typeof Wire>["command"]);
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
async function press(selector: string, text?: string) {
	const found = [...container.querySelectorAll<HTMLElement>(selector)].find((one) => text === undefined || one.textContent?.includes(text));
	if (found === undefined) throw new Error(`Nothing at ${selector} ${text ?? ""}: ${container.textContent}`);
	await act(async () => found.click());
	await act(async () => {
		await new Promise((resolve) => setTimeout(resolve, 0));
	});
}

const PAGES = ["general", "desks", "agents", "providers", "voice", "tools", "skills", "computer", "secrets", "inbound", "remote", "appearance", "updates", "backup", "about", "shortcuts"] as const;

/** The controls a row shows at rest: what is only there under the pointer is not counted, nor a question asked in place. */
function controlsAtRest(row: Element): Element[] {
	const end = row.querySelector(":scope > .set-end");
	if (end === null) return [];
	// A set of choices (a segmented control, swatches, a radio group) is one control.
	return [...end.querySelectorAll('button, input, select, textarea, fieldset, [role="radiogroup"]')].filter(
		(one) => one.parentElement?.closest('fieldset, [role="radiogroup"]') === null,
	);
}

/** Every page and the sub-pages a row opens: what a person can reach. */
async function eachScreen(check: (name: string) => void) {
	for (const section of PAGES) {
		await draw(<Settings section={section} />);
		check(section);
	}
	const subs: [string, string, string, string?][] = [
		["providers", "account", ".set-open", "Anthropic"],
		["providers", "add", ".set-group-head .set-key", "Add provider"],
		["providers", "budget", ".set-open", "Chat budget"],
		["tools", "server", ".set-open", "Linear"],
		["tools", "add", ".set-group-head .set-key", "Add server"],
		["tools", "search", 'button[aria-label="Exa settings"]'],
		["skills", "skill", ".set-open", "pdf"],
		["secrets", "secret", ".set-open", "LINEAR_LOGIN"],
		["inbound", "source", 'button[aria-label="hotline repo details"]'],
		["secrets", "add", ".set-group-head .set-key", "Add a secret"],
		["computer", "runtime", ".set-open", "Runtime"],
		["remote", "public address", ".set-open", "Public address"],
		["remote", "relay", ".set-group-head .set-key", "Pair a relay"],
		["agents", "agent", ".set-open", "AgentHotline"],
		["voice", "models", ".set-open", "model"],
	];
	for (const [section, sub, selector, text] of subs) {
		await draw(null);
		await draw(<Settings section={section as (typeof PAGES)[number]} />);
		// A desk elsewhere's Connection is the note of where it pairs: no page under it.
		if (section === "remote" && container.querySelector(".set-open") === null) continue;
		if (section === "remote") {
			await press(".set-open", sub === "relay" ? "Away-from-home relay" : "Addresses & proxy");
			check(`remote › ${sub} overview`);
		}
		await press(selector, text);
		check(`${section} › ${sub}`);
	}
}

describe("every page is drawn by the one system", () => {
	test("a head with its title, ruled groups of rows, no cards, no old flat or card markup", async () => {
		replaceDesks([LOCAL, SERVER]);
		setActiveDesk(LOCAL.id);
		await eachScreen((name) => {
			expect(container.querySelector(".set-pane .set-head h2.set-title"), name).not.toBeNull();
			expect(container.querySelectorAll("section.set-group").length, name).toBeGreaterThan(0);
			expect(container.querySelector(".nt-card, .nt-fold, .settings-flat, .flat-group, .flat-list-row"), name).toBeNull();
		});
	});

	test("a row holds at most one control at rest, and › besides only when it opens a page", async () => {
		replaceDesks([LOCAL, SERVER]);
		setActiveDesk(LOCAL.id);
		await eachScreen((name) => {
			for (const row of container.querySelectorAll(".set-row:not([data-confirm])")) {
				expect(controlsAtRest(row).length, `${name}: ${row.textContent}`).toBeLessThanOrEqual(1);
				// A › is the row's own: on a row that opens a page, and nowhere else.
				const slot = row.querySelector(":scope > .set-end > svg.set-slot");
				if (slot !== null) expect(row.matches("button.set-open, .set-split"), `${name}: ${row.textContent}`).toBe(true);
			}
		});
	});

	test("no capsule chip and no boxed badge anywhere", async () => {
		replaceDesks([LOCAL, SERVER]);
		setActiveDesk(LOCAL.id);
		await eachScreen((name) => {
			expect(container.querySelector(".chips, .nt-chip, .use-for-tag, .model-kind, .flat-mark"), name).toBeNull();
		});
	});

	test("a detail line never wraps: nothing in a page turns its wrapping back on", async () => {
		replaceDesks([LOCAL]);
		await eachScreen((name) => {
			for (const detail of container.querySelectorAll<HTMLElement>(".set-row-detail, .group-row-detail")) {
				expect(detail.style.whiteSpace, name).not.toBe("normal");
				expect(detail.classList.contains("whitespace-normal"), name).toBe(false);
			}
		});
	});

	test("words are short: a row's title five words at most, a key's three, and no period ends a line", async () => {
		replaceDesks([LOCAL]);
		await eachScreen((name) => {
			for (const title of container.querySelectorAll(".set-row-name")) {
				expect((title.textContent ?? "").trim().split(/\s+/).length, `${name}: ${title.textContent}`).toBeLessThanOrEqual(5);
			}
			for (const key of container.querySelectorAll(".set-key, .set-primary, .set-danger")) {
				expect((key.textContent ?? "").replace("↗", "").trim().split(/\s+/).length, `${name}: ${key.textContent}`).toBeLessThanOrEqual(3);
			}
			for (const line of container.querySelectorAll(".set-row-detail, .set-foot, .set-meta, .set-form-note")) {
				expect((line.textContent ?? "").trim().endsWith("."), `${name}: ${line.textContent}`).toBe(false);
			}
		});
	});
});

describe("the scope is said once per page", () => {
	test("with two desks the page says where in its head, once; a group only where it differs", async () => {
		replaceDesks([LOCAL, SERVER]);
		setActiveDesk(SERVER.id);
		await eachScreen((name) => {
			if (name === "about" || name === "shortcuts") return;
			const scopes = [...container.querySelectorAll(".set-scope")];
			if (name === "desks") {
				expect(scopes.length, name).toBe(0);
				return;
			}
			expect(scopes.length, name).toBe(1);
			const page = scopes[0]!.textContent?.replace("Kept on ", "");
			for (const where of container.querySelectorAll(".set-where")) {
				expect(where.textContent?.replace(", kept on ", ""), name).not.toBe(page);
			}
		});
	});

	test("General is you and the conversations on every desk; the theme is on Appearance, this Mac's whichever desk is chosen", async () => {
		const titles = () => [...container.querySelectorAll("section.set-group .set-group-title")].map((one) => one.textContent);
		replaceDesks([LOCAL, SERVER]);
		for (const desk of [SERVER, LOCAL]) {
			setActiveDesk(desk.id);
			await draw(<Settings section="general" />);
			expect(titles(), desk.id).toEqual(["You", "Conversations"]);
			expect(container.querySelector(".set-where"), desk.id).toBeNull();
			expect(container.textContent, desk.id).not.toMatch(/Theme|Dictate/);
			await draw(<Settings section="appearance" />);
			expect(container.querySelector(".set-scope")?.textContent, desk.id).toBe("Kept on this Mac");
			expect(container.querySelector('[aria-label="Theme"]'), desk.id).not.toBeNull();
		}
	});

	test("the keys that work from any app are set at the top of Keyboard shortcuts, not listed again under them", async () => {
		replaceDesks([LOCAL, SERVER]);
		setActiveDesk(SERVER.id);
		await draw(<Settings section="shortcuts" />);
		const titles = [...container.querySelectorAll("section.set-group .set-group-title")].map((one) => one.textContent);
		expect(titles[0]).toBe("Anywhere on this computer");
		expect(titles.filter((one) => one === "Anywhere on this computer")).toHaveLength(1);
		expect(titles.slice(1)).toEqual(["Desk", "Conversation", "Panes"]);
		expect(container.textContent).not.toContain("Set in General");
	});

	test("Updates is this Mac's, Agents the desk's", async () => {
		replaceDesks([LOCAL, SERVER]);
		setActiveDesk(SERVER.id);
		await draw(<Settings section="updates" />);
		expect(container.querySelector(".set-scope")?.textContent).toBe("Kept on this Mac");
		expect(container.textContent).not.toContain("Claude Code");
		await draw(<Settings section="agents" />);
		expect(container.querySelector(".set-scope")?.textContent).toBe("Kept on s223265");
	});

	test("with one desk in the window, no page says where anything is kept", async () => {
		replaceDesks([LOCAL]);
		await eachScreen((name) => {
			expect(container.querySelector(".set-scope, .set-where"), name).toBeNull();
		});
	});
});

describe("nothing a person can do is invisible at rest", () => {
	test("no action shows only under the pointer", () => {
		const css = readFileSync(new URL("../src/settings.css", import.meta.url), "utf8");
		expect(css).not.toContain(".set-hover");
		expect(css).not.toMatch(/:hover[^{]*\{[^}]*opacity:\s*1/);
	});
});

describe("glyphs mean one thing each", () => {
	test("a desk no longer paired is broken, one out of reach waits on you", async () => {
		const AWAY = { id: "sp-away", key: "pin", name: "beastie.local", kind: "remote" as const, origin: "ws://away", token: "t", state: "unreachable" as const };
		const GONE = { id: "sp-gone", name: "old-box", kind: "remote" as const, origin: "ws://gone", token: "t", state: "revoked" as const };
		replaceDesks([LOCAL, SERVER, AWAY, GONE]);
		// Out of reach longer than its redial takes to slow down (calm.ts): it waits on you.
		const { observe, AWAY_MS } = await import("../src/calm");
		observe("desk:sp-away:pin", false, Date.now() - AWAY_MS);
		await draw(<Settings section="desks" />);
		const glyph = (name: string) =>
			[...container.querySelectorAll(".set-row")].find((row) => row.querySelector(".set-row-name")?.textContent === name)?.querySelector(".set-glyph")?.getAttribute("data-state");
		expect(glyph("old-box")).toBe("broken");
		expect(glyph("beastie.local")).toBe("warn");
		expect(glyph("This Mac")).toBe("on");
	});

	test("a member desk that has not accepted this computer yet waits quietly; one that needs pairing again says so", async () => {
		const WAITING = { id: "sp-wait", key: "pin", name: "mini.local", kind: "remote" as const, origin: "ws://wait", token: "t", state: "notAdmitted" as const };
		const GONE = { id: "sp-gone", name: "old-box", kind: "remote" as const, origin: "ws://gone", token: "t", state: "revoked" as const };
		replaceDesks([LOCAL, SERVER, WAITING, GONE]);
		// However long it has been refused, it is not out of reach: it is asked again until it accepts.
		const { observe, AWAY_MS } = await import("../src/calm");
		observe("desk:sp-wait:pin", false, Date.now() - AWAY_MS);
		await draw(<Settings section="desks" />);
		const row = (name: string) => [...container.querySelectorAll<HTMLElement>(".set-row")].find((one) => one.querySelector(".set-row-name")?.textContent === name)!;
		const glyph = (name: string) => row(name).querySelector(".set-glyph");
		expect([glyph("mini.local")?.getAttribute("data-state"), glyph("mini.local")?.getAttribute("aria-label")]).toEqual(["off", "Waiting"]);
		expect(row("mini.local").querySelector(".set-row-detail")?.textContent).toContain("Waiting");
		expect(row("mini.local").querySelector(".set-row-detail")?.getAttribute("data-tone")).toBeNull();
		expect([glyph("old-box")?.getAttribute("data-state"), glyph("old-box")?.getAttribute("aria-label")]).toEqual(["broken", "Unpaired"]);
		expect(row("old-box").getAttribute("title") ?? row("old-box").querySelector("[title]")?.getAttribute("title")).toContain("Needs pairing again");
	});

	test("an update ready is the accent, never amber", async () => {
		replaceDesks([LOCAL]);
		const css = readFileSync(new URL("../src/components/UpdatesSection.tsx", import.meta.url), "utf8");
		expect(css).toContain('<Glyph state="on" label="Update ready" />');
	});
});

describe("adding and editing open a page, never a form mid-page", () => {
	test("Add provider, Add server and Add a secret each open a page with a way back", async () => {
		replaceDesks([LOCAL]);
		for (const [section, label, title] of [
			["providers", "Add provider", "Add provider"],
			["tools", "Add server", "Add server"],
			["secrets", "Add a secret", "Add a secret"],
		] as const) {
			await draw(null);
			await draw(<Settings section={section} />);
			await press(".set-group-head .set-key", label);
			expect(container.querySelector("h2.set-title")?.textContent).toBe(title);
			expect(container.querySelector(".set-back")).not.toBeNull();
			await press(".set-back");
			expect(container.querySelector(".set-back")).toBeNull();
		}
	});

	test("a tool server's Save shows only once its form differs", async () => {
		replaceDesks([LOCAL]);
		await draw(<Settings section="tools" />);
		await press(".set-open", "Linear");
		expect([...container.querySelectorAll("button")].some((one) => one.textContent === "Save")).toBe(false);
		const name = container.querySelector<HTMLInputElement>("#tool-name")!;
		await act(async () => {
			Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, "value")!.set!.call(name, "Linear EU");
			name.dispatchEvent(new window.Event("input", { bubbles: true }));
		});
		expect([...container.querySelectorAll("button")].some((one) => one.textContent === "Save")).toBe(true);
	});
});

describe("a detail page says its facts one way: the name at the left, the value on the right", () => {
	test("a login's page: its site, its username and whether a one-time code is kept, as values", async () => {
		replaceDesks([LOCAL]);
		await draw(<Settings section="secrets" />);
		await press(".set-open", "LINEAR_LOGIN");
		const fact = (title: string) =>
			[...container.querySelectorAll(".set-row")].find((row) => row.querySelector(".set-row-name")?.textContent === title)?.querySelector(":scope > .set-end > .set-value");
		expect(fact("Site")?.textContent).toBe("linear.app");
		expect(fact("Site")?.hasAttribute("data-mono")).toBe(true);
		expect(fact("Username")?.textContent).toBe("ada@example.com");
		expect(fact("Stored")?.hasAttribute("data-mono")).toBe(true);
		// Only a login that keeps a code says so.
		expect(fact("One-time code")).toBeUndefined();
	});

	test("Connection's addresses each say what they are and can be copied", async () => {
		replaceDesks([LOCAL]);
		await draw(<Settings section="remote" />);
		await press(".set-open", "Addresses & proxy");
		const row = [...container.querySelectorAll(".set-row")].find((one) => one.querySelector(".set-row-name")?.textContent === "192.0.2.1:9451")!;
		expect(row.querySelector('button[aria-label="Copy 192.0.2.1:9451"]')?.textContent).toBe("Copy");
	});
});

describe("state that needs the person stands first, on the warn glyph", () => {
	test("a phone that needs re-pairing leads its list", async () => {
		replaceDesks([LOCAL]);
		await draw(<Settings section="desks" />);
		const phones = [...container.querySelectorAll("section.set-group")].find((group) => group.querySelector(".set-group-title")?.textContent === "Phones")!;
		const first = phones.querySelector(".set-row")!;
		expect(first.querySelector(".set-row-name")?.textContent).toBe("iPad");
		expect(first.querySelector(".set-glyph")?.getAttribute("data-state")).toBe("warn");
	});

	test("each agent has the one thing it needs: a sign-in, an update, setting up, or nothing", async () => {
		replaceDesks([LOCAL]);
		await draw(<Settings section="agents" />);
		const row = (name: string) => container.querySelector(`[aria-label="${name}"] .set-row`)!;
		expect(row("Google Antigravity").textContent).toContain("Signed out");
		expect(row("Google Antigravity").querySelector("button")?.textContent).toBe("Sign in");
		expect(row("Claude Code").querySelector("button")?.textContent).toBe("Update");
		expect(row("Codex").querySelector("button")).toBeNull();
		expect(row("Codex").querySelector(".set-value")?.textContent).toBe("Up to date");
		const missing = container.querySelector('section[aria-label="Not installed"]')!;
		expect([...missing.querySelectorAll(".set-row-name")].map((one) => one.textContent)).toEqual(["Grok Build", "Other agents"]);
		expect(missing.querySelector(".set-key")?.textContent).toContain("Set up");
	});

	test("another desk's agents are another page: a sign-in under way ends on the desk it was for, and shows on no other", async () => {
		replaceDesks([LOCAL, SERVER]);
		setActiveDesk(SERVER.id);
		ANSWERS["backend.auth.start"] = { id: "one" };
		ANSWERS["backend.auth.poll"] = { state: "running", output: "", method: "agent" };
		await draw(<Settings section="agents" />);
		const row = () => container.querySelector('[aria-label="Google Antigravity"] .set-row')!;
		await press('[aria-label="Google Antigravity"] .set-key');
		expect(row().textContent).toContain("Finish in your browser");
		asked = [];
		await act(async () => setActiveDesk(LOCAL.id));
		await draw(<Settings section="agents" />);
		expect(asked).toContain("backend.auth.cancel");
		expect(asked).toContain("harness.updates");
		expect(row().textContent).toContain("Signed out");
		expect(row().querySelector("button")?.textContent).toBe("Sign in");

		// Gone wrong, with an update to have: both, the older agent perhaps the reason.
		ANSWERS["backend.auth.poll"] = { state: "failed", output: "", error: "The agent could not finish signing in." };
		const updates = ANSWERS["harness.updates"] as { harnesses: unknown[] };
		updates.harnesses.push({ backendId: "antigravity-acp", name: "Google Antigravity", state: "available", version: "1.5.0", latest: "1.5.27", canUpdate: true });
		await act(async () => setActiveDesk(SERVER.id));
		await draw(<Settings section="agents" />);
		expect([...row().querySelectorAll("button")].map((one) => one.textContent)).toEqual(["Sign in"]);
		await press('[aria-label="Google Antigravity"] .set-key');
		expect([...row().querySelectorAll("button")].map((one) => one.textContent)).toEqual(["Update", "Try again"]);
		updates.harnesses.pop();
	});
});
