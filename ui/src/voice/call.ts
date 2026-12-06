import { useEffect, useState, useSyncExternalStore } from "react";
import { activeDeskId, allDesks, watchDesks, wireFor } from "../desks";
import { type Target, wire } from "../wire";
import type { FileChunk, VoiceEndReason, VoiceEvent, VoiceFront, VoicePlayed } from "../generated/contract";
import { type CallAudio, webAudio } from "./audio";
import { microphoneTrouble } from "./microphone";
import { AUDIO_SILENCE_MS, SILENCE_MS, TurnDetector, levelFromDb, silenceAfter } from "./turn";
import {
	type DeviceTranscription,
	type TranscriptionEvent,
	UNHEARD,
	WordlessVoice,
	deviceTranscription,
	hearsOnThisMac,
	rawEquivalentDb,
} from "./transcription";
import { hearOnThisMac, interruptBySpeaking, subscribeHearing } from "./hearing";
import { type BargeDecision, BargeIn, personWords, scriptOf } from "./bargeIn";
import { voiceNote } from "./note";
import { hearsWithDeskModel } from "./desk";
import { WAV_RATE, downsample, encodeWav, rms, toBase64 } from "./wav";
import { PcmResampler, PcmTurn } from "./stream";
import { LIVE, type Link, type LinkEvent, move } from "./link";
import { useModelsRevision, useRawSetting } from "../room";

/**
 * A call belongs to its chosen desk and optional teammate. It lives outside
 * React so switching conversations or desks does not retarget the call.
 */

export type CallPhase =
	| "connecting"
	| "reconnecting"
	| "listening"
	| "hearing"
	| "thinking"
	| "speaking"
	| "held"
	| "ended";

export type CallLine =
	| { kind: "you"; id: string; text: string }
	| { kind: "desk"; id: string; text: string; from?: string };

type CallCard = { personaId: string; requestId: string; kind: string };

export type EndReason = VoiceEndReason;

export type CallSnapshot = {
	phase: CallPhase;
	lines: CallLine[];
	cards: CallCard[];
	/** Talk time: `base` ms banked, plus the time since `since` while the line is live and not on hold. */
	clock: { base: number; since: number | null };
	/** Why it ended, once it has. */
	ended?: EndReason;
	/** One sentence for a person, when something went wrong. */
	trouble?: string | undefined;
	/** This Mac heard no words and the desk would hear the call with its own model, free: worth offering. */
	deskModel?: boolean;
	/** A live call failed: offer the person a Turn by turn call instead, which only they choose. */
	turnByTurnOffered?: boolean;
};

/** What the desk sends on `{call: id}`: the generated `VoiceEvent`. */
export type CallEvent = VoiceEvent;

export type Reach = "open" | "closed" | "gone";

/** The two things a call needs from a desk; the wire in the window, a fake in tests. */
export type CallTransport = {
	command(cmd: string, params: Record<string, unknown>): Promise<unknown>;
	subscribe(target: unknown, handlers: { snapshot(items: unknown[]): void; event(item: unknown): void }): () => void;
	/**
	 * Whether the desk can be reached: `closed` is out of reach for now,
	 * `gone` is removed or no longer pairs with this computer. A call
	 * without it cannot tell.
	 */
	onConnection?(watcher: (state: Reach) => void): () => void;
};

const wireTransport: CallTransport = {
	command: (cmd, params) => (wire.command as (c: string, p: unknown) => Promise<unknown>)(cmd, params),
	subscribe: (target, handlers) => wire.subscribe(target as Target, handlers),
};

/**
 * A call belongs to the desk it was placed on: moving to another desk in
 * the window leaves it talking to the first, and hanging up reaches it.
 */
function deskTransport(deskId: string | null): CallTransport {
	if (deskId === null) return wireTransport;
	const one = wireFor(deskId);
	return {
		command: (cmd, params) => (one.command as (c: string, p: unknown) => Promise<unknown>)(cmd, params),
		subscribe: (target, handlers) => one.subscribe(target as Target, handlers),
		// A server desk is reached through the shell's bridge, whose socket
		// stays open while the server is down: its own state says more.
		onConnection: (watcher) => {
			let socket = "connecting";
			const report = () => {
				const desk = allDesks().find((candidate) => candidate.id === deskId);
				if (desk === undefined || desk.state === "revoked") return watcher("gone");
				const deskUp = desk.kind !== "remote" || desk.state === undefined || desk.state === "open";
				watcher(socket === "open" && deskUp ? "open" : "closed");
			};
			const unwire = one.onConnection((state) => {
				socket = state;
				report();
			});
			const undesk = watchDesks(report);
			return () => {
				unwire();
				undesk();
			};
		},
	};
}

const ENDED_WORDS: Record<EndReason, string | undefined> = {
	client: undefined,
	goodbye: undefined,
	idle: "The call ended after ten quiet minutes.",
	budget: "Today's voice budget is spent. Carry on by text.",
	replaced: "The call moved to another device.",
	error: "The desk dropped the call.",
};

const LOST = "Lost the connection to the desk.";


const NO_TRANSCRIPTION = "Speech recognition on this Mac could not start. Check speech access in your system settings, then call again.";

/** How much audio before the detector is sure it heard speech is kept, so a word's first sound is not clipped. */
const PREROLL_MS = 400;

/** Recognized words corroborate a short answer such as "yes", so a text call's onset can be shorter than a clip's. */
const TEXT_MIN_SPEECH_MS = 100;

/** Words recognized this long before the speaker's onset were the room's, not theirs. */
const TEXT_ONSET_PREROLL_MS = 500;

/** A voice front hears 16 kHz PCM, sent in 40 ms frames as it is spoken. */
const FRONT_FRAME_SAMPLES = WAV_RATE / 25;

const FRONT_GONE = "The realtime voice disconnected and could not reconnect.";

type Names = (personaId: string) => string | undefined;

export type CallTarget = { thread?: import("../generated/contract").ThreadId; personaId: string; name: string; avatarHash?: string | undefined };
export type CallOptions = {
	deskId?: string | null;
	target?: CallTarget | undefined;
	turnByTurn?: boolean;
	/** Where the call's `[voice]` lines go; the app's log in the window (note.ts). */
	note?: (line: string) => void;
	/** Whether talking over the teammate interrupts it; Settings › Voice in the window (hearing.ts). */
	interruptBySpeaking?: () => boolean;
};

/** Remove only a stable recognized prefix known to predate the speaker's onset. */
function afterRecognizedPrefix(text: string, prefix: string): string {
	if (prefix === "") return text.trim();
	const words = text.trim().split(/\s+/);
	const before = prefix.trim().split(/\s+/);
	const spoken = (word: string) => word.toLowerCase().replace(/[\p{P}\p{S}]/gu, "");
	if (before.some((word, index) => spoken(word) !== spoken(words[index] ?? ""))) return text.trim();
	return words.slice(before.length).join(" ");
}

/**
 * How loud the reply draws, 0..1, from the RMS of what is playing: the
 * phone's curve for the reply's audio, so the desk's mouth opens as far on
 * both. It is gentler than the curve for your voice, which would hold the
 * mouth wide open through a whole sentence.
 */
function speechLevel(rms: number): number {
	return Math.min(1, (rms * 5) ** 0.65);
}

/** Whether the desk can put a voice front on a call: it says so in `voice.status`. */
function offersFront(status: unknown): boolean {
	const selection = (status as { liveSelected?: boolean } | null)?.liveSelected;
	if (selection !== undefined) return selection;
	const capabilities = (status as { capabilities?: unknown } | null)?.capabilities;
	return Array.isArray(capabilities) && capabilities.includes("voiceFront");
}

