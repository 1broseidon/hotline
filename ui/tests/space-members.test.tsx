import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import type { DeskLink, RemoteStatus, SpaceComputers, SpaceMembersAnswer } from "../src/generated/contract";
import { installDom } from "./dom";
import { DFAM, KEYS, dfamMembers } from "./spaceMembersFixture";

/*
 * Space-wide membership (0.53.0-beta.4; owner: "I add a desk to a Space once.
 * It then works with every other desk in the Space by itself. I only know I'm
 * in the Space, never per computer."). Where this computer's desk answers
 * `spaces.members`, Settings › Devices is drawn from that list: a row is a
 * member in one of three states, and none of the words for a link or a
 * pairing half made is ever on it. A desk outside the list keeps its row
 * under Other desks, with the one way in. No list, a refusal, or a server's
 * own window leaves the page as it was.
 */

const link = (fields: Partial<DeskLink> = {}): DeskLink => ({
	deskId: "beastie",
	key: keyed(fields.deskId ?? "beastie").key ?? "b",
	name: "Beastie",
	dials: true,
	state: "offline",
	teammates: [],
	takesMessages: false,
	thisDeskId: "studio",
	asking: false,
	asked: true,
	...fields,
});

/** Every word the page had for a link or a pairing half made. */
const HALF_STATES = ["Teammates only", "Finish setup", "Pair again", "Link teammates", "Join Space", "Linked", "is asking", "Allow", "Deny", "Unlink", "Forget", "Pair to chat"];

let teardown: () => Promise<void>;
let restores: (() => void)[];
let asked: { cmd: string; params: unknown }[];
let members: SpaceMembersAnswer | null | Error;
let links: DeskLink[];
let falls: { id: string; name: string; kind: string }[];
let keeps: { id: string; name: string; kind: string }[];
/** What `remote.status` answers; null is a desk that has not said. */
let remoteStatus: RemoteStatus | null;
/** What `spaces.setup` says of the phones paired here and in no Space. */
let joinable: import("../src/generated/contract").SpacePhoneComing[] = [];
/** What `spaces.computers` answers; null is a desk with nothing to say. */
let computers: SpaceComputers | null;
/** What this computer's own desk answers `desks.tags`. */
let localTags: unknown;

beforeEach(() => {
	({ teardown } = installDom());
	restores = [];
	asked = [];
	members = dfamMembers();
	// Beastie's old link still asks to talk: a member's row must not say so.
	links = [link()];
	falls = [];
	keeps = [];
	remoteStatus = null;
	computers = null;
	localTags = null;
});

afterEach(async () => {
	const { replaceDesks } = await import("../src/desks");
	for (const restore of restores.reverse()) restore();
	joinable = [];
	replaceDesks([]);
	await teardown();
});

/** The key the shell opens a fixture member's row under: its own as listed, or the independent pairing key. */
const keyed = (id: string): { key?: string } => (id in KEYS ? { key: KEYS[id as keyof typeof KEYS] } : { key: "b" });

/** The Studio's window: its own desk, Powerhouse and Mini opened as owner, and grizzly, paired here and in no Space. */
async function desksPage(onAddDesk: (target?: { deskId: string; name: string }) => void = () => {}, review?: string, page: "devices" | "computers" | "tools" = "devices", seats?: (wire: typeof import("../src/desks").wireFor) => void) {
	const { wireFor, replaceDesks, setActiveDesk, LOCAL_DESK } = await import("../src/desks");
	const remote = (id: string, name: string) => ({ id, name, kind: "remote" as const, ...keyed(id), origin: `http://127.0.0.1/${id}`, token: `t-${id}`, state: "open" as const });
	replaceDesks([
		{ id: LOCAL_DESK, name: "This computer", kind: "local" as const, origin: "http://127.0.0.1/local", token: "t-local" },
		remote("powerhouse", "Powerhouse"),
		remote("mini", "Mini"),
		remote("grizzly", "grizzly"),
	]);
	setActiveDesk(LOCAL_DESK);
	const own = wireFor(LOCAL_DESK);
	const command = spyOn(own, "command").mockImplementation((async (cmd: string, params: { id?: string; key?: string; on?: boolean; dryRun?: boolean; compromised?: boolean; expected?: string }) => {
		asked.push({ cmd, params });
		if (cmd === "spaces.members") {
			if (members instanceof Error) throw members;
			return members;
		}
		if (cmd === "spaces.status") return DFAM;
		if (cmd === "spaces.setup") return { space: DFAM, upgraded: false, coming: [], asks: [], phones: joinable };
		if (cmd === "desks.links") return links;
		if (cmd === "remote.status") return remoteStatus;
		if (cmd === "spaces.computers") return computers;
		if (cmd === "spaces.remove" && params.dryRun) return { falls: params.compromised ? falls : [], keeps };
		if (cmd === "spaces.remove" && members && !(members instanceof Error)) {
			const gone = (id: string, key: string) => (params.id === id && params.key === key) || (params.compromised && falls.some((one) => one.id === id));
			members = { ...members, desks: members.desks.filter((desk) => !gone(desk.deskId, desk.key)), devices: members.devices.filter((phone) => !gone(phone.id, phone.key)) };
		}
		if (cmd === "spaces.set_comms" && members && !(members instanceof Error)) members = { ...members, comms: params.on === true };
		if (cmd === "desks.tags") return localTags;
		if (cmd === "desks.work" && localTags) return { mode: "ask" };
		return null;
	}) as typeof own.command);
	restores.push(() => command.mockRestore());
	for (const id of ["powerhouse", "mini", "grizzly"]) {
		const line = wireFor(id);
		const status = spyOn(line, "command").mockImplementation((async (cmd: string) => (cmd === "spaces.status" && id !== "grizzly" ? DFAM : cmd === "spaces.status" ? null : [])) as typeof line.command);
		const kind = spyOn(line, "deskKind").mockReturnValue("server");
		restores.push(() => status.mockRestore(), () => kind.mockRestore());
	}
	seats?.(wireFor);
	const { refreshSpaces } = await import("../src/spaces");
	refreshSpaces();
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { DesksSection } = await import("../src/components/DesksSection");
	const { ComputerSection } = await import("../src/components/settings/Computer");
	const { ToolsSection } = await import("../src/components/settings/Tools");
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	await act(async () => root.render(
		page === "devices" ? <DesksSection onAddDesk={onAddDesk} review={review} />
			: page === "computers" ? <ComputerSection runtime={null} image={null} onRuntime={() => {}} onImage={async () => true} />
				: <ToolsSection linkPreviews servers={[]} />,
	));
	const settle = () => act(async () => new Promise((done) => setTimeout(done, 20)));
	await settle();
	const group = (name: string) => container.querySelector<HTMLElement>(`section[aria-label="${name}"]`);
	const button = (words: string, within: ParentNode = container) => [...within.querySelectorAll("button")].find((one) => one.textContent === words);
	const press = async (key: Element | null | undefined) => {
		if (!key) throw new Error("Nothing to press");
		await act(async () => (key as HTMLElement).click());
		await settle();
	};
	const menu = async (name: string) => {
		await press(container.querySelector(`button[aria-label="More for ${name}"]`));
		return [...document.querySelectorAll<HTMLButtonElement>('[role="menu"] [role="menuitem"]')];
	};
	const sent = (cmd: string) => asked.filter((one) => one.cmd === cmd).map((one) => one.params);
	const caret = (name: string) => container.querySelector<HTMLButtonElement>(`button[aria-label="Settings for ${name}"]`);
	const unfold = async (name: string) => {
		if (container.querySelector(".set-title")?.textContent !== name) {
			if (!caret(name)) await press(container.querySelector(".set-back"));
			await press(caret(name));
		}
		return container.querySelector<HTMLElement>(".set-column")!;
	};
	const inside = async (name: string) => [...(await unfold(name)).querySelectorAll(".set-row-name, .set-title-row button")].map((one) => one.textContent);
	/** One of a desk's two ways out, from its open page: Remove as the keyboard presses it, or the lost or stolen row. */
	const leave = async (name: string, lost: boolean) => {
		const page = await unfold(name);
		await press(lost
			? [...group(`Remove ${name}`)!.querySelectorAll("button")].find((one) => one.querySelector(".set-row-name")?.textContent === "This device was lost or stolen")
			: page.querySelector(`button[aria-label="Remove ${name} from DFAM"]`));
	};
	return { container, root, act, settle, group, button, press, menu, sent, caret, unfold, inside, leave };
}

/** The row under each desk of a Space with another desk: whether teammates on other desks can work there. */
const WORK = "Teammates on other desks can work here";

const rowOf = (within: ParentNode | null, name: string) => [...(within?.querySelectorAll<HTMLElement>(".set-row") ?? [])].find((row) => row.querySelector(".set-row-name")?.textContent === name);

