import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test";
import type { Window } from "happy-dom";
import type { Root } from "react-dom/client";
import type { Handlers } from "../src/wire";
import { installDom } from "./dom";

// React and the window's modules read the DOM when they first load, so they load with one in place.
const observer = { ResizeObserver: class { observe() {} unobserve() {} disconnect() {} } };
const boot = installDom(observer);
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { Settings } = await import("../src/components/Settings");
const { FlatPage } = await import("../src/components/settings/Page");
const { AddRow, Confirm, EmptyRow, FieldRow, FormFoot, ListRow, OpenRow, RowKey } = await import("../src/components/settings/Rows");
const { LOCAL_DESK, replaceDesks, setActiveDesk } = await import("../src/desks");
const { Wire } = await import("../src/wire");
await boot.teardown();

let dom: Window;
let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;

/* Ids of this file's own, so a name another file's links kept for a desk never reads here. */
const LOCAL = { id: LOCAL_DESK, name: "This computer", kind: "local" as const, origin: "ws://local", token: "t" };
const SERVER = { id: "sfp-server", name: "s223265.wholesaleinternet.net", kind: "remote" as const, origin: "ws://server", token: "t", state: "open" as const };

/** What a desk answers, enough for every page to draw its lists. */
const ANSWERS: Record<string, unknown> = {
	"backends.list": [],
	"models.list": [],
	"providers.list": [{ id: "anthropic", name: "Anthropic", credentialKinds: ["api_key"], modelDiscovery: true }],
	"credential.list": [{ id: "c1", providerId: "anthropic", credentialKind: "api_key", label: "Anthropic", revoked: false, createdAt: 0, updatedAt: 0 }],
	"capabilities.options": { images: { options: [] }, stt: { options: [] }, tts: { options: [] }, dispatcher: { options: [] }, spending: { budgets: [] } },
	"websearch.status": { providers: [{ provider: "exa", name: "Exa", enabled: true, hasKey: false }] },
	"skills.list": [{ source: "builtin", name: "hotline", description: "How to work here.", path: "/w/hotline" }],
	"secrets.list": [{ name: "GITHUB_TOKEN", updatedAt: 0, kind: "variable", use: "auto" }],
	"secrets.services": [],
	"computer.cookies.sources": { sources: [], blocked: [] },
	"computer.cookies.holders": [],
	"computer.runtimes": [],
	"computer.releases": { floor: "", repository: "", releases: [] },
	"inbound.list": [{ id: "i1", type: "github", name: "hotline repo", teammates: [], maxLevel: "note", rate: 10, createdAt: 0 }],
	"remote.status": { enabled: true, host: "all", endpoint: null, endpoints: [], addresses: [], devices: [{ id: "d1", name: "Phone", pairedAt: 0, role: "owner", publicKey: "k" }], error: null, relay: null, publicUrl: null },
	"remote.relays": [],
	"desks.links": [],
	"harness.updates": { harnesses: [], checkedAt: 1 },
	"voice.models": [],
};