export function supportsDirectCalls(status: unknown): boolean {
	if (typeof status !== "object" || status === null) return false;
	const value = status as { capabilities?: unknown; directAvailable?: unknown; available?: unknown; liveSelected?: boolean };
	return Array.isArray(value.capabilities) && value.capabilities.includes("voiceDirectCalls") &&
		(value.liveSelected === true || (value.directAvailable ?? value.available) === true);
}

export class Call {
	readonly id = crypto.randomUUID();
	private snapshot: CallSnapshot = { phase: "connecting", lines: [], cards: [], clock: { base: 0, since: null } };
	private readonly listeners = new Set<() => void>();
	private readonly levels = new Set<(level: number) => void>();
	private readonly audio: CallAudio;

	private detector: TurnDetector;
	private frames: Float32Array[] = [];
	private rate = 48_000;
	private heard = false;
	private seq = 0;
	private pcm = false;
	private input: PcmTurn | null = null;
	private endpoint: { at: number; seq: number; clipAt?: number } | null = null;
	/**
	 * A progressive output line can temporarily drain before its final chunk
	 * arrives; a direct call's teammate says when it has nothing more in
	 * flight (a thinking that listens), which closes its lines early.
	 */
	private readonly outputLines = new Set<string>();
	private holdGeneration = 0;
	private unsubscribe: (() => void) | null = null;
	private unwatch: (() => void) | null = null;
	/** Whether the desk has made the call; before it, there is nothing to hang up there. */
	private started = false;
	/** Where the call stands with the desk: held, reconnecting, closing, or live. Moved only by `go`. */
	private link: Link = LIVE;
	private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
	/** The desk's own word on where the call stands. */
	private desk: "listening" | "thinking" | "speaking" | "held" = "listening";
	/**
	 * The desk thinks only because the teammate's turn is still working, and
	 * takes what the person says, as that turn's next one: the call listens
	 * while it thinks, unless speech is playing. A `speaking` that follows
	 * keeps it, so the call listens until the teammate's sound arrives, and
	 * what arrives while the person talks waits for them (`deferred`).
	 */
	private deskListens = false;
	/**
	 * What the desk began to say while the person was talking: it waits until
	 * they finish, and goes if they said something (they cut in, and the desk
	 * stops it too) or plays if it was only noise.
	 */
	private deferred: { id: string; index: number; mimeType: string; data: string }[] = [];
	/** An utterance is on its way and the desk has not answered with a state yet. */
	private awaiting = false;
	private get held(): boolean {
		return this.link.kind === "held" || (this.link.kind === "reconnecting" && this.link.held);
	}
	private get closing(): EndReason | null {
		return this.link.kind === "closing" ? this.link.reason : null;
	}
	private get frontMuted(): boolean {
		return this.link.kind === "live" && this.link.muted;
	}

	/** The one place the link moves; the socket timer follows it, so a link that is no longer down never leaves the timer running. */
	private go(event: LinkEvent): void {
		this.link = move(this.link, event);
		if (this.reconnectTimer !== null && !(this.link.kind === "reconnecting" && this.link.socket)) {
			clearTimeout(this.reconnectTimer);
			this.reconnectTimer = null;
		}
	}
	/** Sentences from a turn that was cut in on: their late clips are not played. */
	private readonly muted = new Set<string>();
	private readonly seen = new Set<string>();
	private readonly clipIndices = new Map<string, number>();
	private pendingFrom: string | undefined;
	private level = 0;
	private shown = 0;
	private raf = 0;

	/**
	 * A text call: this Mac recognizes the speech and the desk gets finished
	 * words (`voice.text`). The engine has the microphone, one utterance per
	 * session, and only while the call listens, so it never hears the desk.
	 */
	private textInput = false;
	/** Which session's events count; bumped whenever one is let go. */
	private textSession = 0;
	/** A session is open and its words are the live line. */
	private recognizing = false;
	/** Words from earlier sessions of this turn, when the engine ended one on its own. */
	private textPrefix = "";
	/** The open session's words so far: each event is the whole of them. */
	private textPart = "";
	/** The language this Mac recognizes in, which decides whether a finished-looking draft may end the turn sooner. */
	private textLocale = "";
	/** The session's words from before the speaker's onset, which are the room's. */
	private textIgnored = "";
	private textSnapshots: { text: string; at: number }[] = [];
	private readonly wordless = new WordlessVoice();
	/** The connect chime is not the speaker. */
	private quietUntil = 0;
	/** Which of this Mac's engines hears: only the analyzer is heard over a reply (bargeIn.ts). */
	private textEngine = "";
	/**
	 * Talking over the teammate interrupts it: the setting is on, this Mac's
	 * analyzer hears the call and voice processing cancels the echo. It goes
	 * off for the rest of the call once that is shown not to hold.
	 */
	private overhearing = false;
	/** Listening while a reply plays, for the person talking over it. */
	private barge: BargeIn | null = null;
	/** The person cut the reply off by talking: their words follow these, which were the reply's. */
	private cutFrom: { before: string; script: string[] } | null = null;
	/** The lines played since the call last listened: only their echo can be in the microphone now. */
	private readonly playedLines = new Set<string>();

	/**
	 * A front call: a realtime model on the desk hears and speaks, so the
	 * microphone streams all the time and its speech plays as it comes.
	 * Null is a Turn by turn call; a failed live call ends.
	 */
	private front: VoiceFront | null = null;
	private liveRequested = false;
	private frontSeq = 0;
	private frontResampler: PcmResampler | null = null;
	private frontSamples: number[] = [];

	/**
	 * The desk ends this call's turns (`endpoint` on `voice.call_start`): the
	 * window sends what it hears, the microphone (`voice.listen`) or this
	 * Mac's words and meter (`voice.partial`), and the desk says where each
	 * turn starts and commits. An older desk leaves it false, and the window
	 * ends turns itself as before.
	 */
	private deskEnds = false;
	private listenIndex = 0;
	private listenResampler: PcmResampler | null = null;
	private listenSamples: number[] = [];
	/** The voice as last reported to the desk, and when it last changed. */
	private reportedVoice = false;
	private voiceChangedAt = 0;

	constructor(
		private readonly transport: CallTransport = wireTransport,
		private readonly names: Names = () => undefined,
		audio?: CallAudio,
		private readonly now: () => number = () => performance.now(),
		private readonly options: CallOptions = {},
		private readonly transcription: DeviceTranscription | undefined = deviceTranscription(),
	) {
		this.audio = audio ?? webAudio({ onIdle: () => this.settle(), onLost: () => void this.micLost(), onStarted: () => this.audible() });
		this.detector = new TurnDetector(this.now());
	}

	// ------------------------------------------------------------- reading

	get current(): CallSnapshot {
		return this.snapshot;
	}

	get target(): CallTarget | undefined { return this.options.target; }
	get deskId(): string | null | undefined { return this.options.deskId; }
	nameOf(personaId: string): string | undefined { return this.names(personaId); }
	readonly readAvatar = (personaId: string, hash: string, offset: number): Promise<FileChunk> =>
		this.transport.command("avatar.read", { personaId, hash, offset }) as Promise<FileChunk>;
	redial(turnByTurn = false): Call {
		const target = this.target === undefined ? undefined : {
			...this.target,
			...(this.started && this.snapshot.turnByTurnOffered ? { thread: this.target.thread ?? { kind: "call" as const, key: this.id } } : {}),
		};
		return new Call(this.transport, this.names, undefined, undefined, { ...this.options, target, turnByTurn }, this.transcription);
	}

