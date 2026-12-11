import { expect, test } from "bun:test";
import { agentMark, harnessMark, modelMark, providerMark } from "../src/ui/Mark";

test("each agent wears its maker's mark, Muse Code Meta's under either of its ids", () => {
	expect(harnessMark("claude-acp")).toBe("anthropic");
	expect(harnessMark("codex-acp")).toBe("openai");
	expect(harnessMark("grok-build")).toBe("xai");
	expect(harnessMark("cursor")).toBe("xai");
	expect(harnessMark("muse-acp")).toBe("meta");
	expect(harnessMark("muse-code")).toBe("meta");
	expect(harnessMark("amp")).toBeNull();
	expect(agentMark("muse-acp", "")).toBe("meta");
});

test("a Muse model and a Meta provider read as Meta's", () => {
	expect(modelMark("meta/muse-spark")).toBe("meta");
	expect(modelMark("muse-spark-1")).toBe("meta");
	expect(providerMark("Meta")).toBe("meta");
	expect(providerMark("Muse Code")).toBe("meta");
	// Mistral's models are not Muse's: the family names stay apart.
	expect(modelMark("mistral/mistral-medium-3")).toBe("mistral");
});