test("the Space is drawn from its member list: a row a desk, in one of three states, this computer marked, and nothing said of links", async () => {
	const { root, act, group, caret, inside, unfold } = await desksPage();
	const space = group("Desks")!;
	// No count on the label: the rows are the count. Each row is a device's mark, its name and one signal.
	expect(space.querySelector(".set-group-aside")).toBeNull();
	const signal = (name: string) => {
		const row = rowOf(space, name)!;
		return [row.querySelector(".set-device .set-glyph")?.getAttribute("data-state"), row.querySelector(".set-row-detail")?.textContent ?? ""];
	};
	// What needs the person stands first (with its inline Update desk banner); then this computer.
	expect([...space.querySelectorAll(".set-row-name")].map((one) => one.textContent)).toEqual(["Mac Studio", "Powerhouse", "Beastie", "Mini"]);
	expect(signal("Mac Studio")).toEqual(["on", "This browser"]);
	expect(signal("Powerhouse")).toEqual(["on", "Server · Always on"]);
	// Offline, and this window has no address for it: said in one reason.
	expect(signal("Beastie")).toEqual(["off", "Offline"]);
	expect(signal("Mini")).toEqual(["warn", "Update Hotline on Mini"]);
	expect(rowOf(space, "Mini")!.querySelector(".set-row-detail")?.getAttribute("data-tone")).toBe("warn");
	for (const words of HALF_STATES) expect(space.textContent).not.toContain(words);
	// A desk row has no menu: its chevron is its one control, and what the menu held is under it, the taking away last.
	expect(space.querySelector(".set-more:not(.set-caret)")).toBeNull();
	for (const name of ["Mini", "Mac Studio", "Powerhouse", "Beastie"]) expect(caret(name)).not.toBeNull();
	expect(await inside("Powerhouse")).toContain("Open desk");
	expect(await inside("Powerhouse")).toContain("Remove Powerhouse");
	expect(await inside("Beastie")).not.toContain("Open desk");
	// A linked desk's name is renamed in place, on its title.
	expect((await unfold("Beastie")).querySelector('.set-title button[aria-label="Rename Beastie"]')).not.toBeNull();
	expect(await inside("Mac Studio")).not.toContain("Remove Mac Studio");
	await act(async () => root.unmount());
});

test("one word for a desk: the group is Desks, and Advanced wears a tile so its words stand on the desks' and phones'", async () => {
	const { root, act, container } = await desksPage();
	const labels = [...container.querySelectorAll(".set-group-title")].map((one) => one.textContent);
	expect(labels).toContain("Desks");
	expect(container.querySelector(".set-pane")?.textContent).not.toMatch(/desktops? ·|Desks & servers/);
	const advanced = [...container.querySelectorAll<HTMLElement>(".set-row")].find((row) => row.querySelector(".set-row-name")?.textContent === "Advanced")!;
	expect(advanced.querySelector(".set-device svg")).not.toBeNull();
	await act(async () => root.unmount());
});

test("a member this window cannot open says one state and one reason, from the window's own way to it", async () => {
	const { root, act, group, settle } = await desksPage();
	const { replaceDesks, LOCAL_DESK } = await import("../src/desks");
	type State = NonNullable<import("../src/desks").Desk["state"]>;
	const remote = (id: string, name: string, state: State = "open") => ({ id, name, kind: "remote" as const, ...keyed(id), origin: `http://127.0.0.1/${id}`, token: `t-${id}`, state });
	const listed = (beastie: State | null) => [
		{ id: LOCAL_DESK, name: "This computer", kind: "local" as const, origin: "http://127.0.0.1/local", token: "t-local" },
		remote("powerhouse", "Powerhouse"),
		remote("mini", "Mini"),
		remote("grizzly", "grizzly"),
		...(beastie ? [remote("beastie", "Beastie", beastie)] : []),
	];
	const said = () => {
		const row = rowOf(group("Desks"), "Beastie")!;
		return [row.querySelector(".set-glyph")?.getAttribute("aria-label"), row.querySelector(".set-row-detail")?.textContent ?? ""];
	};
	// The shell's notAdmitted: it turned this desk's key away for now, and is asked again.
	await act(async () => replaceDesks(listed("notAdmitted")));
	await settle();
	expect(said()).toEqual(["Offline", "Offline"]);
	// The shell's revoked: the way to it has ended, for whatever reason. Only this says Refused.
	await act(async () => replaceDesks(listed("revoked")));
	await settle();
	expect(said()).toEqual(["Offline", "Offline"]);
	// None of the addresses this window knows for it answers.
	await act(async () => replaceDesks(listed("unreachable")));
	await settle();
	expect(said()).toEqual(["Offline", "Offline"]);
	// The window has no way to it at all.
	await act(async () => replaceDesks(listed(null)));
	await settle();
	expect(said()).toEqual(["Offline", "Offline"]);
	await act(async () => root.unmount());
});

test("a member whose id another member shares is not told apart by the window's desk of that id", async () => {
	const list = dfamMembers();
	const other = "Be4st1eR7tY2uI9oP3aS6dF8gH1jK4lZ7xC0vB5nM2r";
	members = { ...list, desks: [...list.desks, { deskId: "beastie", name: "Beastie", key: other, state: "offline", self: false }] };
	const { root, act, group, settle } = await desksPage();
	const { replaceDesks, LOCAL_DESK } = await import("../src/desks");
	await act(async () =>
		replaceDesks([
			{ id: LOCAL_DESK, name: "This computer", kind: "local" as const, origin: "http://127.0.0.1/local", token: "t-local" },
			{ id: "beastie", name: "Beastie", kind: "remote" as const, key: KEYS.beastie, origin: "http://127.0.0.1/beastie", token: "t-beastie", state: "notAdmitted" as const },
		]),
	);
	await settle();
	const rows = [...(group("Desks")?.querySelectorAll<HTMLElement>(".set-row") ?? [])].filter((row) => row.querySelector(".set-row-name")?.textContent === "Beastie");
	expect(rows.length).toBe(2);
	for (const row of rows) {
		expect(row.querySelector(".set-glyph")?.getAttribute("aria-label")).toBe("Offline");
		expect(row.textContent).not.toContain("hasn’t accepted");
		expect(row.textContent).not.toContain("Refused");
	}
	await act(async () => root.unmount());
});

test("a member that shares its id says no reason to pair again, even where the Space has chosen a Relay", async () => {
	const list = dfamMembers();
	const other = "Be4st1eR7tY2uI9oP3aS6dF8gH1jK4lZ7xC0vB5nM2r";
	members = { ...list, desks: [...list.desks, { deskId: "beastie", name: "Beastie", key: other, state: "offline", self: false }] };
	localTags = { teammates: true, computers: false, relayId: null, relayCapable: false, spaceRelay: { base: null, revision: "r1", offer: null, affected: [], away: [], ready: [] } };
	const { root, act, group } = await desksPage(() => {}, undefined, "devices", (wireFor) => {
		const wire = wireFor("local");
		const can = spyOn(wire, "can").mockImplementation((name) => name === "deskTags");
		const open = spyOn(wire, "onConnection").mockImplementation((watch) => { watch("open"); return () => {}; });
		restores.push(() => can.mockRestore(), () => open.mockRestore());
	});
	const rows = [...(group("Desks")?.querySelectorAll<HTMLElement>(".set-row") ?? [])];
	// The Space's Relay revision is known: an offline desk with a seat here would be told to pair again.
	expect(rows.find((row) => row.querySelector(".set-row-name")?.textContent === "Mini")).toBeDefined();
	const beasties = rows.filter((row) => row.querySelector(".set-row-name")?.textContent === "Beastie");
	expect(beasties.length).toBe(2);
	for (const row of beasties) expect(row.textContent).not.toContain("pair it again");
	await act(async () => root.unmount());
});

test("a member that names itself local has no seat here: this computer's own roles are read and changed only from its own row", async () => {
	for (const state of ["offline", "inSpace"] as const) {
		const list = dfamMembers();
		const key = "Lo4c4lK3yT2uI9oP3aS6dF8gH1jK4lZ7xC0vB5nM2q0";
		members = { ...list, desks: [...list.desks, { deskId: "local", name: "Lookalike", key, state, self: false }] };
		localTags = { teammates: true, computers: true, relayId: null, relayCapable: false };
		asked = [];
		const page = await desksPage(() => {}, undefined, "devices", (wireFor) => {
			const wire = wireFor("local");
			const can = spyOn(wire, "can").mockImplementation((name) => name === "deskTags" || name === "deskWork");
			const open = spyOn(wire, "onConnection").mockImplementation((watch) => { watch("open"); return () => {}; });
			restores.push(() => can.mockRestore(), () => open.mockRestore());
		});
		const desks = page.group("Desks")!;
		// One signal on the line; what else the desk does is the line's tooltip.
		const labels = (name: string) => rowOf(page.group("Desks"), name)?.querySelector(".set-row-detail")?.getAttribute("title") ?? "";
		// This computer's roles are on its own row and nowhere else.
		expect(labels("Mac Studio")).toContain("Runs virtual computers");
		expect(labels("Lookalike")).not.toContain("Runs virtual computers");
		const lookalike = await page.unfold("Lookalike");
		expect(lookalike.querySelector("input[role=switch]")).toBeNull();
		expect(lookalike.textContent).not.toContain("Open Lookalike");
		expect(lookalike.querySelector('button[aria-label="Remove Lookalike from DFAM"]')).not.toBeNull();
		expect(desks.textContent).not.toContain("pair it again");
		// Its own row's switches still change this computer.
		const own = await page.unfold("Mac Studio");
		const switches = [...own.querySelectorAll<HTMLInputElement>("input[role=switch]")];
		expect(switches.length).toBe(2);
		await page.press(switches[1]);
		expect(page.sent("desks.tags").filter((one) => (one as { change?: unknown }).change)).toEqual([{ change: { tag: "computers", enabled: false } }]);
		await page.act(async () => page.root.unmount());
	}
});