	watch(listener: () => void): () => void {
		this.listeners.add(listener);
		return () => this.listeners.delete(listener);
	}

	/** The loudness to draw, 0..1, about sixty times a second: yours while you talk, the desk's while it does. */
	watchLevel(listener: (level: number) => void): () => void {
		this.levels.add(listener);
		return () => this.levels.delete(listener);
	}

	// ------------------------------------------------------------- acting

	/** From a press: the webview only lets audio start on a gesture. */
	async start(): Promise<void> {
		try {
			await this.audio.open((block, rate) => this.hear(block, rate));
		} catch (error) {
			this.fail(microphoneTrouble(error));
			return;
		}
		if (this.ended) return;
		try {
			let status: unknown = null;
			// Where this Mac can hear the words, the desk is asked about a text call: it then needs
			// a voice, not a transcription provider of its own.
			const asked =
				this.transcription !== undefined && hearOnThisMac() && (await this.transcription.capability()).available ? { inputMode: "text" as const } : {};
			if (this.ended) return;
			if (this.target !== undefined) status = await this.transport.command("voice.status", asked);
			// A desk call asks to learn whether the desk fronts calls or takes text; not knowing keeps it on audio.
			else status = await this.transport.command("voice.status", asked);
			if (this.ended) return;
			if (this.target !== undefined && !this.options.turnByTurn && !supportsDirectCalls(status)) throw new Error(
				(status as { unavailable?: string } | null)?.unavailable ?? "This desk needs an update before it can call a teammate directly.",
			);
			// A front hears the call itself, so this Mac's recognition is not asked for.
			const live = !this.options.turnByTurn && offersFront(status);
			this.liveRequested = live;
			if (live) this.front = { inputRate: WAV_RATE, outputRate: 0 };
			this.textInput = live ? false : await this.transcribes(status);
			if (this.ended) return;
		} catch (error) {
			this.fail(error instanceof Error ? error.message : String(error));
			return;
		}
		this.overhearing = this.textInput && this.front === null && (this.options.interruptBySpeaking ?? interruptBySpeaking)();
		if (this.overhearing && this.textEngine !== "apple-analyzer") {
			this.overhearing = false;
			this.note("interrupt by speaking: off, this Mac's older recognizer does not hear the echo-cancelled channel alone");
		} else if (this.overhearing) this.note("interrupt by speaking: on");
		if (this.textInput) this.detector = new TurnDetector(this.now(), TEXT_MIN_SPEECH_MS, SILENCE_MS);
		else {
			if (this.front === null) this.detector = new TurnDetector(this.now(), undefined, AUDIO_SILENCE_MS);
			try {
				await this.audio.openMic();
			} catch (error) {
				this.fail(microphoneTrouble(error));
				return;
			}
			if (this.ended) return;
		}
		// The call exists once the desk has answered call_start; only then can it be watched.
		try {
			const response = await this.transport.command("voice.call_start", {
				callId: this.id,
				streamAudio: true,
				...(this.target !== undefined ? { personaId: this.target.personaId, ...(this.target.thread !== undefined ? { thread: this.target.thread } : {}) } : {}),
				...(this.textInput ? { inputMode: "text" } : {}),
				...(this.front !== null ? { mode: "front", inputRate: WAV_RATE } : this.options.turnByTurn ? { mode: "pipeline" } : {}),
				// The language the person speaks: only English words are judged finished early.
				...(this.front === null ? { endpoint: true, ...this.spokenLocale() } : {}),
			}) as { input?: string[]; personaId?: string; front?: VoiceFront; endpoint?: boolean } | null;
			this.started = true;
			if (this.target !== undefined && response?.personaId !== this.target.personaId) {
				throw new Error("The desk did not connect the call to the chosen teammate.");
			}
			if (this.textInput && response?.input?.includes("text/plain") !== true) {
				throw new Error("The desk did not accept on-device transcription. Update it and call again.");
			}
			this.pcm = !this.textInput && response?.input?.includes("audio/pcm") === true;
			this.deskEnds = this.front === null && response?.endpoint === true;
			// A live call is never accepted as Turn by turn, even from an older desk.
			if (this.front !== null && response?.front?.inputRate !== WAV_RATE) {
				throw new Error("The desk could not start the realtime voice.");
			}
			this.front = response?.front !== undefined && response.front.inputRate === WAV_RATE ? response.front : null;
		} catch (error) {
			this.fail(error instanceof Error ? error.message : String(error));
			return;
		}
		if (this.ended) {
			// Hung up while the desk was answering: tell it, now that it knows the call.
			void this.transport.command("voice.call_end", { callId: this.id }).catch(() => {});
			return;
		}
		const unsubscribe = this.transport.subscribe(
			{ call: this.id },
			{
				// A snapshot is where the call stands, never audio to play again.
				snapshot: (items) => {
					// Whatever it holds, a snapshot means the desk has the call again.
					this.go({ type: "attached" });
					for (const item of items) if ((item as CallEvent).type === "state") this.receive(item as CallEvent);
					this.settle();
				},
				event: (item) => this.receive(item as CallEvent),
			},
		);
		if (this.ended) { unsubscribe(); return; }
		this.unsubscribe = unsubscribe;
		const unwatch = this.transport.onConnection?.((state) => this.connection(state)) ?? null;
		if (this.ended) { unwatch?.(); return; }
		this.unwatch = unwatch;
		this.set({ clock: { base: 0, since: Date.now() } });
		const tone = this.audio.chime("connect");
		this.quietUntil = this.now() + tone * 1000 + 120;
		this.settle();
		this.tick();
	}

	/**
	 * Whether this call hears through this Mac's own speech recognition:
	 * the desk takes text, the engine is here, and the person allows it.
	 * Anything short of that keeps the call on audio, as before.
	 */
	private async transcribes(status: unknown): Promise<boolean> {
		const transcription = this.transcription;
		if (transcription === undefined || !hearOnThisMac()) return false;
		const capabilities = (status as { capabilities?: unknown } | null)?.capabilities;
		if (!Array.isArray(capabilities) || !capabilities.includes("voiceTextInput")) return false;
		const capability = await transcription.capability();
		if (!capability.available || this.ended) return false;
		this.textLocale = capability.locale;
		this.textEngine = capability.engine ?? "";
		return transcription.permit();
	}

	hangUp(): void {
		if (this.ended) return;
		if (this.started) void this.transport.command("voice.call_end", { callId: this.id, ...this.played() }).catch(() => {});
		this.end("client");
	}

	async hold(on: boolean): Promise<void> {
		if (this.ended || this.snapshot.phase === "connecting" || on === this.held) return;
		if (this.closing !== null) return this.end(this.closing);
		void this.transport.command("voice.hold", { callId: this.id, hold: on, ...(on ? this.played() : {}) }).catch(() => {});
		if (on) {
			this.holdGeneration++;
			this.go({ type: "hold" });
			this.cancelInput();
			this.endpoint = null;
			this.awaiting = false;
			this.outputLines.clear();
			for (const id of this.seen) this.muted.add(id);
			this.deferred = [];
			this.audio.stopPlayback();
			// Let the microphone go, so the system's mic light says so too.
			this.audio.closeMic();
			this.pauseClock();
			this.settle();
			return;
		}
		const generation = ++this.holdGeneration;
		// A text call's engine takes the microphone again when the call listens.
		if (!this.textInput) {
			try {
				await this.audio.openMic();
			} catch {
				this.fail("Hotline can't hear the microphone any more. Call again when it's back.");
				return;
			}
		}
		if (this.ended || generation !== this.holdGeneration) return;
		this.go({ type: "release" });
		this.resumeClock();
		this.settle();
	}