beforeEach(() => {
	({ dom, teardown } = installDom(observer));
	(dom as unknown as { __hotlineDesk: unknown }).__hotlineDesk = { platform: "macos", origin: "ws://local", token: "t", version: "0.51.0" };
	spyOn(Wire.prototype, "subscribe").mockImplementation(((target: unknown, handlers: Handlers<unknown, unknown>) => {
		if (target === "room") handlers.snapshot([{ kind: "setting", id: "mcpServers", value: [{ id: "m1", type: "http", name: "Linear", url: "https://mcp.linear.app/mcp", auth: { mode: "none" } }] }]);
		return () => {};
	}) as InstanceType<typeof Wire>["subscribe"]);
	spyOn(Wire.prototype, "command").mockImplementation((async (cmd: string) => ANSWERS[cmd] ?? []) as InstanceType<typeof Wire>["command"]);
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

/** Each group's name on its rule, with where it is kept at the rule's end, if anything is said there. */
function rules(): [string, string | null][] {
	return [...container.querySelectorAll(".flat-group > h3")].map((head) => [
		head.querySelector(".spine-rule-title")?.textContent ?? "",
		head.querySelector(".flat-where")?.textContent?.replace(", kept on ", "") ?? null,
	]);
}

describe("the flat idioms", () => {
	test("a row that opens is one key: its words, a quiet value, a chevron", async () => {
		const opened: string[] = [];
		await draw(<OpenRow title="Anthropic" detail="API key" value="Chat" onOpen={() => opened.push("anthropic")} />);
		const row = container.querySelector<HTMLButtonElement>("button.flat-open")!;
		expect(row.querySelector(".group-row-title")?.textContent).toBe("Anthropic");
		expect(row.querySelector(".group-row-detail")?.textContent).toBe("API key");
		expect(row.querySelector(".flat-value")?.textContent).toBe("Chat");
		expect(row.querySelector(".flat-chevron")).not.toBeNull();
		await act(async () => row.click());
		expect(opened).toEqual(["anthropic"]);
	});

	test("a row of a list keeps its own keys at its right end, a taking-away one in danger ink", async () => {
		const pressed: string[] = [];
		await draw(
			<ListRow title="iPad" detail="Companion">
				<RowKey danger onClick={() => pressed.push("revoke")}>
					Revoke
				</RowKey>
			</ListRow>,
		);
		const key = container.querySelector<HTMLButtonElement>(".flat-list-row > .flat-keys > button.flat-key")!;
		expect(key.textContent).toBe("Revoke");
		expect(key.classList.contains("flat-key-danger")).toBe(true);
		await act(async () => key.click());
		expect(pressed).toEqual(["revoke"]);
	});

	test("adding is one quiet row with a plus, and it can wait", async () => {
		let added = 0;
		await draw(<AddRow label="Add server" onAdd={() => added++} />);
		const add = container.querySelector<HTMLButtonElement>("button.flat-add")!;
		expect(add.textContent).toBe("Add server");
		expect(add.querySelector("svg")).not.toBeNull();
		await act(async () => add.click());
		expect(added).toBe(1);
		await draw(<AddRow label="Add server" disabled onAdd={() => added++} />);
		expect(container.querySelector<HTMLButtonElement>("button.flat-add")!.disabled).toBe(true);
	});

	test("an empty list says so on a quiet row", async () => {
		await draw(<EmptyRow>No servers yet.</EmptyRow>);
		expect(container.querySelector("p.flat-empty")?.textContent).toBe("No servers yet.");
	});

	test("a form's row labels its real field, and its foot holds a note and its keys", async () => {
		await draw(
			<>
				<FieldRow label="Name" htmlFor="sfp-name">
					<input id="sfp-name" className="field" />
				</FieldRow>
				<FormFoot note="Kept on this machine.">
					<button type="submit">Save</button>
				</FormFoot>
			</>,
		);
		expect(container.querySelector('label.flat-field-label[for="sfp-name"]')?.textContent).toBe("Name");
		expect(container.querySelector(".flat-field-control > input#sfp-name")).not.toBeNull();
		expect(container.querySelector(".flat-form-foot .flat-form-note")?.textContent).toBe("Kept on this machine.");
	});

	test("taking something away is asked again in place, and Keep can wait while it is under way", async () => {
		const said: string[] = [];
		await draw(<Confirm keep="Cancel" act="Remove" busy holdKeep onKeep={() => said.push("keep")} onAct={() => said.push("act")} />);
		const [keep, act_] = [...container.querySelectorAll<HTMLButtonElement>(".flat-keys > button")];
		expect([keep?.textContent, act_?.textContent]).toEqual(["Cancel", "Remove"]);
		expect(keep?.disabled).toBe(true);
		expect(act_?.disabled).toBe(true);
		expect(act_?.classList.contains("text-danger")).toBe(true);
		await draw(<Confirm act="Forget" onKeep={() => said.push("keep")} onAct={() => said.push("act")} />);
		const keys = [...container.querySelectorAll<HTMLButtonElement>(".flat-keys > button")];
		expect(keys.map((one) => one.textContent)).toEqual(["Keep", "Forget"]);
		await act(async () => keys[1]!.click());
		expect(said).toEqual(["act"]);
	});

	test("a page is its 22px title, a back key when it has somewhere to go back to, and the flat column", async () => {
		let back = 0;
		await draw(
			<FlatPage title="Linear" onBack={() => back++}>
				<p>body</p>
			</FlatPage>,
		);
		expect(container.querySelector("h2.settings-flat-title")?.textContent).toBe("Linear");
		expect(container.querySelector(".pane-column.settings-flat > p")?.textContent).toBe("body");
		await act(async () => container.querySelector<HTMLButtonElement>('button[aria-label="Back to the team"]')!.click());
		expect(back).toBe(1);
	});
});

const PAGES = ["desks", "providers", "voice", "tools", "skills", "computer", "secrets", "inbound", "remote", "updates"] as const;

describe("every settings page is flat", () => {
	for (const section of PAGES) {
		test(`${section}: ruled groups on the page, no cards`, async () => {
			replaceDesks([LOCAL, SERVER]);
			setActiveDesk(LOCAL.id);
			await draw(<Settings section={section} />);
			expect(container.querySelector(".settings-flat")).not.toBeNull();
			expect(container.querySelector("h2.settings-flat-title")).not.toBeNull();
			expect(container.querySelector(".grouped")).toBeNull();
			expect(container.querySelector(".nt-card")).toBeNull();
			expect(container.querySelector("h3.group-title")).toBeNull();
			expect(rules().length).toBeGreaterThan(0);
		});
	}

	test("a list's add row stands at the end of its group", async () => {
		replaceDesks([LOCAL]);
		await draw(<Settings section="tools" />);
		const servers = container.querySelectorAll(".flat-group")[0]!;
		const rows = [...servers.querySelectorAll(".flat-rows > .group-row")];
		expect(rows.at(-1)?.classList.contains("flat-add")).toBe(true);
		expect(rows[0]?.classList.contains("flat-open")).toBe(true);
	});
});

describe("each group says where it is kept", () => {
	test("Desks: the desks in this window and their links are this Mac's", async () => {
		replaceDesks([LOCAL, SERVER]);
		setActiveDesk(SERVER.id);
		await draw(<Settings section="desks" />);
		expect(rules()).toEqual([["Desks in this window", "this Mac"]]);
	});

	test("Providers: the accounts, what makes images and the budgets are the active desk's", async () => {
		replaceDesks([LOCAL, SERVER]);
		setActiveDesk(SERVER.id);
		await draw(<Settings section="providers" />);
		expect(rules()).toEqual([
			["Accounts", "s223265"],
			["Use for", "s223265"],
			["Budgets", "s223265"],
		]);
	});

	test("Updates: this app is this Mac's, the agent harnesses the active desk's", async () => {
		replaceDesks([LOCAL, SERVER]);
		setActiveDesk(SERVER.id);
		await draw(<Settings section="updates" />);
		expect(rules()).toEqual([
			["App", "this Mac"],
			["Agent harnesses", "s223265"],
		]);
	});

	test("Tools and Secrets are the active desk's", async () => {
		replaceDesks([LOCAL, SERVER]);
		setActiveDesk(SERVER.id);
		await draw(<Settings section="tools" />);
		expect(rules()).toEqual([
			["MCP servers", "s223265"],
			["Web search", "s223265"],
		]);
		await draw(<Settings section="secrets" />);
		expect(rules()[0]).toEqual(["Stored", "s223265"]);
	});

	test("Voice's calls mix the desk's choices with this Mac's, so their rule says no place", async () => {
		replaceDesks([LOCAL, SERVER]);
		setActiveDesk(SERVER.id);
		await draw(<Settings section="voice" />);
		expect(rules()).toEqual([["Calls", null]]);
	});

	test("with one desk in the window, no page says where anything is kept", async () => {
		replaceDesks([LOCAL]);
		for (const section of PAGES) {
			await draw(<Settings section={section} />);
			expect(container.querySelector(".flat-where")).toBeNull();
		}
	});
});
