import { describe, expect, test } from "bun:test";
import type { CapabilityJob, CapabilityOptions } from "../src/generated/contract";
import { budgetsPatch, limitText } from "../src/budgets";
import {
	callFront,
	AUTOMATIC,
	carriedEffort,
	choicesFor,
	currentVoiceId,
	effortChoices,
	effortsOf,
	currentId,
	listenForOf,
	listenForPatch,
	acknowledgeOf,
	acknowledgePatch,
	parseCap,
	parseWords,
	pickId,
	speechChoices,
	speechLine,
	splitPickId,
	splitVoiceId,
	tagsFor,
	transcriptionLine,
	usd,
	voiceLabel,
	voicePatch,
	whereTag,
} from "../src/useFor";

const images: CapabilityJob = {
	automatic: { providerId: "openrouter", providerName: "OpenRouter", modelId: "openai/gpt-image-2.5-flare" },
	options: [
		{ providerId: "openrouter", providerName: "OpenRouter", models: [{ id: "openai/gpt-image-2.5-flare" }, { id: "google/gemini-3.1-flash-image" }] },
		{ providerId: "openai", providerName: "OpenAI", models: [{ id: "gpt-image-2.5-flare" }] },
	],
};

describe("a Use for picker", () => {
	test("starts with Automatic, named for what it comes to now", () => {
		const choices = choicesFor(images);
		expect(choices[0]).toEqual({ id: AUTOMATIC, name: "Automatic · OpenRouter · gpt-image-2.5-flare" });
		expect(choices.slice(1).map((one) => [one.group, one.name])).toEqual([
			["OpenRouter", "gpt-image-2.5-flare"],
			["OpenRouter", "gemini-3.1-flash-image"],
			["OpenAI", "gpt-image-2.5-flare"],
		]);
	});

	test("is just Automatic when nothing resolves", () => {
		expect(choicesFor({ options: [] })).toEqual([{ id: AUTOMATIC, name: "Automatic" }]);
	});

	test("offers ChatGPT subscription images without selecting them automatically", () => {
		const subscription = { providerId: "openai-codex", providerName: "Codex (ChatGPT subscription)", models: [{ id: "gpt-image-2" }] };
		const job: CapabilityJob = { options: [subscription] };
		expect(choicesFor(job)).toEqual([
			{ id: AUTOMATIC, name: "Automatic" },
			{ id: "openai-codex|gpt-image-2", name: "gpt-image-2", group: "Codex (ChatGPT subscription)" },
		]);
		expect(currentId(job)).toBe(AUTOMATIC);
		expect(currentId({ ...job, selected: { providerId: subscription.providerId, providerName: subscription.providerName } })).toBe("openai-codex|gpt-image-2");
		expect(splitPickId("openai-codex|gpt-image-2")).toEqual({ providerId: "openai-codex", modelId: "gpt-image-2" });
	});

	test("keeps a choice whose provider was disconnected, under its own heading", () => {
		const job = { ...images, selected: { providerId: "google", providerName: "google", modelId: "gemini-3-pro-image" } };
		const gone = choicesFor(job).at(-1);
		expect(gone).toEqual({ id: pickId("google", "gemini-3-pro-image"), name: "google · gemini-3-pro-image", group: "Not connected" });
		expect(currentId(job)).toBe(gone!.id);
	});

	test("reads a provider named alone as its first model", () => {
		expect(currentId({ ...images, selected: { providerId: "openai", providerName: "OpenAI" } })).toBe(pickId("openai", "gpt-image-2.5-flare"));
		expect(currentId(images)).toBe(AUTOMATIC);
	});

	test("round-trips an id whose model has slashes", () => {
		expect(splitPickId(pickId("openrouter", "x-ai/grok-imagine-image-2.0"))).toEqual({ providerId: "openrouter", modelId: "x-ai/grok-imagine-image-2.0" });
	});
});

