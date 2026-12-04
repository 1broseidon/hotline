import { describe, expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import type { TranscriptEvent } from "../src/generated/contract";

// Rendering needs the shell's platform and motion preference, not a live desk.
Object.assign(globalThis, { window: { matchMedia: () => ({ matches: false }) } });
const { Transcript, deliveryLine, deliveryMissed, peerLine, superseded, turnCauseLine, stepRuns } = await import("../src/components/Transcript");

const handoff = {
	kind: "handoff",
	personaId: "mack",
	name: "Mack",
	threadKey: "ada~mack",
	requestId: "request-123",
	about: "Implement the fix",
} as const;
const delivery: Extract<TranscriptEvent, { kind: "delivery" }> = {
	kind: "delivery", id: "delivery-123", ts: 1, cause: handoff,
	text: "Implement the fix and report back.", receipt: "read",
};
const pause: Extract<TranscriptEvent, { kind: "exchange_paused" }> = {
	kind: "exchange_paused", id: "pause-123", ts: 2,
	withPersonaId: "mack", withName: "Mack", exchanges: 12, status: "pending",
};

function transcript(events: TranscriptEvent[]): string {
	return renderToStaticMarkup(
		<Transcript personaId="ada" name="Ada" events={events} streaming={[]} live={false} focus={null} />,
	);
}

describe("Ask or hand off", () => {
	test("step counts belong to each run, not the whole thread", () => {
		const events: TranscriptEvent[] = [
			{ kind: "thought", id: "old-thought", ts: 1, text: "Earlier work" },
			{ kind: "turn", id: "old-turn", ts: 2, stopReason: "end_turn" },
			delivery,
			{ kind: "thought", id: "new-thought", ts: 3, text: "New work" },
			{ kind: "thought", id: "new-thought-2", ts: 4, text: "Another step" },
		];
		const runs = stepRuns(events, []);
		expect(runs.map((run) => run.items.length)).toEqual([1, 2]);
		expect(runs.map((run) => run.id)).toEqual(["old-thought", "new-thought"]);
	});

	test("a handoff is quiet and inspectable, said in the person's terms (never \"handed you\"), and says when it is still queued", () => {
		expect(deliveryLine(delivery, "Ada")).toEqual({ name: "Mack", said: "handed this to Ada · Implement the fix and report back." });
		expect(deliveryMissed(delivery)).toBe(false);
		const html = transcript([delivery]);
		expect(html).toContain("<button");
		expect(html).toContain("handed this to Ada · Implement the fix");
		expect(html).not.toContain("queued");
		expect(html).not.toContain("Linked with");
		const queued = transcript([{ ...delivery, receipt: "sent" }]);
		expect(queued).toContain("· queued");
		expect(turnCauseLine([{ ...delivery, receipt: "sent" }])).toBeNull();
	});

	test("an answer's preview skips an opener that only acknowledges the work", () => {
		expect(deliveryLine({ ...delivery, text: "On it.\n\n7.0.0-31-generic" }, "Ada")?.said).toBe("handed this to Ada · 7.0.0-31-generic");
		expect(deliveryLine({ ...delivery, text: "Sure!" }, "Ada")?.said).toBe("handed this to Ada · Sure!");
		expect(deliveryLine({ ...delivery, text: "On it now, the build is red" }, "Ada")?.said).toBe("handed this to Ada · On it now, the build is red");
	});

	test("a quoted line reads as words, not markdown", () => {
		expect(deliveryLine({ ...delivery, text: "`GET /receipts` is **live**" }, "Ada")?.said).toBe("handed this to Ada · GET /receipts is live");
	});

	test("the pending pair pause offers Keep going and Stop", () => {
		const html = transcript([pause]);
		expect(html).toContain("Ada");
		expect(html).toContain("Mack");
		expect(html).toContain("12");
		expect(html).toContain(">Keep going<");
		expect(html).toContain(">Stop<");
		expect(html).not.toContain("Stop exchange");
		expect(html).not.toContain("Unlink");
	});

	for (const [status, label] of [["resumed", "Exchange resumed"], ["stopped", "Stopped. Write to either of them to start again."]] as const) {
		test(`a ${status} pause has no live decision buttons`, () => {
			const html = transcript([{ ...pause, status }]);
			expect(html).toContain(label);
			expect(html).not.toContain("Keep going");
			expect(html).not.toContain(">Stop<");
		});
	}

	test("a waiting pause is one of the cards in Needs you, with its line, until it is answered", async () => {
		const { askLine, openAsks } = await import("../src/components/transcript/AskCard");
		expect(openAsks([pause]).map((ask) => ask.id)).toEqual(["pause-123"]);
		expect(askLine(openAsks([pause])[0]!, "Ada")).toBe("Paused with Mack");
		expect(openAsks([{ ...pause, status: "stopped" }])).toEqual([]);
		expect(openAsks([{ ...pause, status: "resumed" }])).toEqual([]);
	});

	const upInAccess: Extract<TranscriptEvent, { kind: "permission" }> = {
		kind: "permission",
		id: "perm:collab:1",
		ts: 3,
		requestId: "collab:1",
		title: "Goldie wants Huck to do work\n\nHuck has more access than Goldie. If you allow this, Huck does the work with its own access: your whole Mac.",
		options: [
			{ optionId: "allow", name: "Allow", kind: "allow_once" },
			{ optionId: "allow_always", name: "Always", kind: "allow_always" },
			{ optionId: "deny", name: "Deny" },
		],
	};

	test("task-470 a request up in access is a card with its heading, why, and Allow, Always and Deny", () => {
		const html = renderToStaticMarkup(<Transcript personaId="goldie" name="Goldie" events={[upInAccess]} streaming={[]} live={false} focus={null} />);
		expect(html).toContain('data-kind="collaboration"');
		expect(html).toContain("<b>Goldie</b> wants <b>Huck</b> to do work");
		expect(html).toContain(">Huck has more access than Goldie. If you allow this, Huck does the work with its own access: your whole Mac.<");
		expect([...html.matchAll(/<button[^>]*>([^<]*)<\/button>/g)].map((match) => match[1])).toEqual(["Allow", "Always", "Deny"]);
		expect(html).not.toContain("wants to run");
		expect(html).not.toMatch(/up in reach/i);
		const settled = renderToStaticMarkup(
			<Transcript personaId="goldie" name="Goldie" events={[{ ...upInAccess, decision: "allow_always", decidedOptionName: "Always" }]} streaming={[]} live={false} focus={null} />,
		);
		expect(settled).toContain("Goldie wants Huck to do work");
		expect(settled).toContain(">Always<");
		expect(settled).not.toContain("<button");
		// The heading names both teammates: no third name is said after it.
		expect(settled).not.toContain("ask-settled-who");
	});

	test("a request to a teammate on another agent says which agent sets its access, with Allow, Always and Deny", async () => {
		const onAgent = { ...upInAccess, title: "Goldie wants Huck to do work\n\nHuck runs on Codex, which sets its own access. If you allow this, Huck does the work with that access." };
		const html = renderToStaticMarkup(<Transcript personaId="goldie" name="Goldie" events={[onAgent]} streaming={[]} live={false} focus={null} />);
		expect(html).toContain('data-kind="collaboration"');
		expect(html).toContain("<b>Goldie</b> wants <b>Huck</b> to do work");
		expect(html).toContain(">Huck runs on Codex, which sets its own access. If you allow this, Huck does the work with that access.<");
		expect([...html.matchAll(/<button[^>]*>([^<]*)<\/button>/g)].map((match) => match[1])).toEqual(["Allow", "Always", "Deny"]);
		const { askLine, openAsks } = await import("../src/components/transcript/AskCard");
		expect(askLine(openAsks([onAgent])[0]!, "Goldie")).toBe("Allow Huck to do work for Goldie?");
	});

	test("task-470 in Needs you a request up in access is one short question", async () => {
		const { askLine, openAsks } = await import("../src/components/transcript/AskCard");
		expect(askLine(openAsks([upInAccess])[0]!, "Goldie")).toBe("Allow Huck to do work for Goldie?");
		expect(openAsks([{ ...upInAccess, decision: "deny", decidedOptionName: "Deny" }])).toEqual([]);
	});

	test("Answering names the sender only until the person speaks or the turn finishes", () => {
		expect(turnCauseLine([delivery])).toBe("Answering Mack");
		expect(turnCauseLine([delivery, { kind: "user", id: "user-1", ts: 2, text: "Do this instead" }])).toBeNull();
		expect(turnCauseLine([delivery, { kind: "turn", id: "turn-1", ts: 2, stopReason: "end_turn" }])).toBeNull();
	});

	test("ask replies still open as answers, not handoffs", () => {
		const answer = { ...delivery, cause: { ...handoff, kind: "peer" as const, status: "done" as const } };
		expect(deliveryLine({ ...answer, text: "pong" }, "Ada")).toEqual({ name: "Mack", said: "pong" });
		// The answer the turn ended on, not what it said on the way there.
		const turn = "on it — let me check the changelog file and the release note first.\n\nThe 0.46 Windows fix is the **bind path fix**.";
		expect(deliveryLine({ ...answer, text: turn, cause: { ...answer.cause, answer: "The 0.46 Windows fix is the bind path fix." } }, "Ada")).toEqual({
			name: "Mack",
			said: "The 0.46 Windows fix is the bind path fix.",
		});
		expect(turnCauseLine([answer])).toBe("Answering Mack");
		expect(deliveryLine({ ...answer, cause: { ...answer.cause, status: "failed" } }, "Ada")).toEqual({
			name: "Mack",
			said: "didn't answer · Implement the fix",
		});
	});

	test("a question says who asks", () => {
		const question = {
			...delivery,
			text: "Which port?",
			cause: { kind: "question" as const, requestId: "r", personaId: "ada", name: "Ada", threadKey: "ada~mack", about: "Which port?" },
		};
		expect(deliveryLine(question, "Mack")).toEqual({ name: "Ada", said: "asks: Which port?" });
	});

	const marker: Extract<TranscriptEvent, { kind: "peer" }> = {
		kind: "peer", id: "peer-1", ts: 0, threadKey: "ada~mack", withPersonaId: "mack", withName: "Mack",
		role: "caller", exchanges: 1, status: "done",
	};

	test("a thread is said once: as its answer when one came back", () => {
		const answer = { ...delivery, text: "pong", cause: { ...handoff, kind: "peer" as const, status: "done" as const } };
		expect([...superseded([marker, answer])]).toEqual(["peer-1"]);
		expect([...superseded([{ ...marker, status: "waiting" }, answer])]).toEqual([]);
		const html = transcript([marker, answer]);
		expect(html).toContain("pong");
		expect(html).not.toContain("Talked with Mack");
		expect(peerLine(marker)).toBe("Talked with Mack");
		expect(peerLine({ ...marker, status: "waiting" })).toBe("Waiting on Mack");
		expect(peerLine({ ...marker, role: "target", exchanges: 3 })).toBe("Mack asked · 3 messages");
	});

	test("your answer to a card is on the card, not a line after it", () => {
		const html = transcript([
			{ kind: "human_action", id: "h", ts: 0, actionId: "a", reason: "Which colour?", status: "done", note: "blue" },
			{ kind: "delivery", id: "d", ts: 1, text: "blue", cause: { kind: "answer", actionId: "a", status: "done", about: "Which colour?" } },
		]);
		expect(html).toContain("blue");
		expect(html).not.toContain("Picking up your answer");
		expect(html.match(/blue/g)?.length).toBe(1);
	});

	test("a thread's link is one line that opens it, and the markers links replaced draw nothing", () => {
		const link: Extract<TranscriptEvent, { kind: "link" }> = {
			kind: "link", id: "link:side:s1", ts: 1, thread: "s1", threadKind: "side", personaId: "ada",
			title: "Fix the CI badge", state: "live", openerId: "mack", openerName: "Mack",
		};
		const html = transcript([link]);
		// One row: the title, who it is from, and Open; the sentence it always read as is its name.
		expect(html).toContain('class="link-row-title">Fix the CI badge<');
		expect(html).toContain("· From Mack");
		expect(html).toContain("Open ›");
		expect(html).toContain('aria-label="From Mack · Fix the CI badge. Open it"');
		const old = { kind: "side", id: "side:s1", ts: 1, sideId: "s1", personaId: "ada", title: "Old marker", status: "live" } as TranscriptEvent;
		expect(transcript([old])).not.toContain("Old marker");
	});
});

describe("the main conversation of a teammate handed work", () => {
	const continued: TranscriptEvent = {
		kind: "link", id: "link:side:s1", ts: 1, thread: "s1", threadKind: "side", personaId: "ada",
		title: "Fix the CI badge", state: "live", openerId: "mack", openerName: "Mack",
	};
	const drawn = (workingSides: string[]) =>
		renderToStaticMarkup(
			<Transcript personaId="ada" name="Ada" events={[continued]} streaming={[]} live={false} focus={null} onOpenThreads={() => {}} workingSides={workingSides} />,
		);

	test("says it is working on a handoff only while the roster says its thread runs a turn, not because Continue opened it", () => {
		expect(drawn([])).not.toContain("Working on");
		expect(drawn(["s1"])).toContain("Working on a handoff from Mack");
	});
});