	/** Cuts the desk off mid-sentence. It never stops a teammate's turn. */
	interrupt(): void {
		const phase = this.snapshot.phase;
		if (phase !== "speaking" && phase !== "thinking") return;
		if (this.closing !== null) return this.end(this.closing);
		// A front is cut off by a barge-in, as if the person had talked over it.
		if (this.front !== null) {
			this.bargeFront();
			return;
		}
		this.silence();
		this.settle();
	}

	/**
	 * Where playback stands, for the desk to tell the teammate what was
	 * heard when it is stopped: read before playback stops, and, after
	 * talking over the reply paused it, where it paused. A live front's
	 * sound is one stream with no clips, and says nothing here.
	 */
	private played(): { played?: VoicePlayed } {
		if (this.front !== null) return {};
		return { played: this.audio.position() ?? { index: 0, ms: 0, clipMs: 0 } };
	}

	/** Stops the desk's reply: what plays, and what is still to come of it. */
	private silence(): void {
		void this.transport.command("voice.interrupt", { callId: this.id, ...this.played() }).catch(() => {});
		for (const id of this.seen) this.muted.add(id);
		this.deferred = [];
		this.outputLines.clear();
		this.endpoint = null;
		this.audio.stopPlayback();
		this.awaiting = false;

	}

	dismissCard(requestId: string): void {
		this.set({ cards: this.snapshot.cards.filter((card) => card.requestId !== requestId) });
	}

	// ------------------------------------------------------------- the desk

	/** Exposed for tests; the subscription is the only caller in the window. */
	receive(event: CallEvent): void {
		if (this.ended) return;
		switch (event.type) {
			case "state": {
				this.go({ type: "provider", reconnecting: event.reconnecting === true });
				if (event.liveError) {
					this.set({ trouble: event.liveError, turnByTurnOffered: true });
					if (this.audio.playing || this.outputLines.size > 0) { this.go({ type: "closing", reason: "error" }); this.settle(); }
					else this.end("error");
					return;
				}
				const listens = event.state === "thinking" && event.listening === true;
				// More of the teammate's turn after a thinking that listens leaves the floor with the person.
				const floorOpen = listens || (event.state === "speaking" && this.deskListens);
				// The desk answers an utterance with a state that has the floor. A thinking that listens,
				// said again while the teammate works, or more of its turn, may be from before the utterance reached it.
				if (!floorOpen) this.awaiting = false;
				// The producer is finished at these authoritative states, including a failed partial TTS stream.
				// A thinking that listens is a teammate whose reply has nothing more in flight for now,
				// though it is still open (a written half, a last tool call): once what came has played,
				// the call listens. More of it opens its line again, and does not play over the person.
				if (event.state === "listening" || event.state === "ended" || listens) this.outputLines.clear();
				if (event.state === "ended") {
					// Words the person was saying have nowhere to go; what the desk said while they did is still said.
					if (this.snapshot.phase === "hearing") {
						this.cancelInput();
						this.playDeferred();
					}
					const reason = event.reason ?? "error";
					// A goodbye, a spent budget or a failure is said before the line goes: let the last sentence finish.
					if ((reason === "goodbye" || reason === "budget" || reason === "error") && (this.audio.playing || this.outputLines.size > 0)) this.go({ type: "closing", reason });
					else this.end(reason);
					return;
				}
				this.desk = event.state;
				this.deskListens = floorOpen;
				this.settle();
				return;
			}
			case "heard":
				this.go({ type: "heard" });
				this.line({ kind: "you", id: `heard-${event.seq}`, text: event.text });
				return;
			case "delivery":
				this.pendingFrom = this.names(event.personaId) ?? "A teammate";
				return;
			case "said": {
				this.remember(event.id);
				const from = this.pendingFrom;
				this.pendingFrom = undefined;
				this.line({ kind: "desk", id: event.id, text: event.text, ...(from ? { from } : {}) });
				return;
			}
			case "clip":
				if (!this.seen.has(event.id) && event.index !== 0) return;
				this.remember(event.id);
				if (event.index !== (this.clipIndices.get(event.id) ?? 0)) return;
				this.clipIndices.set(event.id, event.index + 1);
				if (this.held || this.muted.has(event.id)) return;
				// Said before the desk had the person's words, which cut it off there too.
				if (this.awaiting) {
					this.muted.add(event.id);
					this.outputLines.delete(event.id);
					return;
				}
				if (event.final) this.outputLines.delete(event.id);
				else this.outputLines.add(event.id);
				// The person is talking and keeps the floor; nothing plays over them, so the mic never hears it.
				if (this.snapshot.phase === "hearing") {
					if (event.data !== "") this.deferred.push({ id: event.id, index: event.index, mimeType: event.mimeType, data: event.data });
					return;
				}
				try {
					if (event.data !== "") {
						if (this.endpoint !== null && this.endpoint.clipAt === undefined) this.endpoint.clipAt = this.now();
						this.audio.play(event.mimeType, event.data, this.clipOf(event.id, event.index));
						this.playedLines.add(event.id);
					}
				}
				catch (error) { this.fail(error instanceof Error ? error.message : String(error)); return; }
				this.settle();
				return;
			case "card":
				if (event.resolved) { this.dismissCard(event.requestId); return; }
				if (this.snapshot.cards.some((card) => card.requestId === event.requestId)) return;
				this.set({ cards: [...this.snapshot.cards, { personaId: event.personaId, requestId: event.requestId, kind: event.kind }] });
				return;
			case "frontAudio":
				if (this.front === null || this.held || this.frontMuted) return;
				try { this.audio.playPcm(event.data, this.front.outputRate); }
				catch (error) { this.fail(error instanceof Error ? error.message : String(error)); return; }
				this.settle();
				return;
			case "frontStop":
				// The front heard the person over itself: what is still queued goes, and the desk learns how much was heard.
				if (this.front !== null && this.audio.playing && !this.frontMuted) this.bargeFront();
				return;
			case "endpoint":
				if (this.deskEnds) this.endpointed(event.seq, event.kind, event.silenceMs);
				return;
			case "frontEnded":
				if (this.front === null) return;
				this.set({ turnByTurnOffered: true });
				this.fail(FRONT_GONE);
				return;
		}
	}

	private bargeFront(): void {
		this.go({ type: "barge" });
		const playedMs = this.audio.playedMs();
		this.audio.stopPlayback();
		void this.transport.command("voice.front_barge", { callId: this.id, playedMs }).catch(() => {});
		this.settle();
	}

	/** A clip of a line the desk said, which a cut is placed in; the waiting sound is none. */
	private clipOf(line: string, index: number): { line: string; index: number } | undefined {
		return this.snapshot.lines.some((one) => one.kind === "desk" && one.id === line) ? { line, index } : undefined;
	}

	private remember(id: string): void {
		this.seen.add(id);
		while (this.seen.size > 128) {
			const oldest = this.seen.values().next().value!;
			this.seen.delete(oldest);
			this.muted.delete(oldest);
			this.clipIndices.delete(oldest);
			this.outputLines.delete(oldest);
		}
	}