describe("the Speech row", () => {
	const tts: CapabilityJob = {
		automatic: { providerId: "openai", providerName: "OpenAI", modelId: "gpt-4o-mini-tts", voice: "marin" },
		options: [{ providerId: "openai", providerName: "OpenAI", cost: "$0.03 per 1,000 characters", models: [{ id: "gpt-4o-mini-tts", voices: ["marin", "cedar"] }] }],
	};

	test("offers every speaking model's voices under the provider, each named with its model", () => {
		const choices = speechChoices(tts);
		expect(choices.map((one) => [one.group, one.name])).toEqual([
			[undefined, "Automatic"],
			["OpenAI", "gpt-4o-mini-tts · Marin"],
			["OpenAI", "gpt-4o-mini-tts · Cedar"],
		]);
		expect(splitVoiceId(choices[2]!.id)).toEqual({ providerId: "openai", modelId: "gpt-4o-mini-tts", voiceId: "cedar" });
		expect(speechLine(tts)).toBe("gpt-4o-mini-tts through OpenAI · $0.03 per 1,000 characters");
		expect(speechLine({ options: [] })).toBe("");
		expect(whereTag(tts, "this Mac")).toBeUndefined();
	});

	test("reads Phonon through Ollama as free on this machine, its own voice as the model's name", () => {
		const ollama: CapabilityJob = {
			selected: { providerId: "ollama", providerName: "Ollama", modelId: "phonon:latest", voice: "Zoey" },
			options: [{ providerId: "ollama", providerName: "Ollama", onDevice: true, cost: "free", models: [{ id: "phonon:latest", label: "phonon", voices: ["default", "Alfie", "Zoey"] }] }],
		};
		const choices = speechChoices(ollama);
		expect(choices.map((one) => one.name)).toEqual(["Automatic", "Phonon", "Phonon · Alfie", "Phonon · Zoey"]);
		expect(choices.find((one) => one.id === currentVoiceId(ollama))?.name).toBe("Phonon · Zoey");
		expect(speechLine(ollama)).toBe("Phonon through Ollama · free");
		expect(voiceLabel("default", "phonon")).toBe("Phonon");
		expect(voiceLabel("default")).toBe("Default");
		expect(voiceLabel("eve", "grok")).toBe("Eve");
	});

	test("reads the desk's own voice by its model alone, free on this machine", () => {
		const desk: CapabilityJob = {
			selected: { providerId: "local", providerName: "On the desk", modelId: "phonon-31m-en", voice: "Edwin" },
			options: [{ providerId: "local", providerName: "On the desk", onDevice: true, cost: "free", models: [{ id: "phonon-31m-en", label: "Phonon", voices: ["Hadley", "Edwin"] }] }],
		};
		const choices = speechChoices(desk);
		expect(choices.map((one) => one.name)).toEqual(["Automatic", "Phonon · Hadley", "Phonon · Edwin"]);
		expect(choices[1]?.group).toBe("On the desk");
		expect(choices.find((one) => one.id === currentVoiceId(desk))?.name).toBe("Phonon · Edwin");
		expect(speechLine(desk)).toBe("Phonon · free");
		expect(whereTag(desk, "this Mac")).toBe("on this Mac");
	});
});

describe("the Transcription row", () => {
	const stt: CapabilityJob = {
		automatic: { providerId: "local", providerName: "On the desk", modelId: "parakeet-tdt-0.6b-v3" },
		options: [
			{ providerId: "local", providerName: "On the desk", onDevice: true, cost: "free", models: [{ id: "parakeet-tdt-0.6b-v3", label: "Parakeet TDT 0.6B" }] },
			{ providerId: "groq", providerName: "Groq", cost: "$0.001 a minute", models: [{ id: "whisper-large-v3-turbo" }] },
		],
	};

	test("names the desk's own model by its family and a provider by its name, with the price", () => {
		expect(transcriptionLine(stt)).toBe("Parakeet · free");
		expect(transcriptionLine({ ...stt, selected: { providerId: "groq", providerName: "Groq" } })).toBe("Groq · $0.001 a minute");
	});

	test("tags a model on the desk's machine with the name the desk gives it, Mac or not", () => {
		expect(whereTag(stt, "this Mac")).toBe("on this Mac");
		expect(whereTag(stt, "this computer")).toBe("on this computer");
		// A desk too old to name its machine says no place rather than "the desk".
		expect(whereTag(stt, undefined)).toBeUndefined();
		expect(whereTag({ ...stt, selected: { providerId: "groq", providerName: "Groq" } }, "this Mac")).toBeUndefined();
	});
});

describe("a write to settings.voice", () => {
	test("changes one job and keeps the caps, the fallback and the other jobs", () => {
		const current = { dayUsd: 5, fallbackTts: { provider: "google" }, stt: { provider: "groq" } };
		expect(voicePatch(current, "tts", { provider: "openai", model: "gpt-4o-mini-tts", voice: "cedar" })).toEqual({
			dayUsd: 5,
			fallbackTts: { provider: "google" },
			stt: { provider: "groq" },
			tts: { provider: "openai", model: "gpt-4o-mini-tts", voice: "cedar" },
		});
	});

	test("Automatic removes the key, and an empty voice setting is cleared", () => {
		expect(voicePatch({ stt: { provider: "groq" }, dayUsd: 5 }, "stt", null)).toEqual({ dayUsd: 5 });
		expect(voicePatch({ stt: { provider: "groq" } }, "stt", null)).toBeNull();
		expect(voicePatch(undefined, "dispatcher", null)).toBeNull();
	});
});

