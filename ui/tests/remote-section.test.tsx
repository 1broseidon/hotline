import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test";
import type { Window } from "happy-dom";
import { act } from "react";
import type { Root } from "react-dom/client";
import { installDom } from "./dom";

// React DOM decides whether there is a DOM when it first loads, for every
// file after this one too: it loads with one in place.
const boot = installDom();
const { createRoot } = await import("react-dom/client");
const { ConnectionSection } = await import("../src/components/ConnectionSection");
const { PairedDesktops, Phones } = await import("../src/components/Phones");
const { useRemoteAccess } = await import("../src/components/remoteAccess");
const { replaceDesks, wireFor, setActiveDesk } = await import("../src/desks");
const { Settings } = await import("../src/components/Settings");
const { refreshSpaces } = await import("../src/spaces");
const local = { id: "local", name: "This computer", kind: "local" as const, origin: "http://127.0.0.1:2", token: "t" };
await boot.teardown();

// No desk, sockets, native shell, or real clock: drive the mounted UI at its wire boundary.
const epoch = 1_800_000_000_000;
const owner = { id: "owner-test", name: "Test owner", role: "owner", pairedAt: epoch, publicKey: "owner-key" };
const companion = { id: "companion-test", name: "Test companion", role: "companion", pairedAt: epoch, publicKey: "companion-key" };
const enabled = {
	enabled: true, host: "all", endpoint: "https://192.0.2.1:8788",
	endpoints: ["https://192.0.2.1:8788", "https://[2001:db8::1]:8788"],
	addresses: ["192.0.2.1", "2001:db8::1"], devices: [], error: null,
};
function sealed(id = "invitation-test", expiresAt = epoch + 120_000) {
	return { id, expiresAt, qrSvg: `<svg>${id}</svg>`, link: `hotline://pair?p=${id}` };
}
function deferred<T>() {
	let resolve!: (value: T) => void;
	let reject!: (reason: unknown) => void;
	const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
	return { promise, resolve, reject };
}
type Call = { cmd: string; params: Record<string, unknown> };
let calls: Call[];
let respond: (call: Call) => unknown;
let now: number;
let intervals: Map<number, () => void>;
let root: Root | null;
let container: HTMLDivElement;
let dom: Window;
let restores: (() => void)[];
let teardown: () => Promise<void>;
let clipboard: string[];
/** What the open desk's hello lets this seat do: the desk's own window's, unless a test says otherwise. */
let granted: string[];

beforeEach(() => {
	restores = [];
	({ dom, teardown } = installDom());
	clipboard = [];
	const copy = spyOn(dom.navigator.clipboard, "writeText").mockImplementation(async (text) => { clipboard.push(text); });
	restores.push(() => copy.mockRestore());
	now = epoch;
	const date = spyOn(Date, "now").mockImplementation(() => now);
	restores.push(() => date.mockRestore());
	intervals = new Map();
	let timerId = 0;
	const schedule = spyOn(globalThis, "setInterval").mockImplementation(((callback: () => void) => {
		const id = ++timerId;
		intervals.set(id, callback);
		return id;
	}) as typeof setInterval);
	const clear = spyOn(globalThis, "clearInterval").mockImplementation((id) => { intervals.delete(Number(id)); });
	restores.push(() => schedule.mockRestore(), () => clear.mockRestore());
	calls = [];
	respond = ({ cmd, params }) => {
		if (cmd === "remote.status") return enabled;
		if (cmd === "remote.configure") return { ...enabled, ...params };
		if (cmd === "remote.revoke") return enabled;
		if (cmd === "remote.pairing") return params["id"] ? null : sealed();
		throw new Error(`Unexpected command ${cmd}`);
	};
	replaceDesks([local]);
	const wire = wireFor(local.id);
	const command = spyOn(wire, "command").mockImplementation((async (cmd: string, params: Record<string, unknown>) => {
		// The servers paired only as a relay are relay-picker.test.tsx's.
		if (cmd === "remote.relays") return [];
		const call = { cmd, params };
		calls.push(call);
		return respond(call);
	}) as typeof wire.command);
	restores.push(() => command.mockRestore());
	granted = ["agentSwitch", "deskLinks", "deskInvitations"];
	const can = spyOn(wire, "can").mockImplementation((name: string) => granted.includes(name));
	restores.push(() => can.mockRestore());
	container = document.createElement("div");
	document.body.append(container);
	root = createRoot(container);
});
afterEach(async () => {
	await unmount();
	replaceDesks([]);
	for (const restore of restores.reverse()) restore();
	await teardown();
});
/** Settings › Connection: the switch, the listener and its addresses, the relays. */
async function mount() { await act(async () => { root!.render(<ConnectionSection />); }); }
/** The phones and paired desktops of Settings › Devices, on the one reading of remote access they share. */
function PairedHere() {
	const remote = useRemoteAccess();
	return <><PairedDesktops remote={remote} /><Phones remote={remote} /></>;
}
async function devices() { await act(async () => { root!.render(<PairedHere />); }); }
async function unmount() { await act(async () => { root?.unmount(); root = null; }); }
async function tick(ms = 2000) {
	await act(async () => {
		now += ms;
		for (const [id, callback] of [...intervals]) if (intervals.has(id)) callback();
	});
}
async function settle(action: () => void) { await act(async () => { action(); }); }
function text() { return container.textContent ?? ""; }
function button(label: string) {
	const found = [...container.querySelectorAll("button")].find((node) => node.textContent === label);
	if (!found) throw new Error(`Missing button ${label}: ${text()}`);
	return found;
}
async function click(label: string) { await settle(() => button(label).click()); }
/** Chooses `item` from the picker labelled `label`; the menu opens over the whole document. */
async function pick(label: string, item: string) {
	await settle(() => (container.querySelector(`[aria-label="${label}"]`) as HTMLButtonElement).click());
	const found = [...document.querySelectorAll<HTMLElement>('[role="menuitem"], [role="menuitemradio"]')].find((node) => node.textContent?.startsWith(item));
	if (!found) throw new Error(`Missing ${item} in ${label}`);
	await settle(() => found.click());
}
async function back() { await settle(() => container.querySelector<HTMLButtonElement>(".set-back")!.click()); }
/** A taking-away is asked again in place: the row's key, then the danger button. */
async function revoke(nth = 0) {
	await settle(() => [...container.querySelectorAll<HTMLButtonElement>("button")].filter((node) => node.textContent === "Revoke")[nth]!.click());
	await settle(() => container.querySelector<HTMLButtonElement>(".set-confirm .set-danger")!.click());
}
function pairingCalls() { return calls.filter(({ cmd }) => cmd === "remote.pairing"); }
function polls() { return pairingCalls().filter(({ params }) => params["id"] && !params["cancel"]); }
function cancellations() { return pairingCalls().filter(({ params }) => params["cancel"]); }