test("a desk paired here under a member's id with another key is another computer: the member gets no seat through it, and the desk keeps its own row", async () => {
	const PAIRED = "Pa1r3dK3yQ8wE5rT2yU9iO6pA3sD0fG7hJ4kL1zX8cV";
	localTags = { teammates: true, computers: true, relayId: null, relayCapable: false };
	asked = [];
	const through: string[] = [];
	const mockSeat = (wireFor: typeof import("../src/desks").wireFor) => {
		const wire = wireFor("powerhouse");
		const can = spyOn(wire, "can").mockImplementation((name) => name === "deskTags" || name === "deskWork");
		const open = spyOn(wire, "onConnection").mockImplementation((watch) => { watch("open"); return () => {}; });
		// Its own answer names no Space, so only the member list could put it in one.
		const command = spyOn(wire, "command").mockImplementation((async (cmd: string) => {
			through.push(cmd);
			if (cmd === "desks.tags") return { teammates: true, computers: true, relayId: null, relayCapable: false };
			if (cmd === "desks.work") return { mode: "ask" };
			return null;
		}) as typeof wire.command);
		restores.push(() => can.mockRestore(), () => open.mockRestore(), () => command.mockRestore());
	};
	const page = await desksPage(() => {}, undefined, "devices", mockSeat);
	const { replaceDesks, LOCAL_DESK, wireFor } = await import("../src/desks");
	const { refreshSpaces, spaceDesks } = await import("../src/spaces");
	const window = (key: string, name: string) => [
		{ id: LOCAL_DESK, name: "This computer", kind: "local" as const, origin: "http://127.0.0.1/local", token: "t-local" },
		{ id: "powerhouse", name, kind: "remote" as const, key, origin: "http://127.0.0.1/powerhouse", token: "t-powerhouse", state: "open" as const },
		{ id: "mini", name: "Mini", kind: "remote" as const, key: KEYS.mini, origin: "http://127.0.0.1/mini", token: "t-mini", state: "open" as const },
	];
	const show = async (key: string, name: string) => {
		await page.act(async () => {
			replaceDesks(window(key, name));
			mockSeat(wireFor);
		});
		refreshSpaces();
		await page.settle();
		through.length = 0;
	};
	await show(PAIRED, "Paired box");
	const desks = page.group("Desks")!;
	const labels = (name: string) => rowOf(page.group("Desks"), name)?.querySelector(".set-row-detail")?.getAttribute("title") ?? "";
	// The member is listed and removable by its key, and nothing of it is read or changed through the paired desk.
	expect(labels("Powerhouse")).not.toContain("Runs virtual computers");
	const member = await page.unfold("Powerhouse");
	expect(member.textContent).not.toContain("Open");
	expect(member.querySelector("input[role=switch]:not([disabled])")).toBeNull();
	expect(member.querySelector('button[aria-label="Remove Powerhouse from DFAM"]')).not.toBeNull();
	expect(through.filter((cmd) => cmd === "desks.tags" || cmd === "desks.work")).toEqual([]);
	await page.press(member.querySelector(".set-back"));
	// The paired desk is not drawn into the Space, and stays reachable on its own row.
	expect(spaceDesks().map((desk) => desk.id)).not.toContain("powerhouse");
	expect(rowOf(page.group("Other desks"), "Paired box")).toBeDefined();
	expect(rowOf(desks, "Paired box")).toBeUndefined();
	// Under the member's own key the same id is its seat again: grouped, opened and its roles read through it.
	await show(KEYS.powerhouse, "Powerhouse");
	await page.settle();
	expect(spaceDesks().map((desk) => desk.id)).toContain("powerhouse");
	expect(labels("Powerhouse")).toContain("Runs virtual computers");
	expect((await page.inside("Powerhouse"))).toContain("Open desk");
	expect(page.group("Other desks")?.textContent ?? "").not.toContain("Powerhouse");
	await page.act(async () => page.root.unmount());
});

test("a desk outside the list stands under Other desks with the one way in, paired here or only linked", async () => {
	links = [link(), link({ deskId: "otter", name: "otter", state: "connected", asked: false, takesMessages: true })];
	const routes: unknown[] = [];
	const { container, root, group, button, press, sent, act } = await desksPage((route) => routes.push(route));
	const other = group("Other desks")!;
	expect([...other.querySelectorAll(".set-row-name")].map((one) => one.textContent)).toEqual(["grizzly", "otter"]);
	expect(group("Desks")!.textContent).not.toContain("Add to DFAM");
	for (const words of ["Finish setup", "Link teammates", "Join Space"]) expect(container.textContent).not.toContain(words);
	// Linked and not paired here: pairing comes first.
	await press(button("Add to DFAM", rowOf(other, "otter")!));
	expect(routes).toEqual([{ deskId: "otter", name: "otter" }]);
	// Paired here: the question says its kind and what the kind is granted, at the head of the Space.
	await press(button("Add to DFAM", rowOf(other, "grizzly")!));
	const ask = group("Add grizzly to DFAM")!;
	expect(group("Desks")!.contains(ask)).toBe(true);
	expect(ask.textContent).toContain("Add grizzly to DFAM as a server?");
	expect(ask.textContent).toContain("Desktops and phones can open it; its teammates message the others");
	expect(ask.textContent).not.toContain("Link");
	expect(sent("desks.link")).toEqual([]);
	await press(button("Add", ask));
	expect(sent("desks.link")).toEqual([{ deskId: "grizzly", key: "b", expected: { local: DFAM.id, peer: null } }]);
	expect(group("Desks")!.querySelector(".set-foot")?.textContent).toBe("grizzly is now in DFAM. It will connect to the other desks by itself.");
	await press(container.querySelector('button[aria-label="More for grizzly"]'));
	expect([...document.querySelectorAll('[role="menuitem"]')].map((one) => one.textContent)).toEqual(["Forget…"]);
	await act(async () => root.unmount());
});

for (const revision of [null, "explicitly-cleared"]) {
	test(`a newly added public server respects the existing relay choice (${revision ?? "first server"})`, async () => {
		const { LOCAL_DESK } = await import("../src/desks");
		const { refreshSpaces } = await import("../src/spaces");
		const offer = { deskId: "grizzly", key: "b", base: "https://grizzly.example", previous: null };
		remoteStatus = { enabled: true, host: "all", endpoint: null, endpoints: [], addresses: [], error: null, relay: null, publicUrl: null, devices: [] };
		localTags = { relayId: null, spaceRelay: { revision } };
		const offers: unknown[] = [];
		const page = await desksPage(() => {}, "grizzly", "devices", (wireFor) => {
			for (const id of [LOCAL_DESK, "grizzly"]) {
				const wire = wireFor(id);
				const can = spyOn(wire, "can").mockImplementation((cap) => cap === "deskTags");
				const connection = spyOn(wire, "onConnection").mockImplementation((watch) => { watch("open"); return () => {}; });
				restores.push(() => can.mockRestore(), () => connection.mockRestore());
			}
			const server = wireFor("grizzly");
			const command = spyOn(server, "command").mockImplementation((async (cmd: string, params: { change?: unknown }) => {
				if (cmd !== "desks.tags") return null;
				if (params.change) offers.push(params.change);
				return { relayCapable: true, spaceRelay: { base: offer.base, revision, offer } };
			}) as typeof server.command);
			restores.push(() => command.mockRestore());
		});
		try {
			await page.press(page.button("Add", page.group("Add grizzly to DFAM")!));
			expect(offers).toEqual([]);
			const list = dfamMembers();
			list.desks.push({ deskId: "grizzly", name: "Grizzly", key: "b", state: "inSpace", self: false, kind: "server" });
			members = list;
			await page.act(async () => refreshSpaces());
			await page.settle();
			expect(offers).toEqual(revision ? [] : [{ tag: "offerRelay", base: offer.base, previous: null }]);
			expect(page.sent("desks.tags").filter(p => "change" in (p as object))).toEqual(revision ? [] : [{ change: { tag: "chooseRelay", previous: null, route: offer } }]);
		} finally {
			await page.act(async () => page.root.unmount());
		}
	});
}