describe("budgets", () => {
	test("never shows a real spend as nothing", () => {
		expect(usd(0.002)).toBe("<$0.01");
		expect(usd(0)).toBe("$0.00");
		expect(usd(1.5)).toBe("$1.50");
	});

	test("reads a cap as a non-negative dollar amount", () => {
		expect(parseCap("$1.5")).toBe(1.5);
		expect(parseCap("0")).toBe(0);
		expect(parseCap("-1")).toBeNull();
		expect(parseCap("abc")).toBeNull();
		expect(parseCap("")).toBeNull();
	});
});

describe("a connection's tags", () => {
	const job = (...ids: string[]): CapabilityJob => ({ options: ids.map((providerId) => ({ providerId, providerName: providerId, models: [] })) });
	const options: CapabilityOptions = {
		images: job("openai"),
		stt: job("openai", "groq"),
		tts: job("openai"),
		dispatcher: job("openai", "anthropic"),
		spending: { budgets: [] },
	};

	test("name what the provider can be used for", () => {
		expect(tagsFor(options, "openai")).toEqual(["Chat", "Images", "Voice"]);
		expect(tagsFor(options, "groq")).toEqual(["Voice"]);
		expect(tagsFor(options, "anthropic")).toEqual(["Chat"]);
		expect(tagsFor(options, "mistral")).toEqual([]);
		// The ChatGPT sign-in runs GPT-Live, though no speech job lists it.
		expect(tagsFor(options, "openai-codex")).toEqual([]);
		const live = [{ front: "gpt-live", credential: "openai-codex", modelId: "gpt-live-1-codex", name: "GPT-Live", providerName: "ChatGPT", voices: ["cove"] }];
		expect(tagsFor({ ...options, live }, "openai-codex")).toEqual(["Voice"]);
	});

	test("the add list says what a provider does, or how it connects on an older desk", async () => {
		const { jobsOf } = await import("../src/components/ConnectProvider");
		const provider = { id: "xai", name: "xAI", credentialKinds: ["api_key" as const, "oauth" as const], modelDiscovery: true };
		expect(jobsOf({ ...provider, does: ["chat", "images", "voice"] })).toBe("Chat · Images · Voice");
		expect(jobsOf({ ...provider, does: ["chat"] })).toBe("Chat");
		expect(jobsOf(provider)).toBeUndefined();
	});

	test("count a sign-in's own speech toward that provider's connection", () => {
		const signedIn: CapabilityOptions = {
			...options,
			dispatcher: { options: [{ providerId: "xai", providerName: "xAI", models: [{ id: "grok-4.3" }] }] },
			images: { options: [{ providerId: "xai", providerName: "xAI", models: [{ id: "grok-imagine-image" }] }] },
			stt: { options: [{ providerId: "xai-subscription", providerName: "Grok subscription", models: [{ id: "grok-stt" }] }] },
			tts: { options: [{ providerId: "xai-subscription", providerName: "Grok subscription", models: [{ id: "grok-voice-tts-1.0" }] }] },
		};
		expect(tagsFor(signedIn, "xai")).toEqual(["Chat", "Images", "Voice"]);
	});
});

describe("the call assistant's thinking", () => {
	const dispatcher: CapabilityJob = {
		automatic: { providerId: "groq", providerName: "Groq", modelId: "llama-3.3-70b" },
		selected: { providerId: "anthropic", providerName: "Anthropic", modelId: "claude-sonnet-4-6", effort: "low" },
		options: [
			{ providerId: "groq", providerName: "Groq", models: [{ id: "llama-3.3-70b" }] },
			{
				providerId: "anthropic",
				providerName: "Anthropic",
				models: [
					{ id: "claude-sonnet-4-6", efforts: ["low", "medium", "high", "max"] },
					{ id: "claude-opus-5-5", efforts: ["low", "medium", "high", "xhigh", "max"] },
					{ id: "claude-haiku-4-5" },
				],
			},
		],
	};

	test("offers the picked model's levels after its own", () => {
		expect(effortChoices(dispatcher).map((one) => one.name)).toEqual(["Default thinking", "Low thinking", "Medium thinking", "High thinking", "Max thinking"]);
	});

	test("has no levels on Automatic or on a model that takes none", () => {
		const { selected: _, ...automatic } = dispatcher;
		expect(effortsOf(automatic)).toEqual([]);
		expect(effortsOf({ ...dispatcher, selected: { providerId: "groq", providerName: "Groq", modelId: "llama-3.3-70b" } })).toEqual([]);
	});

	test("carries the level to a model that lists it and drops it otherwise", () => {
		expect(carriedEffort(dispatcher, "anthropic", "claude-opus-5-5")).toBe("low");
		expect(carriedEffort(dispatcher, "anthropic", "claude-haiku-4-5")).toBeUndefined();
		expect(carriedEffort(dispatcher, "groq", "llama-3.3-70b")).toBeUndefined();
	});
});

