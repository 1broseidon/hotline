import { expect, test } from "bun:test";
import type { InboxItem } from "../src/generated/contract";

/*
 * Inbox wording for teammates on linked desks: an item still on its way to
 * one is not delivered yet, and a link this desk does not dial says asleep.
 */

test("an item on its way to a linked desk reads as not delivered yet, and held there as awaiting approval", async () => {
	const { stateWord, senderWords, toWords } = await import("../src/inbox");
	const item = (fields: Partial<InboxItem>) => ({ id: "i", ts: 1, from: "clementine", fromThread: { kind: "dm", key: "clementine" }, to: "grizzly-desk/lou", title: "t", body: "", wants: "answer", state: "new", receipts: [], senderTold: 0, ...fields }) as InboxItem;
	expect(stateWord(item({ crossing: "waiting" }))).toBe("Not delivered");
	expect(stateWord(item({ crossing: "held" }))).toBe("Awaiting approval");
	expect(stateWord(item({ crossing: "in" }))).toBe("Sent");
	expect(stateWord(item({ crossing: "waiting", state: "closed", outcome: "expired" }))).not.toBe("Not delivered");
	// Its files on their way: sent from here, fetched there.
	expect(stateWord(item({ crossing: "fetching" }))).toBe("Sending files");
	expect(stateWord(item({ from: "grizzly-desk/lou", to: "clementine", held: true, fetching: true }))).toBe("Fetching files");
	expect(stateWord(item({ from: "grizzly-desk/lou", to: "clementine", held: true }))).toBe("Awaiting approval");
	// Unknown to the roster, a linked teammate is a teammate until the desk names it.
	expect(senderWords(item({ from: "grizzly-desk/lou" }), () => undefined)).toBe("A teammate");
	expect(toWords(["grizzly-desk/lou"], () => undefined)).toBe("a teammate");
});

test("an item from a linked desk whose files are being fetched says so, needs nothing of the person, and one whose fetch failed says why", async () => {
	const { receiptRows, topic, stateWord, topicLine } = await import("../src/inbox");
	const item = (fields: Partial<InboxItem>) => ({ id: "i", ts: 1, from: "grizzly-desk/lou", fromThread: { kind: "dm", key: "lou" }, to: "clementine", title: "Logs", body: "", wants: "answer", state: "new", receipts: [], senderTold: 0, ...fields }) as InboxItem;
	const fetching = item({ held: true, fetching: true, files: ["logs.bin"], filesBytes: 1_200_000 });
	expect(receiptRows(fetching).at(-1)).toEqual({ at: 1, word: "Fetching files", detail: "1 file, 1.1 MB" });
	// Held for the card, the person sees what it carries before letting it in.
	const held = item({ held: true, files: ["logs.bin", "notes.txt"], filesBytes: 1_200_003 });
	expect(receiptRows(held).at(-1)).toEqual({ at: 1, word: "Awaiting approval", detail: "needs your OK · 2 files, 1.1 MB", warn: true });
	expect(receiptRows(item({ held: true })).at(-1)?.detail).toBe("needs your OK");
	expect(topic("clementine", "i", [fetching]).held).toBe(false);
	const why = "Its files could not be fetched from grizzly: a file was not what the item said it was.";
	const failed = item({ held: true, fetching: true, state: "closed", outcome: "dropped", reason: why, receipts: [{ state: "closed", at: 2, outcome: "dropped", reason: why }] });
	expect(stateWord(failed)).toBe("Dropped");
	expect(receiptRows(failed).at(-1)).toEqual({ at: 2, word: "Dropped", detail: why });
	expect(topicLine(topic("clementine", "i", [failed]), () => "Lou on grizzly").text).toBe(`Lou on grizzly · Dropped · ${why}`);
});

test("an Always held by a teammate on a linked desk names it by its desk, and says when it has left", async () => {
	const { linkedTeammateName } = await import("../src/deskLinks");
	const links = [{ deskId: "grizzly-desk", name: "grizzly", dials: true, state: "connected" as const, teammates: [{ personaId: "lou", name: "Lou", state: "idle", workingOn: { title: "" } }], takesMessages: true }] as unknown as Parameters<typeof linkedTeammateName>[1];
	expect(linkedTeammateName("grizzly-desk/lou", links)).toBe("Lou on grizzly");
	expect(linkedTeammateName("grizzly-desk/mo", links)).toBe("A teammate no longer on grizzly");
	expect(linkedTeammateName("other-desk/lou", links)).toBeUndefined();
	expect(linkedTeammateName("lou", links)).toBeUndefined();
});

test("a link this desk does not dial says the other desk is asleep, not that this one is reconnecting", async () => {
	const { linkWords } = await import("../src/deskLinks");
	const link = { deskId: "grizzly", key: "g", name: "grizzly", dials: false, state: "offline", teammates: [], takesMessages: true } as unknown as Parameters<typeof linkWords>[0];
	expect(linkWords(link)).toBe("Linked, asleep");
	expect(linkWords({ ...link, dials: true })).toBe("Linked, reconnecting…");
	expect(linkWords({ ...link, state: "connected" })).toBe("Teammates linked");
});