test("a desk just paired is asked about once, with its kind, and Cancel adds nobody", async () => {
	const { root, group, button, press, sent, act } = await desksPage(() => {}, "grizzly");
	const ask = group("Add grizzly to DFAM")!;
	expect(ask.textContent).toContain("as a server?");
	await press(button("Cancel", ask));
	expect(group("Add grizzly to DFAM")).toBeNull();
	expect(sent("desks.link")).toEqual([]);
	await act(async () => root.unmount());
});

test("Remove asks first, in words, then removes the desk from the whole Space", async () => {
	const { root, group, button, press, leave, sent, act } = await desksPage();
	await leave("Powerhouse", false);
	const ask = group("Remove Powerhouse")!;
	expect(ask.textContent).toContain("Remove Powerhouse from DFAM?");
	expect(ask.textContent).toContain("It leaves every desk and phone. Add it again to bring it back.");
	const removed = () => sent("spaces.remove").filter((one) => !(one as { dryRun?: boolean }).dryRun);
	expect(removed()).toEqual([]);
	await press(button("Cancel", ask));
	expect(removed()).toEqual([]);
	await leave("Powerhouse", false);
	await press(button("Remove", group("Remove Powerhouse")!));
	expect(removed()).toEqual([{ key: KEYS.powerhouse, id: "powerhouse" }]);
	expect(rowOf(group("Desks"), "Powerhouse")).toBeUndefined();
	await act(async () => root.unmount());
});

test("removing a desk that added others says in one line that they stay, and lists nobody", async () => {
	keeps = [{ id: "mini", name: "Mini", kind: "desktop" }];
	const { root, group, button, press, leave, sent, act } = await desksPage();
	await leave("Beastie", false);
	const ask = group("Remove Beastie")!;
	expect(ask.querySelector(".set-row-detail")?.textContent).toBe("Desks and phones it added stay.");
	expect(ask.querySelector("li")).toBeNull();
	expect(sent("spaces.remove")).toEqual([{ key: KEYS.beastie, id: "beastie", dryRun: true }]);
	await press(button("Remove", ask));
	expect(sent("spaces.remove").at(-1)).toEqual({ key: KEYS.beastie, id: "beastie" });
	expect(rowOf(group("Desks"), "Mini")).not.toBeUndefined();
	await act(async () => root.unmount());
});

test("removing a desk as lost or compromised lists what goes with it before anything goes", async () => {
	falls = [{ id: "mini", name: "Mini", kind: "desktop" }];
	const { root, group, button, press, leave, sent, act } = await desksPage();
	await leave("Beastie", true);
	const ask = group("Remove Beastie")!;
	expect(ask.textContent).toContain("Remove Beastie as lost or stolen?");
	expect(ask.textContent).toContain("Also removes what it added, and whatever those added");
	expect([...ask.querySelectorAll("li")].map((one) => one.textContent)).toEqual(["Mini · Desktop"]);
	expect(sent("spaces.remove")).toEqual([{ key: KEYS.beastie, id: "beastie", compromised: true, dryRun: true }]);
	await press(button("Remove all 2", ask));
	expect(sent("spaces.remove")).toEqual([{ key: KEYS.beastie, id: "beastie", compromised: true, dryRun: true }, { key: KEYS.beastie, id: "beastie", compromised: true }]);
	expect(rowOf(group("Desks"), "Mini")).toBeUndefined();
	await act(async () => root.unmount());
});

test("what a lost desk added that another desk keeps in the Space is listed second, quietly, and only when there is any", async () => {
	falls = [{ id: "mini", name: "Mini", kind: "desktop" }];
	const first = await desksPage();
	await first.leave("Beastie", true);
	expect(first.group("Remove Beastie")!.querySelector('ul[aria-label="Stays in DFAM"]')).toBeNull();
	expect(first.group("Remove Beastie")!.textContent).not.toContain("Stays in DFAM");
	await first.act(async () => first.root.unmount());
	for (const restore of restores.splice(0).reverse()) restore();
	keeps = [{ id: "iphone", name: "George's iPhone", kind: "phone" }];
	const { root, group, button, leave, act } = await desksPage();
	await leave("Beastie", true);
	const ask = group("Remove Beastie")!;
	expect([...ask.querySelectorAll('ul[aria-label="Removed with Beastie"] li')].map((one) => one.textContent)).toEqual(["Mini · Desktop"]);
	expect([...ask.querySelectorAll('ul[aria-label="Stays in DFAM"] li')].map((one) => one.textContent)).toEqual(["George's iPhone · Phone"]);
	// The count on the key is of what goes, never of what stays.
	expect(button("Remove all 2", ask)).not.toBeUndefined();
	await act(async () => root.unmount());
});

test("desks that share an id have separate confirmations and only the chosen row leaves", async () => {
	members = dfamMembers();
	members.desks.push({ deskId: "powerhouse", key: "different-key", name: "Cabin", state: "offline", self: false, kind: "server" });
	const { root, group, button, press, leave, sent, act } = await desksPage();
	await leave("Cabin", false);
	expect(group("Remove Cabin")).not.toBeNull();
	await press(button("Remove", group("Remove Cabin")!));
	expect(sent("spaces.remove")).toEqual([{ id: "powerhouse", key: "different-key", dryRun: true }, { id: "powerhouse", key: "different-key" }]);
	expect(rowOf(group("Desks"), "Powerhouse")).toBeDefined();
	expect(rowOf(group("Desks"), "Cabin")).toBeUndefined();
	await act(async () => root.unmount());
});

test("a phone of the Space is listed with the phones and removed from all of it", async () => {
	const { root, group, press, button, sent, act } = await desksPage();
	const phones = group("Phones")!;
	expect([...phones.querySelectorAll(".set-row-name")].map((one) => one.textContent)).toEqual(["George's iPhone"]);
	// The list holds no taking away: the phone's page does, as its last group.
	expect(phones.querySelector(".set-key-danger")).toBeNull();
	await press(phones.querySelector('button[aria-label="Settings for George\'s iPhone"]'));
	await press(group("Remove George's iPhone")!.querySelector('button[aria-label="Remove George\'s iPhone from DFAM"]'));
	expect(sent("spaces.remove")).toEqual([]);
	expect(group("Remove George's iPhone")!.textContent).toContain("Remove George's iPhone from DFAM?");
	await press(button("Remove", group("Remove George's iPhone")!));
	expect(sent("spaces.remove")).toEqual([{ key: KEYS.phone, id: "iphone" }]);
	expect(group("Phones")).toBeNull();
	await act(async () => root.unmount());
});

test("this desk leaves a Space with a member list from Space options, linked or not", async () => {
	const { container, root, button, press, sent, act } = await desksPage();
	await press(container.querySelector('section[aria-label="Advanced"] button'));
	await press(button("Leave"));
	expect(container.textContent).toContain("Leave DFAM?");
	expect(sent("spaces.leave")).toEqual([]);
	await press(button("Leave"));
	expect(sent("spaces.leave")).toEqual([{ id: DFAM.id }]);
	await act(async () => root.unmount());
});

test("one switch turns cross-desk communications on or off for the whole Space", async () => {
	const { container, root, press, sent, act } = await desksPage();
	await press(container.querySelector('section[aria-label="Advanced"] button'));
	const all = () => [...container.querySelectorAll<HTMLInputElement>('input[role="switch"]')];
	expect(all().map((one) => one.getAttribute("aria-label"))).toEqual(["Teammates message across desks", "Allow phone & desk connections"]);
	expect(all()[0]!.checked).toBe(true);
	await press(all()[0]);
	expect(sent("spaces.set_comms")).toEqual([{ on: false }]);
	expect(all()[0]!.checked).toBe(false);
	expect(container.textContent).toContain("Nothing in or out");
	// The switch is the Space's, and answers no desk's ask and no teammate's card.
	expect(sent("desks.answer_comms")).toEqual([]);
	expect(sent("desks.take_messages")).toEqual([]);
	await act(async () => root.unmount());
});

test("Recent changes opens in a sheet on who did what to whom, with the key under it, newest first", async () => {
	const { root, group, press, button, act } = await desksPage();
	await press(document.querySelector('section[aria-label="Advanced"] button'));
	const all = group("History")!;
	const sheet = () => document.querySelector<HTMLElement>('[role="dialog"]');
	const lines = () => [...(sheet()?.querySelectorAll(".set-entry") ?? [])].map((row) => [row.querySelector(".set-entry-first")?.textContent, row.querySelector(".set-entry-second")?.textContent]);
	// Nothing unfolds on the page: the row says the latest, and Show opens the list beside it.
	expect(all.querySelectorAll(".set-row")).toHaveLength(1);
	expect(rowOf(all, "Recent Space changes")!.querySelector(".set-row-detail")?.textContent).toStartWith("Beastie added Mini · ");
	await press(rowOf(all, "Recent Space changes"));
	expect(sheet()!.getAttribute("aria-label")).toBe("Recent changes");
	expect(sheet()!.querySelector(".wz-others-lead")?.textContent).toBe("in DFAM");
	expect(lines()).toEqual([
		["Beastie added Mini", "m1N1k3yQ"],
		["Mac Studio added Beastie", "Be4st1eR"],
		["Mac Studio added George's iPhone", "ph0NeK7y"],
		["Mac Studio added Powerhouse", "p0WrH8se"],
		["Mac Studio created DFAM", "Zk3uQ1c9"],
	]);
	expect(all.querySelectorAll(".set-row")).toHaveLength(1);
	await press(button("Done", sheet()!));
	expect(sheet()).toBeNull();
	await act(async () => root.unmount());
});