describe("Link a phone to a Space", () => {
	const space = { id: "11111111-1111-4111-8111-111111111111", name: "Studio" };
	const hostCode = { ...sealed("root"), url: "hotline://pair?v=2&root" };
	const serverCode = { ...sealed("server"), url: "hotline://pair?v=2&server" };

	async function openSpace(peerAnswer: () => unknown = () => serverCode, others: string[] = []) {
		const peers = ["Powerhouse", ...others].map((id) => ({ ...local, id, name: id, kind: "remote" as const, state: "open" as const, key: `key-${id}`, paired: id !== "Mini" }));
		replaceDesks([local, ...peers]);
		setActiveDesk("Powerhouse");
		const remote: (Call & { desk: string })[] = [];
		for (const { id } of peers) {
			const line = wireFor(id);
			const connection = spyOn(line, "onConnection").mockImplementation((read) => { read(id === "Offline" ? "closed" : "open"); return () => {}; });
			const can = spyOn(line, "can").mockImplementation((name) => id !== "Restricted" && (name === "deskInvitations" || (id !== "Beta1" && name === "spacePhone")));
			const command = spyOn(line, "command").mockImplementation((async (cmd: string, params: Record<string, unknown>) => {
				if (cmd === "spaces.status") return id === "Other" ? { ...space, id: "22222222-2222-4222-8222-222222222222" } : space;
				remote.push({ desk: id, cmd, params });
				if (cmd === "spaces.pair_phone") {
					if (id === "Broken") throw new Error("secret invitation");
					return peerAnswer();
				}
				return null;
			}) as typeof line.command);
			restores.push(() => command.mockRestore(), () => can.mockRestore(), () => connection.mockRestore());
		}
		const fallback = respond;
		respond = (call) => call.cmd === "spaces.status" ? space : call.cmd === "spaces.pair_phone" ? hostCode : fallback(call);
		await settle(refreshSpaces);
		await settle(() => root!.render(<Settings section="desks" />));
		return remote;
	}

	test("a remote conversation uses the local QR and only connected owner desks in the same verified Space", async () => {
		const remote = await openSpace(undefined, ["Offline", "Restricted", "Beta1", "Other", "Broken"]);
		// At rest the group is only phones: what a code links to is said beside the code, once it is asked for.
		for (const words of ["Link to", "Space · Studio", "Owner access:", "automatically gets owner access", "Not included yet"]) expect(text()).not.toContain(words);
		expect(container.querySelector('[aria-label="Pairing code"]')).toBeNull();
		// Phones, paired desktops and Invite from this desk stand on one read of remote access.
		expect(text()).toContain("Invite from this desk");
		expect(calls.filter((call) => call.cmd === "remote.status")).toHaveLength(1);
		expect(container.querySelector('[aria-label="Mobile pairing"]')?.textContent).not.toContain("Other");
		expect(remote).toEqual([]);
		expect(calls.some((call) => call.cmd === "spaces.pair_phone")).toBe(false);
		await click("Link a phone");
		const callout = container.querySelector('[aria-label="Pairing code"]')!;
		expect(callout.querySelector("img")).not.toBeNull();
		expect(callout.textContent).toContain("Link toOne scanSpace · Studio");
		expect(callout.textContent).toContain("automatically gets owner access");
		expect(callout.textContent).toMatch(/Owner access: [^,]+, Powerhouse/);
		// A desk left out is a plain note there: nothing the person must act on.
		expect([...callout.querySelectorAll(".set-foot")].filter((foot) => /danger|accent|warn/.test(foot.className))).toHaveLength(0);
		expect(remote).toEqual(["Powerhouse", "Broken"].map((desk) => ({ desk, cmd: "spaces.pair_phone", params: { id: space.id, deskId: desk, members: [] } })));
		expect(calls.at(-1)).toEqual({ cmd: "spaces.pair_phone", params: { id: space.id, deskId: "local", members: [{ deskId: "Powerhouse", url: serverCode.url }] } });
		expect(text()).toContain("Not included yet: Offline, Restricted, Beta1, Broken");
		expect(text()).not.toContain("secret invitation");
		expect(container.querySelectorAll("img")).toHaveLength(1);
		expect(container.querySelector("img")?.getAttribute("src")).toContain("root");
		await click("Copy link");
		expect(clipboard).toEqual([hostCode.url]);
		await click("Cancel");
		expect(cancellations().map((c) => c.params["id"])).toEqual(["root"]);
		expect(remote.at(-1)).toEqual({ desk: "Powerhouse", cmd: "remote.pairing", params: { id: "server", cancel: true } });
	});

	test("a Space code includes the paired invitation and leaves a member-only desk to the signed list", async () => {
		const fallback = respond;
		respond = (call) => call.cmd === "spaces.members" ? {
			space, devices: [], log: [], records: [], comms: true,
			desks: ["Studio", "Powerhouse", "Mini"].map((id) => ({
				deskId: id, key: `key-${id}`, name: id, self: id === "Studio", kind: "desktop", state: "inSpace",
			})),
		} : fallback(call);
		const remote = await openSpace(undefined, ["Mini"]);
		const host = respond;
		respond = (call) => {
			// The host has a saved owner pin for Powerhouse alone.
			if (call.cmd === "spaces.pair_phone" && (call.params["members"] as { deskId: string }[]).some((m) => m.deskId !== "Powerhouse"))
				throw new Error("Check the desks in this Space and start pairing again.");
			return host(call);
		};
		await click("Link a phone");
		expect(remote.filter((call) => call.cmd === "spaces.pair_phone").map((call) => call.desk)).toEqual(["Powerhouse"]);
		expect(calls.find((call) => call.cmd === "spaces.pair_phone")?.params).toEqual({
			id: space.id, deskId: "local", members: [{ deskId: "Powerhouse", url: serverCode.url }],
		});
		expect(container.querySelector('[aria-label="Pairing code"] img')?.getAttribute("src")).toContain("root");
		expect(text()).toContain("every desk in Studio");
		expect(text()).not.toContain("Not included yet: Mini");
	});

	test("this desk only issues the usual local QR without asking a member", async () => {
		const remote = await openSpace();
		await click("Link a phone");
		expect(container.querySelector("img")?.getAttribute("src")).toContain("root");
		// Choosing the other answer closes the Space's code and its members', and asks for this desk's own.
		await pick("Phone access", "This desk only");
		expect(cancellations().map((c) => c.params["id"])).toEqual(["root"]);
		expect(remote.at(-1)).toEqual({ desk: "Powerhouse", cmd: "remote.pairing", params: { id: "server", cancel: true } });
		expect(pairingCalls().at(-1)).toEqual({ cmd: "remote.pairing", params: { kind: "phone", cancel: false } });
		expect(container.querySelector("img")?.getAttribute("src")).toContain("invitation-test");
		expect(text()).toContain("Link toOne deskThis desk only");
		expect(text()).not.toContain("automatically gets owner access");
		// The choice stands for the next code, which asks no member.
		const asked = remote.length;
		await click("Cancel");
		expect(container.querySelector('[aria-label="Pairing code"]')).toBeNull();
		await click("Link a phone");
		expect(pairingCalls().at(-1)).toEqual({ cmd: "remote.pairing", params: { kind: "phone", cancel: false } });
		expect(remote).toHaveLength(asked);
	});

	test("a host refusal cancels issued members and never echoes their URLs", async () => {
		const remote = await openSpace();
		respond = () => { throw new Error(`Check the desks in this Space and start pairing again. ${serverCode.url}`); };
		await click("Link a phone");
		expect(remote.at(-1)?.params).toEqual({ id: "server", cancel: true });
		expect(text()).toContain("Couldn't link a phone");
		await click("Details");
		expect(text()).not.toContain(serverCode.url);
		expect(text()).not.toContain("Check remote access");
		expect(container.querySelector("img")).toBeNull();
	});

	test("a rejected Space invitation gives the desk guidance", async () => {
		await openSpace();
		const reason = "Check the desks in this Space and start pairing again.";
		respond = () => { throw new Error(reason); };
		await click("Link a phone");
		await click("Details");
		expect(text()).toContain(reason);
	});

	test("at most 24 peers are previewed and asked for invitations", async () => {
		const remote = await openSpace(undefined, Array.from({ length: 24 }, (_, index) => `Desk ${index + 1}`));
		await click("Link a phone");
		expect(text()).toContain("Not included yet: Desk 24");
		expect(remote).toHaveLength(24);
		expect(calls.at(-1)?.params["members"]).toHaveLength(24);
	});

	test("a silent desk does not hold up the QR and a late invitation is cancelled", async () => {
		const pending = deferred<unknown>();
		const remote = await openSpace(() => pending.promise);
		const original = globalThis.setTimeout;
		let expire!: () => void;
		const timer = spyOn(globalThis, "setTimeout").mockImplementation(((fn: () => void, ms: number) => {
			if (ms !== 10_000) return original(fn, ms);
			expire = fn;
			return 0;
		}) as typeof setTimeout);
		restores.push(() => timer.mockRestore());
		await click("Link a phone");
		await settle(expire);
		expect(text()).toContain("Not included yet: Powerhouse");
		expect(calls.at(-1)?.params["members"]).toEqual([]);
		expect(container.querySelector("img")).not.toBeNull();
		await settle(() => pending.resolve(serverCode));
		expect(remote.at(-1)?.params).toEqual({ id: "server", cancel: true });
	});

	test("a late member answer after leaving is cancelled without opening a root", async () => {
		const pending = deferred<unknown>();
		const remote = await openSpace(() => pending.promise);
		await click("Link a phone");
		await unmount();
		await settle(() => pending.resolve(serverCode));
		expect(remote.at(-1)?.params).toEqual({ id: "server", cancel: true });
		expect(calls.some((call) => call.cmd === "spaces.pair_phone")).toBe(false);
	});

	for (const polled of [true, false]) {
		test(`closing ${polled ? "after" : "before"} the first poll leaves a scanned phone's member invitations intact`, async () => {
			const remote = await openSpace();
			await click("Link a phone");
			const fallback = respond;
			respond = (call) => call.params["id"] === "root" ? owner : fallback(call);
			if (polled) {
				await tick();
				expect(text()).toContain("Phone linked");
			}
			await unmount();
			expect(polls()).toHaveLength(polled ? 1 : 0);
			expect(cancellations().map((c) => c.params["id"])).toEqual(polled ? [] : ["root"]);
			expect(remote).toHaveLength(1);
		});
	}
});