	/**
	 * Where the call stands, worked out again from what is true now: the
	 * line, the hold, what is playing, and what the desk last said. Every
	 * change goes through here, so no one event can leave the mic shut.
	 */
	settle(): void {
		if (this.ended) return;
		if (this.closing !== null && !this.audio.playing && this.outputLines.size === 0) return this.end(this.closing);
		// Until the desk has made the call and it is watched, it is still connecting.
		if (this.unsubscribe === null) return;
		if (this.link.kind === "reconnecting") return this.set({ phase: "reconnecting" });
		if (this.held) return this.set({ phase: "held" });
		if (this.audio.playing) {
			// Turn by turn does not listen for a turn while a reply plays, so the
			// reply is never cut off by its own echo: a tap on the call interrupts
			// it. With Interrupt by speaking, this Mac listens over it for words
			// the reply does not explain (bargeIn.ts). A live model hears all the
			// time and handles its own echo.
			const entering = this.snapshot.phase !== "speaking";
			if (entering) {
				this.cancelInput();
				this.detector.reset(this.now());
			}
			this.set({ phase: "speaking" });
			if (entering && this.overhearing) this.overhear();
			return;
		}
		// A front listens all the time; it says when the teammate is working.
		if (this.front !== null) return this.set({ phase: this.desk === "thinking" ? "thinking" : "listening" });
		const phase = this.snapshot.phase;
		// The person is talking: nothing the desk does takes the floor from them.
		if (phase === "hearing" && !this.awaiting) return;
		// A teammate still working on a call that listens while it thinks leaves the mic open,
		// and so does one about to say more of its turn: nothing it says plays over the person.
		const deskBusy = (this.desk === "speaking" || this.desk === "thinking") && !this.deskListens;
		if (this.awaiting || this.outputLines.size > 0 || deskBusy) return this.set({ phase: "thinking" });
		// Keep listening while the teammate works.
		if (phase === "listening") return this.set({});
		this.cancelInput();
		this.detector.reset(this.now());
		this.playedLines.clear();
		this.set({ phase: "listening" });
		if (this.textInput) this.listen();
	}

	private connection(state: Reach): void {
		if (this.ended) return;
		if (state === "gone") return this.fail("This desk is no longer paired with this computer.");
		if (state === "closed" && this.reconnectTimer === null) {
			this.go({ type: "socket", open: false });
			this.cancelInput();
			this.audio.stopPlayback();
			this.deferred = [];
			this.outputLines.clear();
			this.awaiting = false;
			this.reconnectTimer = setTimeout(() => this.fail(LOST), 20_000);
			this.set({ phase: "reconnecting" });
		}
		// An open socket is not yet an attached call; its snapshot clears the hold.
	}


	private async micLost(): Promise<void> {
		if (this.ended || this.held) return;
		try {
			await this.audio.openMic();
		} catch {
			this.fail("Hotline can't hear the microphone any more. Call again when it's back.");
		}
	}

	// ------------------------------------------------------------- hearing

	/** Exposed for tests; the microphone is the only caller in the window. */
	hear(block: Float32Array, rate: number): void {
		if (this.snapshot.phase === "reconnecting") return;
		if (this.front !== null) return this.hearFront(block, rate);
		const phase = this.snapshot.phase;
		if (phase !== "listening" && phase !== "hearing") return;
		this.rate = rate;
		const level = rms(block);
		this.level = level;
		if (this.deskEnds) return this.listenForDesk(block, rate);
		if (this.input !== null) {
			if (this.input.push(block)) { this.send(); return; }
			if (this.ended) return;
		} else this.frames.push(block.slice());
		if (!this.heard) {
			const keep = Math.ceil(((PREROLL_MS / 1000) * rate) / block.length);
			while (this.frames.length > keep) this.frames.shift();
		}
		for (const turn of this.detector.push(level, this.now())) {
			switch (turn.kind) {
				case "start":
					this.inputState(true);
					this.heard = true;
					this.set({ phase: "hearing" });
					if (this.pcm) {
						const seq = ++this.seq;
						this.input = new PcmTurn(rate,
							(chunk) => this.transport.command("voice.audio", { callId: this.id, seq, ...chunk }),
							(error) => this.streamFailed(error));
						for (const frame of this.frames) this.input.push(frame);
						this.frames = [];
					}
					break;
				case "drop":
					// Silence, or a steady noise taken for speech until the floor caught up: nothing to send.
					this.cancelInput();
					if (this.snapshot.phase === "hearing") this.set({ phase: "listening" });
					if (this.playDeferred()) return;
					break;
				case "end":
					this.send(turn.silenceMs);
					return;
			}
		}
		if (this.heard && !this.pcm && this.frames.reduce((sum, frame) => sum + frame.length, 0) >= rate * 20) this.send();
	}

	/**
	 * A front call's microphone, all of it, as 16 kHz PCM in 40 ms frames.
	 * Nothing waits on the desk: a frame it refuses, while the front is still
	 * connecting or its queue is full, is just lost audio, and the next one
	 * goes with the next sequence number.
	 */
	private hearFront(block: Float32Array, rate: number): void {
		if (this.held || this.ended || this.unsubscribe === null) return;
		this.level = rms(block);
		for (const turn of this.detector.push(this.level, this.now())) {
			if (turn.kind === "start" && this.audio.playing) this.bargeFront();
			if (turn.kind === "end") this.detector.reset(this.now());
		}
		if (this.frontResampler === null || this.rate !== rate) {
			this.rate = rate;
			this.frontResampler = new PcmResampler(rate);
			this.frontSamples = [];
		}
		for (const sample of this.frontResampler.push(block)) this.frontSamples.push(sample);
		while (this.frontSamples.length >= FRONT_FRAME_SAMPLES) {
			const frame = this.frontSamples.splice(0, FRONT_FRAME_SAMPLES);
			const bytes = new Uint8Array(frame.length * 2);
			const view = new DataView(bytes.buffer);
			for (const [i, sample] of frame.entries()) view.setInt16(i * 2, sample, true);
			void this.transport.command("voice.front_audio", { callId: this.id, seq: this.frontSeq++, data: toBase64(bytes) }).catch(() => {});
		}
	}

	/** Sends the turn; `silenceMs` is the pause that ended it, which the desk logs with the turn's timing. */
	private send(silenceMs?: number): void {
		this.cutIn();
		this.endpoint = { at: this.now(), seq: this.input !== null ? this.seq : this.seq + 1 };
		if (this.input !== null) {
			const input = this.input;
			this.awaiting = true;
			this.settle();
			void input.finish(silenceMs).then(() => {
				if (this.input === input) this.input = null;
				if (!this.ended && this.snapshot.trouble !== undefined) this.set({ trouble: undefined });
			}).catch(() => {}); // Transport errors end the call through streamFailed; cancellation is silent.
			return;
		}
		const rate = this.rate;
		const total = Math.min(this.frames.reduce((sum, block) => sum + block.length, 0), rate * 20);
		const joined = new Float32Array(total);
		let at = 0;
		for (const block of this.frames) {
			const slice = block.subarray(0, total - at);
			joined.set(slice, at);
			at += slice.length;
			if (at === total) break;
		}
		this.frames = [];
		this.heard = false;
		const clip = encodeWav(downsample(joined, rate, WAV_RATE));
		const seq = ++this.seq;
		this.awaiting = true;
		this.settle();
		this.transport
			.command("voice.utterance", {
				callId: this.id,
				seq,
				mimeType: "audio/wav",
				data: toBase64(clip),
				durationMs: Math.round((total / rate) * 1000),
				...(silenceMs !== undefined ? { silenceMs } : {}),
			})
			.then(() => this.delivered(), (error: unknown) => this.refused(error));
	}