test("a phone that left by itself is said to have left, whichever desktop signed it", async () => {
	const list = dfamMembers();
	const phone = list.log.find((entry) => entry.subject.key === KEYS.phone)!;
	members = { ...list, log: [{ ...phone, id: "left", ts: Date.now(), type: "remove", left: true }, ...list.log] };
	const { root, group, press, act } = await desksPage();
	await press(document.querySelector('section[aria-label="Advanced"] button'));
	const line = () => rowOf(group("History")!, "Recent Space changes")!.querySelector(".set-row-detail")?.textContent;
	expect(line()).toStartWith("George's iPhone left · ");
	await act(async () => root.unmount());
});

test("member changes and key codes stay in Advanced", async () => {
	const page = await desksPage();
	expect(page.container.textContent).not.toContain("was added to DFAM");
	for (const key of Object.values(KEYS)) expect(page.container.textContent).not.toContain(key.slice(0, 8));
	await page.act(async () => page.root.unmount());
});

test("no list, a refusal, or a server's own window leaves the page as it was", async () => {
	const server = dfamMembers();
	server.records = server.records.map((record) => (record.subject.id === "studio" ? { ...record, subject: { ...record.subject, kind: "server" as const } } : record));
	for (const answer of [null, new Error("Space membership is not available on this desk yet."), server]) {
		members = answer;
		links = [link({ deskId: "grizzly", name: "grizzly", state: "connected", asked: false, takesMessages: true })];
		const { container, root, group, menu, act } = await desksPage();
		expect(group("Phones")).toBeNull();
		expect(group("DFAM")).toBeNull();
		expect(container.textContent).not.toContain("Add to DFAM");
		expect(container.textContent).toContain("Connected · Linked");
		expect(container.querySelector('input[aria-label^="Allow cross-desk communications"]')).toBeNull();
		expect((await menu("grizzly")).map((one) => one.textContent)).toEqual(["Rename…", "Unlink…", "Forget…"]);
		await act(async () => root.unmount());
		for (const restore of restores.splice(0).reverse()) restore();
		const { replaceDesks } = await import("../src/desks");
		replaceDesks([]);
	}
});

test("a laptop and phone with no other desks need no placement or folder controls, on any page", async () => {
	const list = dfamMembers();
	const alone = () => {
		members = {
			...list,
			desks: list.desks.filter((d) => d.self),
			records: list.records.filter((r) => r.type !== "desk" || r.subject.key === KEYS.studio),
			log: [],
		};
		links = [];
	};
	alone();
	const devices = await desksPage();
	expect(devices.group("Desks")).not.toBeNull();
	// The Space's name is the page's title, renamed in place.
	expect(devices.container.querySelector('.set-title button[aria-label="Rename DFAM"]')).not.toBeNull();
	expect(devices.group("Phones")).not.toBeNull();
	expect(devices.button("Add desk")).toBeDefined();
	await devices.act(async () => devices.root.unmount());
	for (const restore of restores.splice(0).reverse()) restore();
	alone();
	const computers = await desksPage(() => {}, undefined, "computers");
	// One desk: Computers is this desk's runtime and image, and no placement.
	expect(computers.group("Teammate computers")).not.toBeNull();
	expect(computers.group("Teammates")).toBeNull();
	expect(computers.group("Desks")).toBeNull();
	await computers.act(async () => computers.root.unmount());
	for (const restore of restores.splice(0).reverse()) restore();
	alone();
	const tools = await desksPage(() => {}, undefined, "tools");
	expect(tools.group("MCP servers")).not.toBeNull();
	expect(tools.group("Project folders")).toBeNull();
	for (const cmd of ["spaces.computers", "desks.access"]) expect(tools.sent(cmd)).toHaveLength(0);
	await tools.act(async () => tools.root.unmount());
});

test("a previous host can still manage its hosted computers in Space after the last peer leaves", async () => {
	const list = dfamMembers();
	const left = () => {
		members = { ...list, desks: list.desks.filter((d) => d.self), log: [] };
		links = [];
	};
	left();
	const devices = await desksPage();
	expect(devices.sent("spaces.computers").length).toBeGreaterThan(0);
	await devices.act(async () => devices.root.unmount());
	for (const restore of restores.splice(0).reverse()) restore();
	left();
	asked = [];
	const computers = await desksPage(() => {}, undefined, "computers");
	expect(computers.group("Teammate computers")).not.toBeNull();
	expect(computers.sent("spaces.computers")).toHaveLength(0);
	await computers.act(async () => computers.root.unmount());
	for (const restore of restores.splice(0).reverse()) restore();
	left();
	asked = [];
	const tools = await desksPage(() => {}, undefined, "tools");
	expect(tools.group("Project folders")).toBeNull();
	expect(tools.sent("desks.access")).toHaveLength(0);
	await tools.act(async () => tools.root.unmount());
});

test("in a Space with another desk, Space shows remote work under each desk, and Tools asks for none", async () => {
	const tools = await desksPage(() => {}, undefined, "tools");
	expect(tools.group("Project folders")).toBeNull();
	expect(tools.sent("desks.work")).toHaveLength(0);
	await tools.act(async () => tools.root.unmount());
	for (const restore of restores.splice(0).reverse()) restore();
	const devices = await desksPage();
	const desks = devices.group("Desks")!;
	// Closed, a desk's row is one line pair; the setting is inside it.
	expect(desks.textContent).not.toContain(WORK);
	for (const desk of ["Mini", "Mac Studio", "Powerhouse", "Beastie"]) {
		const panel = await devices.unfold(desk);
		expect(panel.querySelector('section[aria-label="When teammates from other desks work here"]')).not.toBeNull();
	}
	await devices.act(async () => devices.root.unmount());
	// A Space of one desk has nobody on another desk to ask.
	for (const restore of restores.splice(0).reverse()) restore();
	const list = dfamMembers();
	members = { ...list, desks: list.desks.filter((desk) => desk.self) };
	const alone = await desksPage();
	expect(alone.group("Desks")!.textContent).not.toContain(WORK);
	await alone.act(async () => alone.root.unmount());
});

test("a phone paired with this desk and in the Space is one row, with a single Remove from Space action", async () => {
	remoteStatus = { enabled: true, host: "all", endpoint: null, endpoints: [], addresses: [], error: null, relay: null, publicUrl: null, devices: [
		{ id: "iphone", name: "George's iPhone", role: "owner", pairedAt: Date.now(), publicKey: KEYS.phone, kind: "phone" },
		{ id: "pixel", name: "Pixel", role: "companion", pairedAt: Date.now(), publicKey: "pixel-key", kind: "phone" },
		// The same id under another key is another phone: only the key the Space admitted is that member.
		{ id: "iphone", name: "Impostor", role: "owner", pairedAt: Date.now(), publicKey: "another-key", kind: "phone" },
	] };
	const list = dfamMembers();
	members = { ...list, devices: [...list.devices, { id: "ipad", key: "ipad-key", name: "iPad mini", kind: "phone" }] };
	const { container, root, group, press, button, sent, act } = await desksPage();
	const phones = group("Phones")!;
	// At rest the group is only phones by name: whether an app is open this minute is not said.
	const rows = [...phones.querySelectorAll(".set-row")];
	expect(rows.map((row) => row.querySelector(".set-row-name")?.textContent)).toEqual(["George's iPhone", "Pixel", "Impostor", "iPad mini"]);
	for (const row of rows) {
		expect(row.querySelector(".set-device")).not.toBeNull();
		expect(row.querySelector(".set-glyph")).toBeNull();
		expect(row.querySelector(".set-row-detail")).toBeNull();
	}
	expect(phones.querySelector(".set-group-count")).toBeNull();
	// The rows count the desks and phones, so the page's head repeats no count of them.
	expect(container.querySelector(".set-meta")).toBeNull();
	// Each row is one key to the phone's page, where it is taken away: paired here only, revoked here;
	// in the Space and paired here, removed from the Space.
	for (const row of rows) expect(row.tagName).toBe("BUTTON");
	await press(rowOf(phones, "Pixel"));
	expect(container.querySelector(".set-meta")?.textContent).toBe("Phone");
	expect(group("Remove Pixel")!.querySelector('button[aria-label^="Remove Pixel from"]')).toBeNull();
	expect(button("Remove", group("Remove Pixel")!)).toBeDefined();
	await press(container.querySelector(".set-back"));
	await press(rowOf(group("Phones"), "George's iPhone"));
	await press(group("Remove George's iPhone")!.querySelector('button[aria-label="Remove George\'s iPhone from DFAM"]'));
	expect(group("Remove George's iPhone")!.textContent).toContain("Remove George's iPhone from DFAM?");
	await press(button("Remove", group("Remove George's iPhone")!));
	expect(sent("spaces.remove")).toEqual([{ key: KEYS.phone, id: "iphone" }]);
	await act(async () => root.unmount());
});