describe("Connection and paired devices over the wire", () => {
	test("status, enable and listen address use wire commands, on the one Connection page", async () => {
		respond = ({ cmd, params }) => cmd === "remote.status" ? { ...enabled, enabled: false }
			: cmd === "remote.configure" ? { ...enabled, ...params, devices: [owner, companion] } : enabled;
		await mount();
		expect(calls).toEqual([{ cmd: "remote.status", params: {} }]);
		expect(container.querySelector(".set-title")?.textContent).toBe("Connection");
		// Who is paired is on Devices: no phone is listed or linked here.
		expect(container.querySelector('[aria-label="Mobile pairing"]')).toBeNull();
		await settle(() => (container.querySelector('[role="switch"]') as HTMLInputElement).click());
		expect(calls.at(-1)).toEqual({ cmd: "remote.configure", params: { enabled: true, host: "all" } });
		expect(text()).not.toContain("Test owner");
		expect(text()).not.toContain("Link a phone");
		// The listener and its addresses stand on the page itself, with no page under it to open first.
		expect([...container.querySelectorAll(".set-open")].map((node) => node.textContent?.slice(0, 7))).toEqual(["Public "]);
		expect(text()).toContain("[2001:db8::1]:8788");
		await pick("Listen on", "2001:db8::1");
		expect(calls.at(-1)).toEqual({ cmd: "remote.configure", params: { enabled: true, host: "2001:db8::1" } });
	});

	test("with remote access off the phones say so in one row, and Turn on is the desk's own command", async () => {
		respond = ({ cmd, params }) => cmd === "remote.status" ? { ...enabled, enabled: false, devices: [owner] }
			: cmd === "remote.configure" ? { ...enabled, ...params, devices: [owner, companion] } : enabled;
		await devices();
		expect(calls).toEqual([{ cmd: "remote.status", params: {} }]);
		expect(text()).toContain("Remote access is offPhones can't reach this deskTurn on");
		expect(text()).not.toContain("Link a phone");
		// A phone paired before it was turned off is still listed, and can still be revoked.
		expect(text()).toContain("Test owner");
		await click("Turn on");
		expect(calls.at(-1)).toEqual({ cmd: "remote.configure", params: { enabled: true, host: "all" } });
		expect(text()).not.toContain("Remote access is off");
		expect(button("Link a phone").disabled).toBe(false);
	});

	test("device roles and revoke use wire commands", async () => {
		respond = ({ cmd }) => cmd === "remote.status" ? { ...enabled, devices: [owner, companion] } : enabled;
		await devices();
		// Each phone's role is the mono tag after its name.
		expect([...container.querySelectorAll(".set-tag")].map((node) => node.textContent)).toEqual(["owner", "companion"]);
		expect(text()).toContain("Paired");
		await revoke();
		expect(calls.at(-1)).toEqual({ cmd: "remote.revoke", params: { deviceId: owner.id } });
		expect(text()).not.toContain("Test owner");
	});

	test("the tunnel hint names the address this desk listens on", async () => {
		let host = "all";
		respond = ({ cmd, params }) => {
			if (cmd === "remote.configure") host = String(params["host"]);
			const endpoint = host === "all" ? enabled.endpoint : `https://${host.includes(":") ? `[${host}]` : host}:8788`;
			return { ...enabled, host, endpoint, endpoints: host === "all" ? enabled.endpoints : [endpoint] };
		};
		await mount();
		const tunnel = async () => {
			await settle(() => [...container.querySelectorAll<HTMLButtonElement>(".set-open")].find((node) => node.textContent?.startsWith("Public address"))!.click());
			const said = text();
			await back();
			return said;
		};
		expect(await tunnel()).toContain("Tunnel to localhost:8788 · self-signed");
		await pick("Listen on", "192.0.2.1");
		expect(await tunnel()).toContain("Tunnel to 192.0.2.1:8788");
		await pick("Listen on", "2001:db8::1");
		expect(await tunnel()).toContain("Tunnel to [2001:db8::1]:8788");
	});

	test("a paired server is offered as a relay, and the choice is the desk's", async () => {
		const server = { id: "server-desk", name: "Grizzly", kind: "remote" as const, state: "open" as const, origin: "http://127.0.0.1:1", token: "t" };
		await mount();
		expect(container.querySelector('[aria-label="Relay"]')).toBeNull();
		await unmount();
		root = createRoot(container);
		await settle(() => replaceDesks([local, server]));
		const line = wireFor(server.id);
		const connection = spyOn(line, "onConnection").mockImplementation((read) => { read("open"); return () => {}; });
		const serves = spyOn(line, "serves").mockReturnValue(["relay"]);
		restores.push(() => connection.mockRestore(), () => serves.mockRestore());
		const relayUrl = "https://grizzly.example/relay/this-desk";
		respond = ({ cmd, params }) => cmd === "remote.relay"
			? { ...enabled, relay: { deskId: params["deskId"], name: "Grizzly", url: relayUrl, error: null } }
			: enabled;
		await mount();
		await pick("Relay", "Grizzly");
		expect(calls.at(-1)).toEqual({ cmd: "remote.relay", params: { deskId: server.id } });
		expect(text()).toContain("Also through Grizzly");
		await pick("Relay", "None");
		expect(calls.at(-1)).toEqual({ cmd: "remote.relay", params: {} });
	});

	test("linking a phone offers one sealed QR and its pairing link", async () => {
		await devices();
		expect(pairingCalls()).toHaveLength(0);
		expect(container.querySelectorAll('[aria-label="Mobile pairing"] button')).toHaveLength(1);
		await click("Link a phone");
		expect(pairingCalls()).toEqual([{ cmd: "remote.pairing", params: { kind: "phone", cancel: false } }]);
		expect(container.querySelector("img")?.getAttribute("src")).toContain(encodeURIComponent("<svg>invitation-test</svg>"));
		expect(text()).not.toContain("six digits");
		expect(text()).not.toContain("Show sealed QR");
		await click("Copy link");
		expect(clipboard).toEqual([sealed().link]);
		expect(text()).toContain("Copied");
	});

	test("paired desktops fold under the desks, are revoked there, and never offer either desk invitation", async () => {
		const desktop = { ...owner, kind: "desktop", name: "Studio" };
		respond = ({ cmd }) => cmd === "remote.status" ? { ...enabled, devices: [desktop] } : enabled;
		await devices();
		// A desktop is no phone: it is counted on its own folded row, and listed once that is opened.
		expect(text()).toContain("Paired desktopsDesktops that can open this desk1Show");
		expect(text()).toContain("Phones0");
		expect(text()).not.toContain("Studio");
		await click("Show");
		expect(text()).toContain("StudioPaired");
		// Opened, each desktop is a row of the list like the desks above it: same text edge, no indent.
		expect(container.querySelector(".set-row-kid")).toBeNull();
		expect(text()).not.toContain("Pair a desktop");
		expect(text()).not.toContain("Link teammates only");
		expect(text()).not.toContain("Link a desk");
		await revoke();
		expect(calls.at(-1)).toEqual({ cmd: "remote.revoke", params: { deviceId: desktop.id } });
		expect(text()).not.toContain("Studio");
		expect(text()).not.toContain("Paired desktops");
	});

	test("an old phone needs re-pairing and its stored access can still be revoked", async () => {
		const oldPhone = { ...owner, name: "Old phone", publicKey: undefined };
		respond = ({ cmd }) => cmd === "remote.status" ? { ...enabled, devices: [oldPhone] } : enabled;
		await devices();
		expect(text()).toContain("Old phoneownerNeeds re-pair");
		await revoke();
		expect(calls.at(-1)).toEqual({ cmd: "remote.revoke", params: { deviceId: oldPhone.id } });
		expect(text()).not.toContain("Old phone");
	});

	test("sealed QR polls null, then links exactly once without offering a manual code", async () => {
		await devices();
		await click("Link a phone");
		expect(pairingCalls()[0]).toEqual({ cmd: "remote.pairing", params: { kind: "phone", cancel: false } });
		expect(container.querySelector("img") !== null).toBe(true);
		expect(text()).not.toContain("Copy address");
		expect(container.querySelector("dl")).toBeNull();
		await tick();
		expect(polls()).toEqual([{ cmd: "remote.pairing", params: { id: "invitation-test", cancel: false } }]);
		expect(text()).not.toContain("Phone linked");
		const fallback = respond;
		respond = (call) => call.params["id"] && !call.params["cancel"] ? owner : fallback(call);
		await tick();
		expect(text()).toContain("Phone linked");
		expect(container.querySelector("img") === null).toBe(true);
		expect(text()).not.toContain("Copy link");
		const count = polls().length;
		await tick();
		await tick(120_000);
		expect(polls()).toHaveLength(count);
		expect(text()).not.toContain("Code expired");
	});

	test("expired sealed QR disappears and never polls again", async () => {
		await devices();
		await click("Link a phone");
		await tick(120_000);
		expect(text()).toContain("Code expired");
		expect(text()).not.toContain("Copy link");
		expect(container.querySelector("img") === null).toBe(true);
		expect(polls()).toHaveLength(0);
		await tick();
		expect(polls()).toHaveLength(0);
	});

	// Remote access is turned off on Connection or in another window: the page's one read of it is how Devices hears.
	for (const action of ["disable", "replace", "unmount"] as const) {
		test(`${action} cancels the sealed invitation and ignores its in-flight poll`, async () => {
			const pending = deferred<unknown>();
			const fallback = respond;
			respond = (call) => call.params["id"] && !call.params["cancel"] ? pending.promise : fallback(call);
			await devices();
			await click("Link a phone");
			await tick();
			if (action === "disable") {
				respond = (call) => call.cmd === "remote.status" ? { ...enabled, enabled: false } : call.params["id"] && !call.params["cancel"] ? pending.promise : fallback(call);
				await tick();
				expect(container.querySelector("img")).toBeNull();
				expect(text()).toContain("Remote access is off");
			}
			if (action === "replace") await click("Link a phone");
			if (action === "unmount") await unmount();
			expect(cancellations()).toEqual([{ cmd: "remote.pairing", params: { id: "invitation-test", cancel: true } }]);
			await settle(() => pending.resolve(owner));
			expect(text()).not.toContain("Phone linked");
			expect(polls()).toHaveLength(1);
			if (action === "replace") expect(container.querySelector("img")).not.toBeNull();
			if (action === "unmount") expect(intervals.size).toBe(0);
		});
	}

	test("slow polls are serialized rather than piling up every two seconds", async () => {
		const pending = deferred<unknown>();
		const fallback = respond;
		respond = (call) => call.params["id"] && !call.params["cancel"] ? pending.promise : fallback(call);
		await devices();
		await click("Link a phone");
		await tick();
		await tick();
		await tick();
		expect(polls()).toHaveLength(1);
		await settle(() => pending.resolve(null));
		await tick();
		expect(polls()).toHaveLength(2);
	});

	test("an invitation returned after unmount is cancelled instead of orphaned", async () => {
		const pending = deferred<unknown>();
		const fallback = respond;
		respond = (call) => call.cmd === "remote.pairing" && !call.params["id"] ? pending.promise : fallback(call);
		await devices();
		await click("Link a phone");
		await unmount();
		await settle(() => pending.resolve(sealed()));
		expect(cancellations()).toEqual([{ cmd: "remote.pairing", params: { id: "invitation-test", cancel: true } }]);
		expect(intervals.size).toBe(0);
	});

	test("replacement invalidates the old QR and poll before the new request finishes", async () => {
		const oldPoll = deferred<unknown>();
		const replacement = deferred<unknown>();
		const fallback = respond;
		respond = (call) => call.params["id"] && !call.params["cancel"] ? oldPoll.promise : fallback(call);
		await devices();
		await click("Link a phone");
		await tick();
		respond = (call) => call.cmd === "remote.pairing" && !call.params["id"] ? replacement.promise : fallback(call);
		await click("Link a phone");
		expect(container.querySelector("img") === null).toBe(true);
		expect(cancellations()).toHaveLength(1);
		await settle(() => oldPoll.reject(new Error("stale poll failure")));
		expect(text()).not.toContain("stale poll failure");
		await settle(() => replacement.resolve(sealed("replacement-test")));
		expect(container.querySelector("img")?.getAttribute("src")).toContain("replacement-test");
		expect(text()).not.toContain("Phone linked");
	});

	test("a refresh started before configure cannot overwrite the newer settings", async () => {
		const oldStatus = deferred<unknown>();
		await mount();
		const fallback = respond;
		respond = (call) => call.cmd === "remote.status" ? oldStatus.promise : fallback(call);
		await tick();
		await settle(() => (container.querySelector('[role="switch"]') as HTMLInputElement).click());
		await settle(() => oldStatus.resolve(enabled));
		expect((container.querySelector('[role="switch"]') as HTMLInputElement).checked).toBe(false);
		expect(container.querySelector('[aria-label="Mobile pairing"]')).toBeNull();
	});

	test("slow status refreshes do not overlap and regress device state", async () => {
		const pending = deferred<unknown>();
		respond = () => pending.promise;
		await devices();
		await tick();
		await tick();
		expect(calls.filter(({ cmd }) => cmd === "remote.status")).toHaveLength(1);
		await settle(() => pending.resolve({ ...enabled, devices: [owner] }));
		expect(text()).toContain("Test owner");
	});

	test("a public address refused keeps its page open with the address as typed, and says so there", async () => {
		await mount();
		await settle(() => [...container.querySelectorAll<HTMLButtonElement>(".set-open")].find((node) => node.textContent?.startsWith("Public address"))!.click());
		const input = () => container.querySelector<HTMLInputElement>('[aria-label="Public address"]')!;
		await settle(() => {
			Object.getOwnPropertyDescriptor(dom.HTMLInputElement.prototype, "value")!.set!.call(input(), "https://desk.example.com");
			input().dispatchEvent(new window.Event("input", { bubbles: true }));
		});
		respond = ({ cmd }) => { if (cmd === "remote.public_url") throw new Error("Hotline is not connected."); return enabled; };
		await click("Save");
		expect(calls.at(-1)).toEqual({ cmd: "remote.public_url", params: { url: "https://desk.example.com" } });
		expect(container.querySelector(".set-title")?.textContent).toBe("Public address");
		expect(input().value).toBe("https://desk.example.com");
		expect(container.querySelector(".refusal-message")?.textContent).toBe("Couldn't save the address");
	});

	test("removing a public address refused keeps the page and the address, and says so there", async () => {
		respond = ({ cmd }) => {
			if (cmd === "remote.public_url") throw new Error("Hotline is not connected.");
			return { ...enabled, publicUrl: "https://desk.example.com" };
		};
		await mount();
		await settle(() => [...container.querySelectorAll<HTMLButtonElement>(".set-open")].find((node) => node.textContent?.startsWith("Public address"))!.click());
		await click("Remove");
		expect(container.querySelector(".set-title")?.textContent).toBe("Public address");
		expect(container.querySelector<HTMLInputElement>('[aria-label="Public address"]')!.value).toBe("https://desk.example.com");
		expect(container.querySelector(".refusal-message")?.textContent).toBe("Couldn't remove the address");
	});

	test("Remote access refused stays as the desk has it, and says so in our words", async () => {
		respond = ({ cmd }) => { if (cmd === "remote.configure") throw new Error("Hotline is not connected."); return { ...enabled, enabled: false }; };
		await mount();
		await settle(() => (container.querySelector('[role="switch"]') as HTMLInputElement).click());
		expect((container.querySelector('[role="switch"]') as HTMLInputElement).checked).toBe(false);
		expect(container.querySelector(".refusal-message")?.textContent).toBe("Couldn't change remote access");
		expect(text()).not.toContain("Error:");
	});

	test("wire failures are visible and a failed action releases the controls", async () => {
		await devices();
		respond = () => { throw new Error("test wire refused"); };
		await click("Link a phone");
		// Our words, with the desk's own behind Details.
		expect(container.querySelector(".refusal-message")?.textContent).toBe("Couldn't link a phone");
		await click("Details");
		expect(text()).toContain("test wire refused");
		expect(button("Link a phone").disabled).toBe(false);
		expect(container.querySelector("img") === null).toBe(true);
		respond = ({ cmd }) => cmd === "remote.pairing" ? sealed() : enabled;
		await click("Link a phone");
		expect(text()).not.toContain("test wire refused");
		expect(container.querySelector("img")).not.toBeNull();
	});
});