describe("the three budgets", () => {
	const budget = (kind: "chat" | "voice" | "images", dayUsd: number | null, monthUsd: number | null) => ({
		kind,
		dayUsd,
		monthUsd,
		spentDayUsd: 0,
		spentMonthUsd: 0,
		lines: [],
	});
	const spending = { budgets: [budget("chat", null, null), budget("voice", 10, 20), budget("images", 0, null)] };

	test("a budget with nothing set says it has no limit, and a limit of 0 says it is off", () => {
		expect(limitText(budget("chat", null, null))).toBe("No limit");
		expect(limitText(budget("voice", 10, 20))).toBe("$10/day, $20/month");
		expect(limitText(budget("chat", 2.5, null))).toBe("$2.50/day");
		expect(limitText(budget("images", 0, null))).toBe("Off");
		expect(limitText(budget("images", 5, 0))).toBe("Off");
	});

	test("changing one budget writes all three, keeping the others as they were", () => {
		expect(budgetsPatch(spending, "chat", { dayUsd: 5, monthUsd: null })).toEqual({
			chat: { dayUsd: 5, monthUsd: null },
			voice: { dayUsd: 10, monthUsd: 20 },
			images: { dayUsd: 0, monthUsd: null },
		});
	});
});

describe("the words the desk listens for", () => {
	test("are what was typed, split at commas and new lines, each once", () => {
		expect(parseWords(" Ophelia, Groq,,\nKubernetes , groq ")).toEqual(["Ophelia", "Groq", "Kubernetes"]);
		expect(parseWords("  ")).toEqual([]);
	});

	test("are written into the voice setting beside its picks, and none takes the key away", () => {
		const voice = { stt: { provider: "local", model: "parakeet-tdt-110m-en" }, dayUsd: 2 };
		expect(listenForPatch(voice, ["Ophelia"])).toEqual({ ...voice, listenFor: ["Ophelia"] });
		expect(listenForPatch({ ...voice, listenFor: ["Ophelia"] }, [])).toEqual(voice);
		expect(listenForPatch({ listenFor: ["Ophelia"] }, [])).toBeNull();
		expect(listenForPatch(undefined, ["Groq"])).toEqual({ listenFor: ["Groq"] });
	});

	test("are read leniently from what the room holds", () => {
		expect(listenForOf({ listenFor: ["Ophelia", 7, "Groq"] })).toEqual(["Ophelia", "Groq"]);
		expect(listenForOf({ listenFor: "Ophelia" })).toEqual([]);
		expect(listenForOf(undefined)).toEqual([]);
	});
});

describe("acknowledging while the teammate thinks", () => {
	test("is on while it was never set, and off only when the setting says false", () => {
		expect(acknowledgeOf({})).toBe(true);
		expect(acknowledgeOf(undefined)).toBe(true);
		expect(acknowledgeOf(null)).toBe(true);
		expect(acknowledgeOf({ acknowledge: true })).toBe(true);
		expect(acknowledgeOf({ acknowledge: "false" })).toBe(true);
		expect(acknowledgeOf({ acknowledge: false })).toBe(false);
	});

	test("is written beside the voice picks, and off is kept as false rather than taking the key away", () => {
		const voice = { tts: { provider: "ollama", model: "phonon", voice: "Zoey" } };
		expect(acknowledgePatch(voice, true)).toEqual({ ...voice, acknowledge: true });
		expect(acknowledgePatch({ ...voice, acknowledge: true }, false)).toEqual({ ...voice, acknowledge: false });
		expect(acknowledgePatch(undefined, false)).toEqual({ acknowledge: false });
		expect(acknowledgeOf(acknowledgePatch(undefined, false))).toBe(false);
	});
});

describe("the call model as this desk runs it", () => {
	const grok = { front: "grok", credential: "xai", name: "Grok Voice", providerName: "xAI", voices: ["ara"] } as const;
	test("with no live voice provider and nothing chosen, calls are Turn by turn: no Grok Voice that cannot answer", () => {
		expect(callFront(null, []).provider).toBe("turn-by-turn");
		expect(callFront({ dispatcher: { provider: "ollama" } }, []).provider).toBe("turn-by-turn");
	});
	test("with Grok Voice connected and nothing chosen, Grok Voice fronts calls, as the desk does", () => {
		expect(callFront(null, [grok as never]).provider).toBe("grok");
	});
	test("a model the owner chose stays chosen, connected or not", () => {
		expect(callFront({ front: { provider: "grok" } }, []).provider).toBe("grok");
		expect(callFront({ front: { provider: "turn-by-turn" } }, [grok as never]).provider).toBe("turn-by-turn");
	});
});
