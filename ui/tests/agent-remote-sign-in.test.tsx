import { afterEach, beforeEach, expect, test } from "bun:test";
import type { Window } from "happy-dom";
import type { Root } from "react-dom/client";
import { installDom } from "./dom";

// An agent signed in on a desk on another computer: its login's page opens
// in this computer's browser, this app catches what the browser comes back
// to, and that goes to the desk the sign-in was started on and no other.

Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }) } });
const { replaceDesks, setActiveDesk, wireFor } = await import("../src/desks");
const { SignInRow } = await import("../src/components/AgentRowSignIn");

const URL_ASKED = "https://auth.openai.com/oauth/authorize?redirect_uri=http%3A%2F%2F127.0.0.1%3A1455%2Fauth%2Fcallback&state=s";
const CAUGHT = "http://127.0.0.1:1455/auth/callback?code=secret-code&state=s";
const local = { id: "local", name: "Local", kind: "local" as const, origin: "ws://local", token: "t" };
const pi = { id: "pi", name: "pi4", kind: "remote" as const, origin: "ws://pi", token: "t", state: "open" as const };

type Status = { state: "running" | "succeeded" | "failed"; output: string; error?: string; method?: "agent" | "terminal"; open?: string; code?: string; confirming?: boolean };
/** What the desk answers a poll, in turn; the last again once they run out. */
let polls: Status[];
let began: "ready" | "taken" | Error;
let refused: string | null;
let returned: (outcome: unknown) => void;
let sent: { desk: string; cmd: string; params: Record<string, unknown> }[];
let shell: { cmd: string; args: Record<string, unknown> }[];
let landed: number;

let dom: Window;
let act: typeof import("react").act;
let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;

beforeEach(async () => {
	({ dom, teardown } = installDom({ ResizeObserver: class { observe() {} unobserve() {} disconnect() {} } }));
	polls = [{ state: "running", output: "", method: "agent", open: URL_ASKED }, { state: "running", output: "", method: "agent" }];
	began = "ready";
	refused = null;
	sent = [];
	shell = [];
	landed = 0;
	replaceDesks([local, pi]);
	setActiveDesk("pi");
	for (const desk of ["local", "pi"]) {
		wireFor(desk).command = (async (cmd: string, params: Record<string, unknown>) => {
			sent.push({ desk, cmd, params });
			if (cmd === "backend.auth.start") return { id: "attempt-1" };
			if (cmd === "backend.auth.poll") return polls.length > 1 ? polls.shift() : polls[0];
			if (cmd === "backend.auth.return" && refused !== null) throw new Error(refused);
			return null;
		}) as never;
	}
	(dom as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
		invoke: async (cmd: string, args: Record<string, unknown>) => {
			shell.push({ cmd, args });
			if (cmd === "signin_return_begin") {
				if (began instanceof Error) throw began;
				return began;
			}
			if (cmd === "signin_return_wait") return new Promise((resolve) => (returned = resolve));
			return null;
		},
	};
	act = (await import("react")).act;
	container = document.createElement("div");
	document.body.append(container);
	root = (await import("react-dom/client")).createRoot(container);
	await act(async () => root.render(<SignInRow backendId="codex-acp" name="Codex" idle={<span>Signed out</span>} onLanded={() => landed++} />));
});
afterEach(async () => {
	await act(async () => root.unmount());
	replaceDesks([]);
	await teardown();
});

const settle = (ms = 0) => act(async () => new Promise((resolve) => setTimeout(resolve, ms)));
const key = () => container.querySelector<HTMLButtonElement>(".set-key")!;
const sheet = () => document.querySelector<HTMLElement>('[role="dialog"]');
const field = () => sheet()?.querySelector<HTMLInputElement>("#agent-return") ?? null;
const asked = (cmd: string) => sent.filter((one) => one.cmd === cmd);
const order = () => shell.map(({ cmd }) => cmd);
async function signIn() {
	await act(async () => key().click());
	await settle();
	await settle();
}
async function paste(address: string) {
	const input = field()!;
	await act(async () => {
		Object.getOwnPropertyDescriptor(Object.getPrototypeOf(input), "value")!.set!.call(input, address);
		input.dispatchEvent(new (dom as unknown as typeof globalThis).Event("input", { bubbles: true }));
	});
	await act(async () => sheet()!.querySelector<HTMLButtonElement>('button[type="submit"]')!.click());
	await settle();
}

test("the app listens before the browser opens, and what it catches goes to the desk that asked, whichever is open by then", async () => {
	await signIn();
	expect(order()).toEqual(["signin_return_begin", "plugin:opener|open_url", "signin_return_wait"]);
	// Whose it is goes by the agent: the app knows where that agent's own login returns.
	expect(shell[0]?.args).toEqual({ deskId: "pi", loginId: "attempt-1", authorizationUrl: URL_ASKED, whose: { backendId: "codex-acp" } });
	expect(container.textContent).toContain("Finish in your browser");
	expect(sheet()).toBeNull();

	setActiveDesk("local");
	await act(async () => returned({ outcome: "caught", callbackUrl: CAUGHT }));
	expect(asked("backend.auth.return")).toEqual([{ desk: "pi", cmd: "backend.auth.return", params: { backendId: "codex-acp", id: "attempt-1", callbackUrl: CAUGHT } }]);
	polls = [{ state: "succeeded", output: "" }];
	await settle(260);
	expect(landed).toBe(1);
	expect(container.textContent).toContain("Signed in");
	expect(container.textContent).not.toContain("secret-code");
	expect(sent.some((one) => one.desk === "local")).toBe(false);
	// Nothing goes on listening once it is done.
	expect(order()).toContain("signin_return_cancel");
});