describe("Inviting from Settings › Devices", () => {
	async function desks() {
		const fallback = respond;
		respond = (call) => call.cmd === "desks.links" ? [] : call.cmd === "spaces.status" ? null : fallback(call);
		await settle(() => root!.render(<Settings section="desks" />));
	}

	test("a disabled listener offers directions, not invitations, and never enables itself", async () => {
		respond = () => ({ ...enabled, enabled: false });
		await desks();
		expect(text()).toContain("Turn on Remote access in Settings › Connection");
		expect(text()).not.toContain("Pair a desktop");
		expect(text()).not.toContain("Link teammates only");
		expect(calls.some(({ cmd }) => cmd === "remote.configure" || cmd === "remote.pairing")).toBe(false);
	});

	test("only this computer issues invitations, even in a remote conversation", async () => {
		replaceDesks([local, { ...local, id: "peer", kind: "remote", state: "open" }]);
		setActiveDesk("peer");
		await desks();
		expect(text()).toContain("No owner access");
		await click("Pair a desktop");
		expect(text()).toContain("owner access to this desk");
		expect(pairingCalls()[0]?.params).toEqual({ kind: "desktop", role: "owner", cancel: false });
		await click("Cancel");
		expect(cancellations()[0]?.params).toEqual({ id: "invitation-test", cancel: true });
		expect(text()).not.toContain("Copy link");
	});

	test("a late invitation is cancelled after leaving Desks", async () => {
		const pending = deferred<unknown>();
		const fallback = respond;
		respond = (call) => call.cmd === "remote.pairing" && !call.params["id"] ? pending.promise : fallback(call);
		await desks();
		await click("Pair a desktop");
		await unmount();
		await settle(() => pending.resolve(sealed("late")));
		expect(cancellations().map((c) => c.params["id"])).toEqual(["late"]);
	});

	test("expiry stops the poll and removes the link", async () => {
		await desks();
		await click("Link teammates only");
		await tick(120_000);
		expect(text()).toContain("Invitation expired");
		expect(text()).not.toContain("Copy link");
		expect(polls()).toHaveLength(0);
		expect(cancellations()).toHaveLength(1);
	});

	for (const end of ["unmount", "disable"] as const) {
		test(`${end} closes an unanswered invitation and never confirms it`, async () => {
			let listening = true;
			const fallback = respond;
			respond = (call) => call.cmd === "remote.status" ? { ...enabled, enabled: listening }
				: call.params["id"] ? { kind: "desk", name: "Grizzly", found: true } : fallback(call);
			await desks();
			await click("Link teammates only");
			await tick();
			expect(text()).toContain("Grizzly wants to link");
			if (end === "unmount") await unmount();
			else { listening = false; await tick(); }
			expect(cancellations()).toEqual([{ cmd: "remote.pairing", params: { id: "invitation-test", cancel: true } }]);
			expect(calls.some(({ cmd }) => cmd === "remote.confirm")).toBe(false);
			expect(text()).not.toContain("Grizzly wants to link");
		});
	}

	test("a desktop invitation shows no QR, then the claim's code, and sends the answer once", async () => {
		const claim = { name: "Studio", kind: "desktop", code: "482913" };
		let claimed = false;
		respond = ({ cmd, params }) => {
			if (cmd === "remote.pairing") return params["id"] ? (claimed ? claim : null) : { ...sealed(), qrSvg: "", link: "hotline://pair?p=desktop" };
			if (cmd === "remote.confirm") return null;
			return enabled;
		};
		await desks();
		await click("Pair a desktop");
		expect(pairingCalls()).toEqual([{ cmd: "remote.pairing", params: { kind: "desktop", role: "owner", cancel: false } }]);
		expect(container.querySelector("img")).toBeNull();
		expect(text()).toContain("Paste on the other computer");
		await click("Copy link");
		expect(clipboard).toEqual(["hotline://pair?p=desktop"]);
		claimed = true;
		await tick();
		expect(text()).toContain("Studio wants to pair");
		expect(text()).not.toContain("joins the other desk’s Space");
		expect(text()).toContain("Same code there? 482 913");
		await click("Confirm");
		expect(calls.filter(({ cmd }) => cmd === "remote.confirm")).toEqual([{ cmd: "remote.confirm", params: { id: "invitation-test", yes: true } }]);
		expect(text()).toContain("Desktop paired");
		expect(text()).not.toContain("482 913");
	});

	/* The owner's ruling (task-606, version floor): a window paired before 0.53 keeps what it had,
	 * and is offered nothing new. Its hello says links and no invitations. */
	test("a seat paired before 0.53 is offered no desktop or desk invitation", async () => {
		granted = ["agentSwitch", "deskLinks"];
		await desks();
		expect(text()).not.toContain("Invite from this desk");
		expect(text()).not.toContain("Pair a desktop");
		expect(text()).not.toContain("Link teammates only");
		expect(pairingCalls()).toEqual([]);
	});

	for (const yes of [true, false]) {
		test(`a pasted teammate invitation can be ${yes ? "approved" : "denied"}`, async () => {
			const claim = { name: "Grizzly", kind: "desk", code: "000417" };
			respond = ({ cmd, params }) => {
				if (cmd === "remote.pairing") return params["id"] ? claim : { ...sealed(), qrSvg: "", link: "hotline://pair?p=desk" };
				if (cmd === "remote.confirm") return null;
				return enabled;
			};
			await desks();
			await click("Link teammates only");
			expect(text()).toContain("joins the other desk’s Space");
			expect(pairingCalls()[0]).toEqual({ cmd: "remote.pairing", params: { kind: "desk", cancel: false } });
			await tick();
			expect(text()).toContain("Grizzly wants to link");
			expect(text()).toContain("joins the other desk’s Space");
			expect(text()).toContain("000 417");
			await click(yes ? "Confirm" : "Deny");
			expect(calls.filter(({ cmd }) => cmd === "remote.confirm")).toEqual([{ cmd: "remote.confirm", params: { id: "invitation-test", yes } }]);
			expect(text()).toContain(yes ? "Teammate link approved" : "Nothing was added");
			expect(text()).not.toContain("Finish on the other desk");
		});
	}

	/* Discovery (task-606, D.4): a claim from a desk that found this one never carries its code here.
	 * The person types the code that desk shows; there is no yes without it, and a wrong one ends the claim. */
	test("a_found_claims_card_has_a_code_field_and_no_yes", async () => {
		const claim = { name: "Grizzly", kind: "desk", found: true };
		let answer: (params: Record<string, unknown>) => unknown = () => null;
		respond = ({ cmd, params }) => {
			if (cmd === "remote.pairing") return params["id"] ? claim : { ...sealed(), qrSvg: "", link: "hotline://pair?p=desk" };
			if (cmd === "remote.confirm") return answer(params);
			return enabled;
		};
		await desks();
		await click("Link teammates only");
		expect(text()).toContain("joins the other desk’s Space");
		await tick();
		expect(text()).toContain("Grizzly wants to link");
		expect(text()).toContain("joins the other desk’s Space");
		expect(text()).toContain("Type its code here");
		expect(text()).not.toContain("Same code there?");
		const field = container.querySelector<HTMLInputElement>("#found-code");
		expect(field).not.toBeNull();
		// No yes until six digits are typed.
		expect(button("Confirm").disabled).toBe(true);
		const type = async (value: string) => {
			await settle(() => {
				const set = Object.getOwnPropertyDescriptor(dom.HTMLInputElement.prototype, "value")!.set!;
				set.call(field, value);
				field!.dispatchEvent(new dom.Event("input", { bubbles: true }) as unknown as Event);
			});
		};
		await type("48291");
		expect(button("Confirm").disabled).toBe(true);
		await type("482 913");
		expect(button("Confirm").disabled).toBe(false);
		// Kept as the other desk shows it, whatever is typed.
		await type("48-29 13x");
		expect(field!.value).toBe("482 913");
		// A wrong code: the desk deletes the claim; the card goes and says so.
		answer = () => { throw new Error("That code doesn't match"); };
		await click("Confirm");
		expect(calls.filter(({ cmd }) => cmd === "remote.confirm")).toEqual([{ cmd: "remote.confirm", params: { id: "invitation-test", yes: true, code: "482913" } }]);
		// Said where the card was, at the top of the invitation group, above the keys that start again.
		const actions = container.querySelector('[aria-label="Invite from this desk"] .set-rows')!;
		expect(actions.firstElementChild?.classList.contains("refusal")).toBe(true);
		expect(actions.firstElementChild?.textContent).toBe("Wrong code. Nothing linked");
		expect(text()).not.toContain("Grizzly wants to link");
		expect(container.querySelector("#found-code")).toBeNull();
		// A new invitation clears it.
		answer = () => null;
		await click("Link teammates only");
		expect(text()).toContain("joins the other desk’s Space");
		expect(text()).not.toContain("Wrong code");
	});

	test("a found claim confirmed with its code links the desks", async () => {
		const claim = { name: "Grizzly", kind: "desk", found: true };
		respond = ({ cmd, params }) => {
			if (cmd === "remote.pairing") return params["id"] ? claim : { ...sealed(), qrSvg: "", link: "hotline://pair?p=desk" };
			if (cmd === "remote.confirm") return null;
			return enabled;
		};
		await desks();
		await click("Link teammates only");
		expect(text()).toContain("joins the other desk’s Space");
		await tick();
		const field = container.querySelector<HTMLInputElement>("#found-code")!;
		await settle(() => {
			const set = Object.getOwnPropertyDescriptor(dom.HTMLInputElement.prototype, "value")!.set!;
			set.call(field, "000417");
			field.dispatchEvent(new dom.Event("input", { bubbles: true }) as unknown as Event);
		});
		await click("Confirm");
		expect(calls.filter(({ cmd }) => cmd === "remote.confirm")).toEqual([{ cmd: "remote.confirm", params: { id: "invitation-test", yes: true, code: "000417" } }]);
		expect(text()).toContain("Teammate link approved · Finish on the other desk");
	});
});