test("a phone paired here before Spaces is added from its page, with nothing to scan", async () => {
	remoteStatus = { enabled: true, host: "all", endpoint: null, endpoints: [], addresses: [], error: null, relay: null, publicUrl: null, devices: [
		{ id: "old", name: "Old phone", role: "owner", pairedAt: Date.now(), publicKey: "old-key" },
		{ id: "pixel", name: "Pixel", role: "companion", pairedAt: Date.now(), publicKey: "pixel-key" },
	] };
	const waits = (id: string, coming: boolean) => ({ id, name: id === "old" ? "Old phone" : id, pairedAt: Date.now(), sure: true, coming });
	joinable = [waits("old", false), waits("other", true), waits("third", false)];
	const { container, root, group, press, button, sent, act } = await desksPage(undefined, undefined, "devices", (wireFor) => {
		const own = wireFor("local");
		const can = own.can.bind(own);
		const spies = [
			spyOn(own, "can").mockImplementation((cap) => cap === "spaceSetup" || can(cap)),
			spyOn(own, "onConnection").mockImplementation((watch) => { watch("open"); return () => {}; }),
		];
		restores.push(...spies.map((spy) => () => spy.mockRestore()));
	});
	await press(rowOf(group("Phones"), "Pixel"));
	expect(group("About this phone")!.textContent).not.toContain("Add to DFAM");
	await press(container.querySelector(".set-back"));
	await press(rowOf(group("Phones"), "Old phone"));
	const about = () => group("About this phone")!;
	expect(rowOf(about(), "Add to DFAM")?.textContent).toContain("Nothing to scan");
	await press(button("Add", about()));
	// One already waiting keeps its place, and one that waits can be let go again.
	expect(sent("spaces.phones")).toEqual([{ id: DFAM.id, phones: ["old", "other"] }]);
	await act(async () => root.unmount());
});

test("Devices has no desk-wide move action or Home tag", async () => {
	const { root, group, act } = await desksPage();
	const desks = group("Desks")!;
	expect(desks.textContent).not.toContain("Home");
	expect(group("Home")).toBeNull();
	expect(desks.querySelector('button[aria-label="More for Mac Studio"]')).toBeNull();
	await act(async () => root.unmount());
});


test("Computers is this desk's runtime, image and releases without duplicate Space hosting rows", async () => {
	const host = (id: string, key: string, name: string) => ({ id, admission: key, state: "available" as const, name });
	computers = {
		here: "studio", home: "studio", offering: true, root: KEYS.studio, space: "DFAM", hosted: [],
		hosts: [host("studio", KEYS.studio, "Mac Studio"), host("powerhouse", KEYS.powerhouse, "Powerhouse")],
	};
	const { container, root, group, act } = await desksPage(() => {}, undefined, "computers");
	expect(container.querySelector(".set-title")?.textContent).toBe("Computers");
	expect([...container.querySelectorAll("section.set-group")].map((one) => one.getAttribute("aria-label"))).toEqual(["Teammate computers"]);
	expect([...group("Teammate computers")!.querySelectorAll(".set-row-name")].map((one) => one.textContent)).toEqual(["Runtime", "Image", "Releases"]);
	expect(group("In DFAM")).toBeNull();
	expect(container.textContent).not.toContain("Manage");
	await act(async () => root.unmount());
});

test("an offline desk shows only the last choice for this Space, key and admission", async () => {
	const list = dfamMembers();
	members = list;
	const signatures = list.records.filter((r) => r.subject.key === KEYS.beastie).map((r) => r.sig).sort();
	const keep = (space: string, key: string, records: string[], mode: string) => {
		localStorage.setItem("hotline.deskWork:" + JSON.stringify([space, "beastie", key, records]), mode);
	};
	keep("another-space", KEYS.beastie, signatures, "always");
	keep(list.space.id, "old-key", signatures, "always");
	keep(list.space.id, KEYS.beastie, ["older"], "always");
	keep(list.space.id, KEYS.beastie, signatures, "never");
	const devices = await desksPage();
	const group = await devices.unfold("Beastie");
	expect(group.textContent).toContain("Never allow");
	expect(group.textContent).not.toContain("Always allow");
	await devices.act(async () => devices.root.unmount());
});

test("a desk removed and admitted again under the same key, in one update while offline, shows the new admission's choice and never the old one's", async () => {
	const list = dfamMembers();
	members = list;
	const keep = (records: string[], mode: string) => {
		localStorage.setItem(`hotline.deskWork:${JSON.stringify([list.space.id, "beastie", KEYS.beastie, records])}`, mode);
	};
	const signatures = list.records.filter((r) => r.subject.key === KEYS.beastie).map((r) => r.sig).sort();
	keep(signatures, "always");
	const devices = await desksPage();
	const work = (panel: HTMLElement) => rowOf(panel, WORK)?.textContent ?? "";
	expect(work(await devices.unfold("Beastie"))).toContain("Always allow");

	// The next list has it removed and admitted again, the same key, and still offline: one update, the row never unmounted.
	const admitted = list.records.find((r) => r.type === "desk" && r.subject.key === KEYS.beastie)!;
	const again = { ...list, records: [...list.records, { ...admitted, type: "remove" as const, sig: "removed" }, { ...admitted, ts: admitted.ts + 60_000, sig: "admitted-again" }] };
	const { refreshSpaces } = await import("../src/spaces");
	members = again;
	await devices.act(async () => refreshSpaces());
	await devices.settle();
	const unknown = work(await devices.unfold("Beastie"));
	expect(unknown).toContain(WORK);
	expect(unknown).not.toContain("Always allow");

	// What this admission said last, once it has said it, is what is shown.
	keep(again.records.filter((r) => r.subject.key === KEYS.beastie).map((r) => r.sig).sort(), "never");
	members = { ...again, records: [...again.records] };
	await devices.act(async () => devices.root.unmount());
	const reopened = await desksPage();
	const shown = work(await reopened.unfold("Beastie"));
	expect(shown).toContain("Never allow");
	expect(shown).not.toContain("Always allow");
	await reopened.act(async () => reopened.root.unmount());
});

/** Powerhouse open as owner, granting only what `can` lists, its roles answered by `roles`. */
function powerhouse(can: string[], roles: () => Promise<unknown>) {
	return (wireFor: typeof import("../src/desks").wireFor) => {
		const wire = wireFor("powerhouse");
		const granted = spyOn(wire, "can").mockImplementation((name) => can.includes(name));
		const open = spyOn(wire, "onConnection").mockImplementation((watch) => { watch("open"); return () => {}; });
		const read = spyOn(wire, "command").mockImplementation((async (cmd: string) => (cmd === "spaces.status" ? DFAM : cmd === "desks.tags" ? roles() : [])) as typeof wire.command);
		restores.push(() => granted.mockRestore(), () => open.mockRestore(), () => read.mockRestore());
	};
}

test("a desk's roles are the quiet line under it, and its chevron opens them, closes them, and says so", async () => {
	const devices = await desksPage(() => {}, undefined, "devices", powerhouse(["deskTags", "deskWork"], async () => ({ teammates: true, computers: true, relayId: null, relayCapable: false })));
	const desks = devices.group("Desks")!;
	const row = rowOf(desks, "Powerhouse")!;
	expect(row.querySelector(".set-row-detail")?.textContent).toBe("Server · Always on");
	expect(row.querySelector(".set-row-detail")?.getAttribute("title")).toBe("Server · Always on · Runs virtual computers");
	const panel = await devices.unfold("Powerhouse");
	expect(panel.querySelector(".set-title")?.textContent).toBe("Powerhouse");
	expect([...panel.querySelectorAll("input[role=switch]")].map((one) => one.getAttribute("aria-label"))).toEqual(["Teammates on Powerhouse", "Computers on Powerhouse"]);
	await devices.press(panel.querySelector(".set-back"));
	expect(devices.caret("Powerhouse")).not.toBeNull();
	await devices.act(async () => devices.root.unmount());
});

test("a closed desk that needs the person says so on its row in a few words, and the whole sentence is inside", async () => {
	// Open as owner, but too old to say whether teammates on other desks can work there.
	const devices = await desksPage(() => {}, undefined, "devices", powerhouse([], async () => null));
	const desks = devices.group("Desks")!;
	const detail = () => rowOf(desks, "Powerhouse")!.querySelector(".set-row-detail");
	expect(detail()?.textContent).toBe("Server · Always on");
	const panel = await devices.unfold("Powerhouse");
	expect(panel.textContent).toContain("It needs a Hotline update before teammates on other desks can work there.");
	await devices.act(async () => devices.root.unmount());
});