	private delivered(): void {
		if (this.snapshot.trouble !== undefined) this.set({ trouble: undefined });
	}

	/** The desk turned an utterance down: say why, and listen again. */
	private refused(error: unknown): void {
		this.inputState(false);
		if (this.ended || this.held) return;
		this.endpoint = null;
		this.awaiting = false;
		this.set({ trouble: error instanceof Error ? error.message : String(error) });
		this.settle();
	}

	private inputState(speaking: boolean): void {
		if (this.front === null) void this.transport.command("voice.input_state", { callId: this.id, speaking }).catch(() => {});
	}

	private cancelInput(): void {
		if (this.heard) this.inputState(false);
		this.input?.cancel();
		this.input = null;
		this.frames = [];
		this.heard = false;
		if (this.textInput) this.stopListening();
	}

	// ------------------------------------------------------------- hearing on this Mac

	/** A fresh recognition session; the words of a turn the engine split are kept. */
	private listen(): void {
		const session = ++this.textSession;
		this.recognizing = true;
		this.cutFrom = null;
		this.textPart = "";
		this.textIgnored = "";
		this.textSnapshots = [];
		// The engine's own reason (no microphone, say) is said as it is; a bare refusal is speech access.
		const failed = (error?: unknown) => {
			const why = error instanceof Error && error.message !== "" ? error.message : NO_TRANSCRIPTION;
			if (session === this.textSession && !this.ended) this.fail(why);
		};
		this.transcription!.start((event) => {
			if (session === this.textSession && this.recognizing && !this.ended) this.transcribed(event);
		}).then((started) => {
			if (!started) failed();
		}, failed);
	}

	/** Lets the session go, unsent: the call holds, the desk has the floor, or nobody spoke. */
	private stopListening(): void {
		// A reply paused or turned down for the person goes on as it was, unless what let the session go stops it too.
		if (this.barge !== null) this.letGo(this.barge);
		this.barge = null;
		this.cutFrom = null;
		this.textSession++;
		this.recognizing = false;
		this.textPrefix = "";
		this.textPart = "";
		this.textIgnored = "";
		this.textSnapshots = [];
		this.level = 0;
		this.removeLine(`heard-${this.seq + 1}`);
		void this.transcription?.cancel().catch(() => {});
	}

	private transcribed(event: TranscriptionEvent): void {
		if (this.barge !== null && this.snapshot.phase === "speaking") return this.overheard(event, this.barge);
		switch (event.type) {
			case "level": {
				const now = this.now();
				if (now < this.quietUntil) return;
				const level = levelFromDb(rawEquivalentDb(event.levelDb));
				this.level = level;
				// A desk that ends turns times the pause itself: the meter only says when the voice is on.
				const silenceMs = this.deskEnds ? Number.POSITIVE_INFINITY : silenceAfter(this.spoken(this.textPart), this.textLocale);
				for (const turn of this.detector.push(level, now, silenceMs)) {
					if (this.wordless.turn(turn)) return this.unheard();
					switch (turn.kind) {
						case "start":
							this.inputState(true);
							this.heard = true;
							// Words the engine had before the onset were the room's, not the speaker's.
							for (const snapshot of this.textSnapshots) {
								if (snapshot.at < turn.at - TEXT_ONSET_PREROLL_MS) this.textIgnored = snapshot.text;
							}
							this.textSnapshots = [];
							this.set({ phase: "hearing" });
							this.showDraft();
							break;
						case "drop":
							// Nobody spoke: a fresh session, so the room's noise never piles up in one.
							this.cancelInput();
							if (this.playDeferred()) return;
							this.listen();
							return;
						case "end":
							// The desk ends its turns at its own longest.
							if (this.deskEnds) break;
							void this.sendText(turn.silenceMs);
							return;
					}
				}
				if (this.deskEnds && this.heard && this.detector.voiced !== this.reportedVoice) this.reportWords();
				return;
			}
			case "partial":
			case "final": {
				const text = event.text.trim();
				this.wordless.heard(text);
				if (!this.heard) {
					this.textSnapshots.push({ text, at: this.now() });
					if (this.textSnapshots.length > 64) this.textSnapshots.shift();
				}
				this.textPart = text;
				this.showDraft();
				if (this.deskEnds && this.heard) this.reportWords();
				return;
			}
			case "error":
				this.fail(event.message || NO_TRANSCRIPTION);
				return;
			case "ended":
				if (event.reason === "error") return this.fail("Speech recognition on this Mac stopped. Call again.");
				if (event.reason === "cancelled") return;
				// The engine ended a session on its own: keep its words and listen on, so a pause does not split the turn.
				this.textPrefix = this.spoken(this.textPart);
				this.listen();
				return;
		}
	}

	/**
	 * Voice on the meter and never a word: the engine is not recognizing.
	 * The call ends saying so, and offers the desk's own model when the desk
	 * would hear an audio call with it, so nothing moves to a paid provider.
	 */
	private unheard(): void {
		this.fail(UNHEARD);
		void this.transport
			.command("voice.status", {})
			.then((status) => {
				if (hearsWithDeskModel(status)) this.set({ deskModel: true });
			})
			.catch(() => {});
	}

	/** What the speaker has said this turn: nothing until the meter heard a voice, so the room's words are never sent. */
	private spoken(part: string): string {
		if (!this.heard) return "";
		const own = this.cutFrom === null ? afterRecognizedPrefix(part, this.textIgnored) : personWords(part, this.cutFrom.before, this.cutFrom.script);
		return [this.textPrefix, own].filter((one) => one !== "").join(" ").trim();
	}

	/** The words so far are the live line, under the id the desk's own `heard` will replace. */
	private showDraft(): void {
		const text = this.spoken(this.textPart);
		if (text === "") this.removeLine(`heard-${this.seq + 1}`);
		else this.line({ kind: "you", id: `heard-${this.seq + 1}`, text });
	}

	/** The turn has ended: the engine finishes the utterance, and its complete words go to the desk. */
	private async sendText(silenceMs?: number): Promise<void> {
		const session = this.textSession;
		this.recognizing = false;
		this.endpoint = { at: this.now(), seq: this.seq + 1 };
		this.awaiting = true;
		this.settle();
		let text: string;
		try {
			text = this.spoken(await this.transcription!.stop());
		} catch (error) {
			if (session === this.textSession && !this.ended && !this.held) this.fail(error instanceof Error ? error.message : String(error));
			return;
		}
		// Held, cut in on or hung up while the engine finished: those words are not sent.
		if (session !== this.textSession || this.ended || this.held) return;
		if (text === "") {
			this.inputState(false);
			// A cough or a tap: nothing to say, and what the desk said meanwhile is said.
			this.endpoint = null;
			this.awaiting = false;
			if (!this.playDeferred()) this.settle();
			return;
		}
		this.cutIn();
		const seq = ++this.seq;
		this.line({ kind: "you", id: `heard-${seq}`, text });
		this.transport
			.command("voice.text", { callId: this.id, seq, text, ...(silenceMs !== undefined ? { silenceMs } : {}) })
			.then(() => this.delivered(), (error: unknown) => this.refused(error));
	}

	// ------------------------------------------------------------- a desk that ends turns