test("where the app cannot listen the browser still opens, and the address it ended on is pasted", async () => {
	for (const how of ["taken", new Error("no such login")] as const) {
		began = how;
		refused = "That address is not this sign-in's.";
		polls = [{ state: "running", output: "", method: "agent", open: URL_ASKED }, { state: "running", output: "", method: "agent" }];
		await signIn();
		expect(order()).toContain("plugin:opener|open_url");
		expect(order()).not.toContain("signin_return_wait");
		expect(field()).not.toBeNull();
		await paste(" http://elsewhere ");
		expect(sheet()?.textContent).toContain("Sign-in not finished");
		refused = null;
		await paste(CAUGHT);
		expect(asked("backend.auth.return").at(-1)?.params["callbackUrl"]).toBe(CAUGHT);
		expect(sheet()).toBeNull();
		expect(container.textContent).toContain("Finish in your browser");
		await act(async () => key().click());
	}
});

test("a return that stopped coming is pasted instead", async () => {
	await signIn();
	await act(async () => returned({ outcome: "closed" }));
	expect(field()).not.toBeNull();
});

test("a page that shows a code comes back to nothing: it is opened and nothing listens", async () => {
	polls = [{ state: "running", output: "", method: "agent", open: "https://meta.example/device?code=AB" }, { state: "running", output: "", method: "agent" }];
	await signIn();
	expect(order()).toEqual(["plugin:opener|open_url"]);
	expect(sheet()).toBeNull();
	expect(container.textContent).toContain("Finish in your browser");
});

test("a terminal login that asks for the browser shows no terminal", async () => {
	polls = [{ state: "running", output: "Opening browser", method: "terminal" }];
	await signIn();
	expect(sheet()).toBeNull();
	expect(container.textContent).toContain("Signing in");
	polls = [{ state: "running", output: "", method: "terminal", open: URL_ASKED }, { state: "running", output: "", method: "terminal" }];
	await settle(260);
	expect(sheet()).toBeNull();
	expect(container.textContent).toContain("Finish in your browser");
});

test("a terminal login that is over leaves no terminal up while the desk checks it", async () => {
	polls = [{ state: "running", output: "", method: "terminal", confirming: true }];
	await signIn();
	expect(sheet()).toBeNull();
	expect(container.textContent).toContain("Finishing sign-in");
	polls = [{ state: "succeeded", output: "" }];
	await settle(260);
	expect(container.textContent).not.toContain("Finishing sign-in");
});

test("Cancel ends it on the desk and stops listening", async () => {
	await signIn();
	await act(async () => key().click());
	expect(asked("backend.auth.cancel")).toEqual([{ desk: "pi", cmd: "backend.auth.cancel", params: { backendId: "codex-acp", id: "attempt-1" } }]);
	expect(order().at(-1)).toBe("signin_return_cancel");
	expect(container.textContent).toContain("Signed out");
});

test("a login by code shows its code and page, and nothing listens; the other way starts again without one", async () => {
	const page = "https://auth.openai.com/codex/device";
	const running: Status = { state: "running", output: "", method: "agent" };
	polls = [{ ...running, open: page, code: "ABCD-EF123" }, running];
	await signIn();
	expect(sheet()?.textContent).toContain("ABCD-EF123");
	expect(order()).toEqual([]);
	const press = (words: string) => act(async () => [...sheet()!.querySelectorAll("button")].find((one) => one.textContent === words)!.click());
	await press("Copy code and open page");
	await settle();
	expect(shell.at(-1)).toMatchObject({ cmd: "plugin:opener|open_url", args: { url: page } });
	polls = [running];
	await press("Sign in without a code");
	await settle();
	expect(asked("backend.auth.cancel")).toHaveLength(1);
	expect(asked("backend.auth.start").at(-1)?.params["withoutCode"]).toBe(true);
	expect(sheet()).toBeNull();
});

test("a code for another page than the agent's own is not shown: the sign-in goes by the browser, or fails if a code comes back", async () => {
	polls = [{ state: "running", output: "", method: "agent", open: "https://microsoft.com/devicelogin", code: "ABCD-EF123" }];
	await signIn();
	await settle();
	expect(sheet()).toBeNull();
	expect(order()).not.toContain("plugin:opener|open_url");
	expect(asked("backend.auth.start").map((one) => one.params["withoutCode"])).toEqual([undefined, true]);
	expect(asked("backend.auth.cancel")).toHaveLength(2);
	expect(container.textContent).toContain("Sign-in didn't finish");
});