test("roles that could not be read are said on the closed row, and in their place inside", async () => {
	const devices = await desksPage(() => {}, undefined, "devices", powerhouse(["deskTags", "deskWork"], async () => { throw new Error("no"); }));
	const desks = devices.group("Desks")!;
	const detail = rowOf(desks, "Powerhouse")!.querySelector(".set-row-detail");
	expect(detail?.textContent).toBe("Couldn’t read its roles");
	expect(detail?.getAttribute("data-tone")).toBe("danger");
	expect(devices.caret("Powerhouse")?.getAttribute("aria-label")).toBe("Settings for Powerhouse");
	const panel = await devices.unfold("Powerhouse");
	expect(rowOf(panel, "Roles")!.querySelector(".set-row-detail")?.textContent).toBe("Could not read the roles on this desk.");
	await devices.act(async () => devices.root.unmount());
});

test("a desk has two ways out, Remove, held, and a row for a lost or stolen one; from the keyboard Remove asks first, and Cancel removes nothing", async () => {
	const { root, group, press, button, unfold, sent, act } = await desksPage();
	await unfold("Powerhouse");
	const out = group("Remove Powerhouse")!;
	expect([...out.querySelectorAll(".set-row-name")].map((one) => one.textContent)).toEqual(["Remove Powerhouse", "This device was lost or stolen"]);
	await press(out.querySelector('button[aria-label="Remove Powerhouse from DFAM"]'));
	expect(group("Remove Powerhouse")!.textContent).toContain("Remove Powerhouse from DFAM?");
	// Asking only reads what would go with it.
	const removed = () => sent("spaces.remove").filter((one) => !(one as { dryRun?: boolean }).dryRun);
	expect(removed()).toEqual([]);
	await press(button("Cancel", group("Remove Powerhouse")!));
	// The removal group folds back to its two ways out.
	expect(group("Remove Powerhouse")!.querySelector('button[aria-label="Remove Powerhouse from DFAM"]')).not.toBeNull();
	expect(removed()).toEqual([]);
	await act(async () => root.unmount());
});

test("held to the end, a desk's Remove takes it out of the Space at once, with no question", async () => {
	const { root, group, unfold, sent, act } = await desksPage();
	document.documentElement.style.setProperty("--dur-hold", "20ms");
	await unfold("Powerhouse");
	const key = group("Remove Powerhouse")!.querySelector<HTMLButtonElement>('button[aria-label="Remove Powerhouse from DFAM"]')!;
	await act(async () => {
		key.dispatchEvent(new window.PointerEvent("pointerdown", { bubbles: true, cancelable: true, button: 0, pointerId: 1 }) as never);
	});
	expect(key.textContent).toBe("Keep holding");
	await act(async () => new Promise((done) => setTimeout(done, 60)));
	expect(sent("spaces.remove")).toEqual([{ key: KEYS.powerhouse, id: "powerhouse" }]);
	document.documentElement.style.removeProperty("--dur-hold");
	await act(async () => root.unmount());
});

test("a solo desk still opens its settings", async () => {
	const list = dfamMembers();
	members = { ...list, desks: list.desks.filter((desk) => desk.self) };
	const { root, group, caret, act } = await desksPage();
	expect(rowOf(group("Desks"), "Mac Studio")).toBeDefined();
	expect(caret("Mac Studio")).not.toBeNull();
	expect(group("Desks")!.querySelector("button.set-more")).toBeNull();
	await act(async () => root.unmount());
});

test("tag switches change only their own target, and Relay waits for confirmation", async () => {
	const { wireFor, replaceDesks, LOCAL_DESK } = await import("../src/desks");
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { RoleRows, useDeskTags } = await import("../src/components/DeskTags");
	replaceDesks([
		{ id: LOCAL_DESK, name: "Local", kind: "local", origin: "http://127.0.0.1/desk", token: "local" },
		{ id: "server", name: "Garden", kind: "remote", origin: "http://127.0.0.1/server", token: "remote", state: "open" },
	]);
	const writes: unknown[] = [];
	const offer = { deskId: "server", key: "server-key", base: "https://garden.test", previous: null };
	for (const id of [LOCAL_DESK, "server"]) {
		const wire = wireFor(id);
		const can = spyOn(wire, "can").mockImplementation((cap) => cap === "deskTags");
		const onConnection = spyOn(wire, "onConnection").mockImplementation((watch) => { watch("open"); return () => {}; });
		const command = spyOn(wire, "command").mockImplementation((async (cmd: string, params: { change?: { tag: string; enabled?: boolean; deskId?: string } }) => {
			const change = params.change;
			if (change) writes.push([id, cmd, change]);
			return { computers: change?.enabled ?? false, teammates: true, relayCapable: id === "server", relayId: change?.tag === "chooseRelay" && writes.length === 3 ? "server" : null,
				spaceRelay: { base: id === "server" ? offer.base : null, revision: null, offer: change?.tag === "offerRelay" ? offer : null, affected: ["Local"], away: ["Cottage"], ready: [] } };
		}) as typeof wire.command);
		restores.push(() => can.mockRestore(), () => onConnection.mockRestore(), () => command.mockRestore());
	}
	function Tags() {
		const tags = useDeskTags([[LOCAL_DESK, "a"], ["server", "b"]]);
		return <RoleRows server tags={tags} on="server" name="Garden" deskId="server" memberKey="server-key" />;
	}
	const element = document.createElement("div");
	document.body.append(element);
	const root = createRoot(element);
	await act(async () => root.render(<Tags />));
	const press = async (label: string) => act(async () => {
		const button = [...element.querySelectorAll<HTMLElement>("input, button")].find((one) => one.getAttribute("aria-label") === label || one.textContent === label);
		if (!button) throw new Error(label);
		button.click();
	});
	expect(writes).toEqual([]);
	await press("Computers on Garden");
	expect(writes).toEqual([["server", "desks.tags", { tag: "computers", enabled: true }]]);
	await press("Relay on Garden");
	expect(document.activeElement?.textContent).toBe("Cancel");
	await press("Cancel");
	expect(writes).toHaveLength(1);
	await press("Relay on Garden");
	await press("Use as Relay");
	expect(writes[1]).toEqual(["server", "desks.tags", { tag: "offerRelay", previous: null, base: offer.base }]);
	expect(writes[2]).toEqual([LOCAL_DESK, "desks.tags", { tag: "chooseRelay", previous: null, route: offer }]);
	await press("Relay on Garden");
	expect(element.textContent).toContain("Cottage");
	expect(element.textContent).toContain("Local");
	expect(document.activeElement?.textContent).toBe("Cancel");
	await press("Remove Relay");
	expect(writes[3]).toEqual([LOCAL_DESK, "desks.tags", { tag: "chooseRelay", previous: null, route: null }]);
	await act(async () => root.unmount());
});

test("a move shows the whole schedule as plain text while authorizing it to run", async () => {
	const { root, act, press, settle } = await desksPage();
	const { wireFor, LOCAL_DESK } = await import("../src/desks");
	const { MoveTeammate } = await import("../src/components/MoveTeammate");
	const prompt = "First line\nSecond line\nReview the last instruction as well. ".repeat(12);
	for (const id of [LOCAL_DESK, "powerhouse"]) {
		const wire = wireFor(id);
		const can = spyOn(wire, "can").mockImplementation((cap) => cap === "deskTags" || cap === "teammateMove");
		const on = spyOn(wire, "onConnection").mockImplementation((watch) => { watch("open"); return () => {}; });
		const command = spyOn(wire, "command").mockImplementation((async (cmd: string, params: { action?: { resume: boolean } }) => {
			if (cmd === "spaces.members") return members;
			if (cmd === "spaces.status") return DFAM;
			if (cmd === "desks.tags") return { teammates: true };
			if (cmd === "backends.list") return [{ id: "codex" }];
			if (cmd === "spaces.move") return {
				from: { desk: "studio" }, to: { desk: "powerhouse" }, schedules: 1, teammates: ["Ada"],
				selection: { space: DFAM.id, ids: ["ada"], agents: ["codex"], resume: params.action?.resume,
					running: [{ id: "job", personaId: "ada", prompt, nextAt: Date.now() + 30_000 }] },
			};
			return null;
		}) as typeof wire.command);
		restores.push(() => can.mockRestore(), () => on.mockRestore(), () => command.mockRestore());
	}
	try {
		await act(async () => root.render(<MoveTeammate picked={{ id: "ada", name: "Ada", source: LOCAL_DESK, all: ["ada"] }} close={() => {}} />));
		await settle();
		await press(document.querySelector('button[aria-label="Runs on"]'));
		await press(document.querySelector('[role="menuitem"]'));
		const preview = document.querySelector("button.move-prompt");
		expect(preview?.getAttribute("aria-expanded")).toBe("false");
		await press(preview);
		expect(preview?.getAttribute("aria-expanded")).toBe("true");
		await press(document.querySelector('[role="switch"]'));
		const full = document.querySelector("span.move-prompt");
		expect(full?.textContent).toBe(prompt);
		expect(full?.hasAttribute("aria-expanded")).toBe(false);
		expect(full?.closest("button")).toBeNull();
		expect(document.querySelector("button.move-prompt")).toBeNull();
	} finally {
		await act(async () => root.unmount());
	}
});