	/**
	 * The microphone, all of it while the call listens, as 16 kHz PCM in
	 * 40 ms pieces: the desk hears where the turn starts and ends. A piece
	 * the desk refuses is lost audio, as a front's is; what it says is shown.
	 */
	private listenForDesk(block: Float32Array, rate: number): void {
		if (this.listenResampler === null || this.rate !== rate) {
			this.listenResampler = new PcmResampler(rate);
			this.listenSamples = [];
		}
		for (const sample of this.listenResampler.push(block)) this.listenSamples.push(sample);
		while (this.listenSamples.length >= FRONT_FRAME_SAMPLES) {
			const frame = this.listenSamples.splice(0, FRONT_FRAME_SAMPLES);
			const bytes = new Uint8Array(frame.length * 2);
			const view = new DataView(bytes.buffer);
			for (const [i, sample] of frame.entries()) view.setInt16(i * 2, sample, true);
			void this.transport
				.command("voice.listen", { callId: this.id, index: this.listenIndex++, data: toBase64(bytes) })
				.then(() => this.delivered(), (error: unknown) => this.listenRefused(error));
		}
	}

	/** This Mac's recognizer's language on a text call, else the window's own. */
	private spokenLocale(): { locale?: string } {
		const locale = this.textLocale !== "" ? this.textLocale : (globalThis.navigator?.language ?? "");
		return locale !== "" ? { locale } : {};
	}

	private listenRefused(error: unknown): void {
		if (this.ended || this.held) return;
		const trouble = error instanceof Error ? error.message : String(error);
		if (this.snapshot.trouble !== trouble) this.set({ trouble });
	}

	/** This Mac's words for the turn so far, and whether the voice is on, for the desk to judge. */
	private reportWords(): void {
		const speaking = this.detector.voiced;
		const at = this.now();
		if (speaking !== this.reportedVoice) {
			this.reportedVoice = speaking;
			this.voiceChangedAt = speaking ? at : this.detector.lastVoiceAt;
		}
		void this.transport
			.command("voice.partial", {
				callId: this.id,
				seq: this.seq + 1,
				text: this.spoken(this.textPart),
				speaking,
				at: Math.round(at),
				voiceAt: Math.round(Math.min(this.voiceChangedAt, at)),
				...(this.textLocale !== "" ? { locale: this.textLocale } : {}),
			})
			.catch(() => {});
	}

	/** Where the desk says the person's turn `seq` stands. */
	private endpointed(seq: number, kind: "start" | "commit" | "dropped", silenceMs: number | undefined): void {
		const phase = this.snapshot.phase;
		if (phase !== "listening" && phase !== "hearing") return;
		switch (kind) {
			case "start":
				this.heard = true;
				this.set({ phase: "hearing" });
				return;
			case "commit": {
				if (silenceMs !== undefined) this.note(`the desk ended turn ${seq} after ${silenceMs} ms of quiet`);
				this.reportedVoice = false;
				// This Mac's drafts trail the voice: the desk waits for the recognizer's finished words.
				if (this.textInput) {
					void this.sendText(silenceMs);
					return;
				}
				this.cutIn();
				this.seq = Math.max(this.seq, seq);
				this.endpoint = { at: this.now(), seq };
				this.heard = false;
				this.set({ phase: "thinking" });
				this.settle();
				return;
			}
			case "dropped":
				// Only noise: nothing went to the desk, and what it said meanwhile is said now.
				this.cancelInput();
				this.reportedVoice = false;
				this.set({ phase: "thinking" });
				if (!this.playDeferred()) this.settle();
				return;
		}
	}

	// ------------------------------------------------------------- talking over a reply

	/** A fresh session while the reply plays, heard only for the person talking over it. */
	private overhear(): void {
		this.barge = new BargeIn(this.now(), this.detector.noiseFloor);
		this.listen();
	}

	/** The engine while a reply plays: its level may pause the reply, its words may cut it off. */
	private overheard(event: TranscriptionEvent, barge: BargeIn): void {
		switch (event.type) {
			case "level": {
				if (event.processed === false) return this.stopOverhearing("no echo cancellation on this microphone");
				const output = barge.paused ? 0 : this.audio.outputLevel();
				return this.decide(barge.level(levelFromDb(rawEquivalentDb(event.levelDb)), output, this.now(), this.textPart), barge);
			}
			case "partial":
			case "final":
				this.textPart = event.text.trim();
				this.wordless.heard(this.textPart);
				return this.decide(barge.words(this.textPart, this.now(), this.replyScript()), barge);
			case "error":
				this.fail(event.message || NO_TRANSCRIPTION);
				return;
			case "ended":
				if (event.reason === "error") return this.fail("Speech recognition on this Mac stopped. Call again.");
				if (event.reason === "cancelled") return;
				// The engine ended the session on its own: listen over the reply afresh, as it was.
				this.letGo(barge);
				this.overhear();
				return;
		}
	}

	private decide(decision: BargeDecision | null, barge: BargeIn): void {
		if (decision === null) return;
		switch (decision.kind) {
			case "pause":
				this.audio.pausePlayback();
				this.note(`interrupt by speaking: paused the reply, ${decision.why}`);
				return;
			case "resume":
				this.audio.duckPlayback(barge.turnedDown);
				this.audio.resumePlayback();
				this.note(`interrupt by speaking: resumed the reply, ${decision.why}`);
				return;
			case "full":
				this.audio.duckPlayback(false);
				this.note(`interrupt by speaking: the reply is at full volume again, ${decision.why}`);
				return;
			case "echo":
				this.note(`interrupt by speaking: not an interruption, ${decision.why}`);
				return;
			case "off":
				this.audio.duckPlayback(false);
				this.audio.resumePlayback();
				return this.stopOverhearing(decision.why);
			case "interrupt":
				return this.interruptedBySpeech(decision.why, barge);
		}
	}

	/** The reply plays on as it was before `barge` paused it or turned it down. */
	private letGo(barge: BargeIn): void {
		if (barge.turnedDown) this.audio.duckPlayback(false);
		if (barge.paused) this.audio.resumePlayback();
	}

	/** Talking over the reply stops for this call: a tap still interrupts. */
	private stopOverhearing(why: string): void {
		this.overhearing = false;
		this.note(`interrupt by speaking: off for this call, ${why}`);
		this.stopListening();
	}

	/**
	 * The person's words cut the reply off: it stops, and is recorded as cut
	 * as a tap's is (`voice.interrupt`), and their words, already being heard
	 * in this session, are their next turn.
	 */
	private interruptedBySpeech(why: string, barge: BargeIn): void {
		const voice = barge.voice;
		const now = this.now();
		this.note(`interrupt by speaking: interrupted the reply, ${why}, ${voice === null ? "" : `${Math.round(now - voice.onset)} ms after the voice began`}`.replace(/, $/, ""));
		this.barge = null;
		this.silence();
		this.cutFrom = { before: barge.wordsBefore, script: this.replyScript() };
		this.inputState(true);
		this.heard = true;
		this.detector.begin(voice?.onset ?? now, voice?.last ?? now, now);
		this.set({ phase: "hearing" });
		this.showDraft();
		this.settle();
	}

	/** What the teammate said since the call last listened: only that can be echo now. */
	private replyScript(): string[] {
		return scriptOf(this.snapshot.lines.filter((line) => line.kind === "desk" && this.playedLines.has(line.id)).map((line) => line.text));
	}

	private note(line: string): void {
		(this.options.note ?? voiceNote)(`call ${this.id.slice(0, 8)}: ${line}`);
	}

	/**
	 * The person said something over what the desk began to say: it goes, as
	 * the desk stops it on taking their words.
	 */
	private cutIn(): void {
		for (const { id } of this.deferred) {
			this.muted.add(id);
			this.outputLines.delete(id);
		}
		this.deferred = [];
	}