test("a move neither starts from nor goes to a desk paired under a member's id with another key, and does under the member's own key", async () => {
	const PAIRED = "Pa1r3dK3yQ8wE5rT2yU9iO6pA3sD0fG7hJ4kL1zX8cV";
	const { root, act, press, settle } = await desksPage();
	const { wireFor, replaceDesks, LOCAL_DESK } = await import("../src/desks");
	const { refreshSpaces } = await import("../src/spaces");
	const { MoveTeammate } = await import("../src/components/MoveTeammate");
	const mockSeat = (id: string) => {
		const wire = wireFor(id);
		const can = spyOn(wire, "can").mockImplementation((cap) => cap === "deskTags" || cap === "teammateMove");
		const on = spyOn(wire, "onConnection").mockImplementation((watch) => { watch("open"); return () => {}; });
		const command = spyOn(wire, "command").mockImplementation((async (cmd: string) => {
			if (cmd === "spaces.members") return members;
			if (cmd === "spaces.status") return DFAM;
			if (cmd === "desks.tags") return { teammates: true };
			return null;
		}) as typeof wire.command);
		restores.push(() => can.mockRestore(), () => on.mockRestore(), () => command.mockRestore());
	};
	mockSeat(LOCAL_DESK);
	const show = async (key: string, source: string) => {
		await act(async () => {
			replaceDesks([
				{ id: LOCAL_DESK, name: "This computer", kind: "local" as const, origin: "http://127.0.0.1/local", token: "t-local" },
				{ id: "powerhouse", name: "Powerhouse", kind: "remote" as const, key, origin: "http://127.0.0.1/powerhouse", token: "t-powerhouse", state: "open" as const },
			]);
			mockSeat("powerhouse");
		});
		refreshSpaces();
		await act(async () => root.render(<MoveTeammate key={`${key}:${source}`} picked={{ id: "ada", name: "Ada", source, all: ["ada"] }} close={() => {}} />));
		await settle();
	};
	const choices = async () => {
		const picker = document.querySelector('button[aria-label="Runs on"]');
		if (!picker) return null;
		await press(picker);
		return [...document.querySelectorAll('[role="menuitem"]')].map((one) => one.textContent);
	};
	try {
		// Another computer under Powerhouse's id: not a place to move to, nor a desk to move from.
		await show(PAIRED, LOCAL_DESK);
		expect(await choices()).toEqual([]);
		await show(PAIRED, "powerhouse");
		expect(document.body.textContent).toContain("Reconnect both desks in this Space to move a teammate.");
		// Powerhouse under its own key is both.
		await show(KEYS.powerhouse, LOCAL_DESK);
		expect(await choices()).toEqual(["Powerhouse"]);
		await show(KEYS.powerhouse, "powerhouse");
		expect(document.body.textContent).not.toContain("Reconnect both desks in this Space to move a teammate.");
		// A second member under Powerhouse's id: the id is neither's, so neither is a place to move to or from.
		const list = dfamMembers();
		members = { ...list, desks: [...list.desks, { deskId: "powerhouse", name: "Powerhouse", key: PAIRED, state: "inSpace", self: false }] };
		refreshSpaces();
		await show(KEYS.powerhouse, LOCAL_DESK);
		expect(await choices()).toEqual([]);
		await show(KEYS.powerhouse, "powerhouse");
		expect(document.body.textContent).toContain("Reconnect both desks in this Space to move a teammate.");
	} finally {
		await act(async () => root.unmount());
	}
});

test("a confirmed link and a different pairing sharing its id have separate names and controls", async () => {
	links = [link(), link({ deskId: "grizzly", key: "a", name: "Cabin", state: "connected", asked: false })];
	const page = await desksPage();
	const other = page.group("Other desks")!;
	expect(rowOf(other, "Cabin")).toBeDefined();
	expect(rowOf(other, "grizzly")).toBeDefined();
	const { deskTagName, linkNamesNow } = await import("../src/deskLinks");
	expect(deskTagName({ id: "grizzly", name: "grizzly", key: "b" }, linkNamesNow())).toBe("grizzly");
	expect(deskTagName({ id: "grizzly", name: "grizzly", key: "a" }, linkNamesNow())).toBe("Cabin");
	const menu = await page.menu("Cabin");
	expect(menu.map((item) => item.textContent)).toEqual(["Rename…", "Unlink…"]);
	await page.press(menu[1]);
	expect(other.textContent).toContain("Unlink Cabin?");
	expect(other.textContent).not.toContain("Unlink grizzly?");
	await page.press(page.button("Cancel", other));
	const paired = await page.menu("grizzly");
	expect(paired.map((item) => item.textContent)).toEqual(["Forget…"]);
	await page.press(paired[0]);
	expect(other.textContent).toContain("Forget grizzly?");
	expect(other.textContent).not.toContain("Forget Cabin?");
	await page.act(async () => page.root.unmount());
});

test("a member with another key cannot suppress review of a newly paired desk", async () => {
	const list = dfamMembers();
	list.desks.push({ deskId: "grizzly", name: "Cabin", key: "a", state: "offline", self: false, kind: "server" });
	members = list;
	const page = await desksPage(() => {}, "grizzly");
	expect(page.group("Add grizzly to DFAM")?.textContent).toContain("as a server?");
	expect(page.sent("desks.link")).toEqual([]);
	await page.act(async () => page.root.unmount());
});

test("soft version floor (M2): a desk with outdated/needsUpdate flags shows an Update desk banner and stays usable", async () => {
	const list = dfamMembers();
	list.desks = list.desks.map((d) => (d.deskId === "powerhouse" ? { ...d, state: "inSpace" } : d));
	members = list;
	const { replaceDesks, LOCAL_DESK } = await import("../src/desks");
	const page = await desksPage();
	await page.act(async () => {
		replaceDesks([
			{ id: LOCAL_DESK, name: "This computer", kind: "local" as const, origin: "http://127.0.0.1/local", token: "t-local" },
			{ id: "powerhouse", name: "Powerhouse", kind: "remote" as const, key: KEYS.powerhouse, origin: "http://127.0.0.1/powerhouse", token: "t-powerhouse", state: "open" as const, outdated: true, needsUpdate: true },
		]);
	});
	await page.settle();
	const desks = page.group("Desks")!;
	const row = rowOf(desks, "Powerhouse")!;
	expect(row.querySelector(".set-glyph")?.getAttribute("data-state")).toBe("warn");
	expect(row.querySelector(".set-row-detail")?.textContent).toBe("Update Hotline on Powerhouse");
	expect(desks.textContent).not.toContain("Update desk");
	// Remains expandable and openable while below the soft floor.
	const items = await page.inside("Powerhouse");
	expect(items).toContain("Open desk");
	expect(items).toContain("Remove Powerhouse");
	await page.act(async () => page.root.unmount());
});

test("active remote operations on a remote server appear in its expanded row with Stop (E9)", async () => {
	const stopped: { desk: string; cmd: string; params: unknown }[] = [];
	const page = await desksPage(() => {}, undefined, "devices", (wireFor) => {
		const wire = wireFor("powerhouse");
		const can = spyOn(wire, "can").mockImplementation((cap) => cap === "deskWork");
		const onConn = spyOn(wire, "onConnection").mockImplementation((watch) => { watch("open"); return () => {}; });
		const sub = spyOn(wire, "subscribe").mockImplementation(((target: unknown, handlers: { snapshot(items: unknown[]): void }) => {
			if ((target as { view?: string }).view === "computerAccess") {
				handlers.snapshot([{ id: "op-1", name: "Ada", deskName: "Mac Studio", action: "shell", path: "", detail: "ls -la" }]);
			}
			return () => {};
		}) as typeof wire.subscribe);
		const cmd = spyOn(wire, "command").mockImplementation((async (name: string, params: unknown) => {
			stopped.push({ desk: "powerhouse", cmd: name, params });
			if (name === "desks.work") return { mode: "ask" };
			return null;
		}) as typeof wire.command);
		restores.push(() => can.mockRestore(), () => onConn.mockRestore(), () => sub.mockRestore(), () => cmd.mockRestore());
	});
	const panel = await page.unfold("Powerhouse");
	expect(panel.textContent).toContain("Ada · Mac Studio");
	expect(panel.textContent).toContain("Running a command");
	await page.press(panel.querySelector('button[aria-label="Stop Ada on Powerhouse"]'));
	expect(stopped.filter((entry) => entry.cmd === "desks.stop")).toEqual([
		{ desk: "powerhouse", cmd: "desks.stop", params: { operation: "op-1" } },
	]);
	await page.act(async () => page.root.unmount());
});