	/** It was only noise: what the desk said meanwhile is said now. Answers whether anything plays. */
	private playDeferred(): boolean {
		const deferred = this.deferred.filter(({ id }) => !this.muted.has(id));
		this.deferred = [];
		if (deferred.length === 0) return false;
		try {
			for (const clip of deferred) {
				this.audio.play(clip.mimeType, clip.data, this.clipOf(clip.id, clip.index));
				this.playedLines.add(clip.id);
			}
		} catch (error) {
			this.fail(error instanceof Error ? error.message : String(error));
			return true;
		}
		this.settle();
		return true;
	}

	private streamFailed(error: unknown): void {
		if (this.ended || this.held) return;
		this.fail(error instanceof Error ? error.message : String(error));
	}

	private audible(): void {
		if (this.endpoint === null || this.ended || this.held) return;
		const { at, seq, clipAt } = this.endpoint;
		this.endpoint = null;
		const now = this.now();
		console.info("Hotline voice endpoint to audible start", {
			seq,
			durationMs: Math.round(now - at),
			...(clipAt !== undefined ? { decodeMs: Math.round(now - clipAt) } : {}),
		});
	}

	// ------------------------------------------------------------- the rest

	private get ended(): boolean {
		return this.snapshot.phase === "ended";
	}

	private tick = (): void => {
		if (this.ended) return;
		let target = 0;
		// The reply on the phone's curve; your voice on a perceptual curve, as Spark drew it.
		if (this.snapshot.phase === "speaking") target = speechLevel(this.audio.outputLevel());
		else if (this.snapshot.phase === "listening" || this.snapshot.phase === "hearing" || (this.front !== null && this.snapshot.phase === "thinking")) target = Math.min(1, (this.level * 9) ** 0.6);
		// Fast attack and slow release.
		this.shown += (target - this.shown) * (target > this.shown ? 0.5 : 0.12);
		for (const listener of this.levels) listener(this.shown);
		this.raf = requestAnimationFrame(this.tick);
	};

	private pauseClock(): void {
		const { base, since } = this.snapshot.clock;
		if (since !== null) this.set({ clock: { base: base + (Date.now() - since), since: null } });
	}

	private resumeClock(): void {
		if (this.snapshot.clock.since === null) this.set({ clock: { base: this.snapshot.clock.base, since: Date.now() } });
	}

	private line(line: CallLine): void {
		const lines = this.snapshot.lines.filter((one) => one.id !== line.id);
		this.set({ lines: [...lines, line].slice(-60) });
	}

	private removeLine(id: string): void {
		if (this.snapshot.lines.some((one) => one.id === id)) this.set({ lines: this.snapshot.lines.filter((one) => one.id !== id) });
	}

	private fail(trouble: string): void {
		if (this.ended) return;
		if (this.started) void this.transport.command("voice.call_end", { callId: this.id }).catch(() => {});
		this.set({ trouble, turnByTurnOffered: this.liveRequested });
		this.end("error");
	}

	private end(reason: EndReason): void {
		if (this.ended) return;
		if (this.reconnectTimer !== null) clearTimeout(this.reconnectTimer);
		this.reconnectTimer = null;
		this.holdGeneration++;
		this.cancelInput();
		this.deferred = [];
		// Before the call settles on text, this stops a language download that asking permission started.
		if (!this.textInput) void this.transcription?.cancel().catch(() => {});
		this.outputLines.clear();
		this.endpoint = null;
		this.audio.closeMic();
		this.pauseClock();
		const words = ENDED_WORDS[reason];
		this.set({ phase: "ended", ended: reason, ...(words && !this.snapshot.trouble ? { trouble: words } : {}) });
		cancelAnimationFrame(this.raf);
		for (const listener of this.levels) listener(0);
		this.unwatch?.();
		this.unwatch = null;
		this.unsubscribe?.();
		this.unsubscribe = null;
		this.audio.stopPlayback();
		const tone = this.audio.chime("end");
		setTimeout(() => this.audio.close(), tone * 1000 + 80);
	}
	private set(patch: Partial<CallSnapshot>): void {
		this.snapshot = { ...this.snapshot, ...patch };
		// Recognition stays open through playback for barge-in; native voice processing removes echo.
		if (this.recognizing && this.snapshot.phase !== "listening" && this.snapshot.phase !== "hearing" && this.snapshot.phase !== "speaking") this.stopListening();
		// The core supplies one waiting sound over the same clip channel as speech.
		for (const listener of this.listeners) listener();
	}
}

// ---------------------------------------------------------------- the one call

let active: Call | null = null;
const holders = new Set<() => void>();

export async function startCall(names?: Names, target?: CallTarget): Promise<Call> {
	active?.hangUp();
	const deskId = activeDeskId();
	const call = new Call(deskTransport(deskId), names, undefined, undefined, { deskId, target });
	active = call;
	for (const holder of holders) holder();
	await call.start();
	return call;
}

/** Retry the original desk and target, even after the window moved elsewhere. */
export async function restartCall(previous: Call, turnByTurn = false): Promise<Call> {
	active?.hangUp();
	const call = previous.redial(turnByTurn);
	active = call;
	for (const holder of holders) holder();
	await call.start();
	return call;
}

/** Closes the pane: hangs up if it is still open. */
export function closeCall(): void {
	active?.hangUp();
	active = null;
	for (const holder of holders) holder();
}

export function useCall(): Call | null {
	return useSyncExternalStore(
		(listener) => {
			holders.add(listener);
			return () => holders.delete(listener);
		},
		() => active,
	);
}

const EMPTY: CallSnapshot = { phase: "ended", lines: [], cards: [], clock: { base: 0, since: null } };

export function useCallSnapshot(call: Call | null): CallSnapshot {
	return useSyncExternalStore(
		(listener) => call?.watch(listener) ?? (() => {}),
		() => call?.current ?? EMPTY,
	);
}

/**
 * Whether the open desk can take a call: it answers `voice.status` with a
 * speech provider it can use. A desk from before voice refuses the command,
 * and that is a no, not an error. Asked again when the room says a
 * connection came, went or found its models (a sign-in during onboarding
 * included, so the call keys show before the first turn), when the voice
 * settings change, and when the window comes back.
 */
export function useVoiceSupport(connection: string): { available: boolean; directCalls: boolean } {
	const [support, setSupport] = useState({ available: false, directCalls: false });
	const [asked, setAsked] = useState(0);
	const voiceSettings = useRawSetting("voice");
	const modelsRevision = useModelsRevision();
	useEffect(() => {
		const again = () => setAsked((n) => n + 1);
		const unhear = subscribeHearing(again);
		window.addEventListener("focus", again);
		return () => {
			unhear();
			window.removeEventListener("focus", again);
		};
	}, []);
	// biome-ignore lint/correctness/useExhaustiveDependencies: asked, voiceSettings and modelsRevision are what ask again.
	useEffect(() => {
		if (connection !== "open") { setSupport({ available: false, directCalls: false }); return; }
		let current = true;
		// A Mac that hears on its own asks about a text call, which needs no transcription provider.
		void hearsOnThisMac()
			.then((here) => wireTransport.command("voice.status", here && hearOnThisMac() ? { inputMode: "text" } : {}))
			.then((status) => {
				if (current) setSupport({ available: (status as { available?: boolean; liveSelected?: boolean } | null)?.available === true || (status as { liveSelected?: boolean } | null)?.liveSelected === true, directCalls: supportsDirectCalls(status) });
			})
			.catch(() => {
				if (current) setSupport({ available: false, directCalls: false });
			});
		return () => {
			current = false;
		};
	}, [connection, asked, voiceSettings, modelsRevision]);
	return support;
}
