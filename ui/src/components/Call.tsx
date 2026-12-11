import { type ReactNode, type RefObject, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { keysWidth, STRIP_PART, stripPlan } from "../callStrip";
import { chordKeys } from "../chords";
import { CloseIcon, HangUpIcon, InfoIcon, PauseIcon, PhoneIcon, PlayIcon, TranscriptIcon } from "../icons";
import { callWorking } from "./CallStage";
import { activeDeskId } from "../desks";
import type { RosterEntry } from "../wire";
import { type Call as CallSession, type CallLine, type CallPhase, closeCall, restartCall, useCallSnapshot } from "../voice/call";
import { setHearOnThisMac } from "../voice/hearing";

const WORDS: Record<CallPhase, string> = {
	connecting: "Calling",
	reconnecting: "Reconnecting",
	listening: "Listening",
	hearing: "Hearing you",
	thinking: "Thinking",
	speaking: "Speaking",
	held: "On hold",
	ended: "Ended",
};

/**
 * The call is a line under the conversation's band, one hairline under it
 * and no box (owner 2026-12-08, round 3 of the call card): a layer on the
 * main chat, not a card over it. It stays while the window moves between
 * conversations (at the top of a pane with no conversation). Left to right:
 * the call's mark (accent while the line is live, breathing while it dials,
 * a ring on hold, a breathing ring while it reconnects, a red cross when it
 * ended on trouble), the teammate's name on a call to someone else, what
 * the call is doing, Working, the clock and the voice; then on the right
 * anyone who needs you, Cut in while the teammate speaks, and What was said,
 * Hold and Hang up. Narrow, the line sheds in one order (callStrip.ts). A
 * call that ends folds the line away; one that ended on trouble stays to
 * say why, with Call again and Close. What was said opens under the line
 * and pushes the conversation down.
 */
export function CallBar({
	call,
	names,
	roster,
	onOpenTeammate,
	bare = false,
}: {
	call: CallSession;
	names: (personaId: string) => string | undefined;
	/** The desk on screen's roster; a call to another desk reads none of it. */
	roster: readonly RosterEntry[];
	onOpenTeammate(personaId: string): void;
	/** Under the called teammate's own band, which names them: the line leaves the name out. */
	bare?: boolean;
}) {
	const state = useCallSnapshot(call);
	const again = useRef<HTMLButtonElement>(null);
	const row = useRef<HTMLDivElement>(null);
	const [transcript, setTranscript] = useState(false);
	const width = useLineWidth(row);
	const fonts = useFontsReady();

	const live = state.phase !== "ended";
	// When the line goes, the next thing to press is Call again.
	useEffect(() => {
		if (!live) again.current?.focus();
	}, [live]);
	const cutting = live && (state.phase === "speaking" || state.phase === "thinking");
	const target = call.target;
	// A plain hang-up folds the line away; trouble stays to be read.
	const folding = !live && state.trouble === undefined;
	const trouble = state.trouble !== undefined && !state.turnByTurnOffered ? state.trouble : undefined;
	// Ended on trouble, the trouble's words stand where the call's state did.
	const troubleLeads = !live && trouble !== undefined;
	const name = bare ? null : (target?.name ?? "Desk");
	const working = live && state.phase !== "speaking" && callIsWorking(call, roster);
	const clocked = live && state.phase !== "connecting";
	const cards = state.cards.map((card) => ({ card, who: call.nameOf(card.personaId) ?? names(card.personaId) ?? "A teammate" }));
	const longClock = useLongClock(state.clock);

	// What the line shows at its width, decided from the words, not from what overflowed.
	// biome-ignore lint/correctness/useExhaustiveDependencies: the faces landing changes every width measured.
	const plan = useMemo(() => {
		const sans = (weight: number, text: string) => textWidth(text, `${weight} 13px ${fontOf("--font-sans")}`);
		const lead = troubleLeads
			? sans(500, troubleWords(trouble)) + 4 + 28
			: (name === null ? 0 : sans(500, name) + STRIP_PART) + sans(500, WORDS[state.phase]) + (trouble === undefined ? 0 : 10 + sans(400, troubleWords(trouble)) + 4 + 28);
		// Two pixels spare: the words' measures are whole pixels, the line's are not.
		return stripPlan(width - 2, {
			lead,
			working: working ? sans(400, "Working") : null,
			clock: clocked ? textWidth(longClock ? "00:00" : "0:00", `400 12px ${fontOf("--font-mono")}`) : null,
			voice: clocked,
			needs: cards.map(({ who }) => 11 + 6 + 7 + sans(500, `${who} needs you`) + 12),
			cut: cutting ? 14 + sans(500, "Cut in") + 14 : null,
			keys: live ? keysWidth(3) : keysWidth(3, state.deskModel === true ? [sans(500, "Use desk model") + 20] : []),
		});
	}, [width, fonts, troubleLeads, trouble, name, state.phase, working, clocked, longClock, cards.map(({ who }) => who).join("\n"), cutting, live, state.deskModel]);

	const glyph = !live ? (trouble !== undefined ? "broken" : "off") : state.phase === "held" || state.phase === "reconnecting" ? "off" : "on";
	const breathing = state.phase === "connecting" || state.phase === "reconnecting";
	return (
		<section
			className="call-strip"
			data-phase={state.phase}
			data-folding={folding ? "" : undefined}
			aria-label={`Call with ${target?.name ?? "the desk"}`}
			onAnimationEnd={(event) => {
				if (folding && event.target === event.currentTarget) closeCall();
			}}
		>
			<div ref={row} className="call-strip-row" data-tight={plan.tight || undefined} data-squeeze={plan.squeeze || undefined}>
				<span className="call-glyph" data-state={glyph} data-breath={breathing || undefined} aria-hidden="true" />
				{troubleLeads ? (
					<CallTrouble text={trouble} />
				) : (
					<span className="call-bar-status" data-phase={state.phase}>
						{name !== null && (
							<>
								{target !== undefined ? (
									<button type="button" className="call-bar-name" onClick={() => onOpenTeammate(target.personaId)}>
										{name}
									</button>
								) : (
									<span className="call-bar-name">{name}</span>
								)}
								<span className="call-bar-dot" aria-hidden="true" />
							</>
						)}
						{/* A shortcut for the pointer while they talk; Cut in is the key for everyone. Only the state is announced. */}
						<button
							type="button"
							className="call-strip-word"
							tabIndex={-1}
							title={cutting ? "Cut in" : undefined}
							aria-disabled={!cutting}
							onClick={() => {
								if (cutting) call.interrupt();
							}}
						>
							<span aria-live="polite">{WORDS[state.phase]}</span>
						</button>
						{plan.working && (
							<>
								<span className="call-bar-dot" aria-hidden="true" />
								<span className="call-strip-working">Working</span>
							</>
						)}
						{plan.clock && (
							<>
								<span className="call-bar-dot" aria-hidden="true" />
								<Clock clock={state.clock} />
							</>
						)}
					</span>
				)}
				{!troubleLeads && trouble !== undefined && <CallTrouble text={trouble} />}
				{plan.voice && <CallVoice call={call} still={state.phase === "held"} />}

				<span className="call-strip-right">
					{cards.map(({ card, who }) => (
						<button
							key={card.requestId}
							type="button"
							className="call-needs"
							title="Open the card"
							onClick={() => {
								call.dismissCard(card.requestId);
								onOpenTeammate(card.personaId);
							}}
						>
							<span className="call-needs-who">{who}</span>
							<span className="call-needs-words">needs you</span>
						</button>
					))}
					{cutting && (
						<button type="button" className="call-cut" title="Stop them talking" onClick={() => call.interrupt()}>
							Cut in
						</button>
					)}
					<span className="call-keys">
						<button
							type="button"
							className="call-button"
							title={transcript ? "Hide what was said" : "What was said"}
							aria-label="What was said"
							aria-pressed={transcript}
							onClick={() => setTranscript((was) => !was)}
						>
							<TranscriptIcon />
						</button>
						{live ? (
							<>
								<button
									type="button"
									className="call-button"
									disabled={state.phase === "connecting"}
									title={state.phase === "held" ? "Resume" : "Hold"}
									aria-label={state.phase === "held" ? "Resume" : "Hold"}
									aria-pressed={state.phase === "held"}
									onClick={() => call.hold(state.phase !== "held")}
								>
									{state.phase === "held" ? <PlayIcon /> : <PauseIcon />}
								</button>
								<button type="button" className="call-button call-button-end" title="Hang up" aria-label="Hang up" onClick={() => call.hangUp()}>
									<HangUpIcon />
								</button>
							</>
						) : (
							<>
								{state.deskModel === true && <DeskModelKey call={call} />}
								<button
									ref={again}
									type="button"
									className="call-button call-button-start"
									title="Call again"
									aria-label="Call again"
									onClick={() => void restartCall(call)}
								>
									<PhoneIcon />
								</button>
								<button type="button" className="call-button call-button-plain" title={`Close (${chordKeys("close")})`} aria-label="Close" onClick={closeCall}>
									<CloseIcon />
								</button>
							</>
						)}
					</span>
				</span>
			</div>
			{state.turnByTurnOffered && state.trouble && <LiveFailure call={call} text={state.trouble} />}
			{transcript && (
				<div className="call-said">
					<p className="call-said-label">What was said</p>
					<CallTranscript lines={state.lines} name={target?.name ?? "The desk"} />
				</div>
			)}
		</section>
	);
}

/** Whether the clock has reached ten minutes, its fifth figure: true from the moment it does. */
function useLongClock(clock: { base: number; since: number | null }): boolean {
	const talked = () => clock.base + (clock.since === null ? 0 : Math.max(0, Date.now() - clock.since));
	const [long, setLong] = useState(() => talked() >= TEN_MINUTES);
	// biome-ignore lint/correctness/useExhaustiveDependencies: talked reads only the clock.
	useEffect(() => {
		const now = talked();
		setLong(now >= TEN_MINUTES);
		if (now >= TEN_MINUTES || clock.since === null) return;
		const timer = setTimeout(() => setLong(true), TEN_MINUTES - now);
		return () => clearTimeout(timer);
	}, [clock.base, clock.since]);
	return long;
}
const TEN_MINUTES = 600_000;

/** The line's content width, read before it is first drawn and again whenever it changes. */
function useLineWidth(ref: RefObject<HTMLElement | null>): number {
	const [width, setWidth] = useState(Number.POSITIVE_INFINITY);
	useLayoutEffect(() => {
		const line = ref.current;
		if (line === null) return;
		const read = () => {
			const style = line.ownerDocument.defaultView?.getComputedStyle(line);
			const inner = line.clientWidth - (Number.parseFloat(style?.paddingLeft ?? "") || 0) - (Number.parseFloat(style?.paddingRight ?? "") || 0);
			// A line not laid out yet (a test's page) has no width to shed for.
			setWidth(inner > 0 ? Math.floor(inner) : Number.POSITIVE_INFINITY);
		};
		read();
		if (typeof ResizeObserver === "undefined") return;
		const sized = new ResizeObserver(read);
		sized.observe(line);
		return () => sized.disconnect();
	}, [ref]);
	return width;
}

/** Counts up once the window's faces have landed, for widths measured in them. */
function useFontsReady(): number {
	const [landed, setLanded] = useState(0);
	useEffect(() => {
		let gone = false;
		void document.fonts?.ready.then(() => {
			if (!gone) setLanded((was) => was + 1);
		});
		return () => {
			gone = true;
		};
	}, []);
	return landed;
}

let ruler: CanvasRenderingContext2D | null | undefined;
/** A word's width in a face, from the canvas's measure: no layout is read. */
function textWidth(text: string, font: string): number {
	if (ruler === undefined) {
		try {
			ruler = document.createElement("canvas").getContext("2d");
		} catch {
			ruler = null;
		}
	}
	if (ruler == null) return Math.ceil(text.length * 7);
	ruler.font = font;
	return Math.ceil(ruler.measureText(text).width);
}

/** A face token's value, for the canvas, which reads no CSS variables. */
function fontOf(token: "--font-sans" | "--font-mono"): string {
	const value = typeof getComputedStyle === "undefined" ? "" : getComputedStyle(document.documentElement).getPropertyValue(token).trim();
	return value !== "" ? value : token === "--font-sans" ? "sans-serif" : "monospace";
}

/** Whether the called teammate is at work, as the call's status says it. */
function callIsWorking(call: CallSession, roster: readonly RosterEntry[]): boolean {
	return callWorking(call.deskId == null || call.deskId === activeDeskId() ? roster : [], call.target?.personaId);
}

/**
 * What was said on the call, both sides, written down under the card: your
 * words and every line said back, the ones the teammate wrote and the ones
 * the voice answered on its own, which the conversation does not hold. It
 * keeps to the newest as lines arrive.
 */
function CallTranscript({ lines, name }: { lines: CallLine[]; name: string }) {
	const list = useRef<HTMLOListElement>(null);
	// Its own scroll only: the conversation behind it stays where it is.
	// biome-ignore lint/correctness/useExhaustiveDependencies: a new line is what scrolls the list.
	useEffect(() => {
		if (list.current !== null) list.current.scrollTop = list.current.scrollHeight;
	}, [lines.length]);
	return (
		<ol ref={list} className="call-transcript" aria-label="What was said on the call">
			{lines.length === 0 && <li className="call-transcript-empty">Nothing said yet.</li>}
			{lines.map((line) => (
				<li key={line.id} className={line.kind === "you" ? "call-line-you" : "call-line-them"}>
					<span className="sr-only">{line.kind === "you" ? "You: " : `${line.from ?? name}: `}</span>
					{line.text}
				</li>
			))}
		</ol>
	);
}

/** A live failure needs a visible reason beside the explicit alternative. */
function LiveFailure({ call, text }: { call: CallSession; text: string }) {
	return (
		<div className="call-live-failure" role="alert">
			<p>{text}</p>
			<button type="button" className="control" onClick={() => void restartCall(call, true)}>Call with Hotline Voice</button>
		</div>
	);
}

/** Other call errors keep the full sentence behind the info key. */
function CallTrouble({ text }: { text: string }) {
	const [open, setOpen] = useState(false);
	return (
		<span className="call-trouble" role="alert">
			<span className="truncate">{troubleWords(text)}</span>
			<button type="button" className="call-trouble-info" title="What happened" aria-label={text} aria-expanded={open} onClick={() => setOpen((was) => !was)}>
				<InfoIcon />
			</button>
			{open && <span className="call-trouble-more">{text}</span>}
		</span>
	);
}

/** A call's trouble named in two or three words, from the sentence the call gave. */
export function troubleWords(text: string): string {
	if (/no words/i.test(text)) return "No words heard";
	if (/no microphone/i.test(text)) return "No microphone";
	if (/busy or not working/i.test(text)) return "Microphone busy";
	if (/microphone any more/i.test(text)) return "Microphone lost";
	if (/can't use the microphone/i.test(text)) return "Microphone blocked";
	if (/needs an update/i.test(text)) return "Desk needs update";
	if (/sign in/i.test(text)) return "Sign-in needed";
	if (/budget/i.test(text)) return "Budget spent";
	if (/reach|connect|offline/i.test(text)) return "Desk unreachable";
	return "Call failed";
}

const VOICE_BARS = 24;
/** Each bar's place across the row: the voice is tallest in the middle. */
const VOICE_SHAPE = Array.from({ length: VOICE_BARS }, (_, index) => 0.3 + 0.7 * Math.sin((Math.PI * (index + 0.5)) / VOICE_BARS));

/** One frame of the bars: dots at silence, each swaying on its own wave as the level rises. */
function voicePath(level: number, seconds: number): string {
	let path = "";
	for (let index = 0; index < VOICE_BARS; index++) {
		const sway = 0.45 + 0.55 * Math.abs(Math.sin(seconds * (5 + (index % 5)) + index * 1.7));
		const half = 0.75 + level * 8.5 * VOICE_SHAPE[index]! * sway;
		const x = 2.5 + index * 5;
		path += `M${x} ${(10 - half).toFixed(2)}V${(10 + half).toFixed(2)}`;
	}
	return path;
}

/**
 * The voice on the line, at the bottom centre of the call card: a row of
 * bars, dots at silence, that rise and sway with whoever is speaking, you or
 * them. Still while held, and with reduced motion. The path is drawn
 * straight from the call's level, without re-rendering.
 */
function CallVoice({ call, still }: { call: CallSession; still: boolean }) {
	const path = useRef<SVGPathElement>(null);
	useEffect(() => {
		const element = path.current;
		if (element === null) return;
		element.setAttribute("d", voicePath(0, 0));
		if (still || window.matchMedia?.("(prefers-reduced-motion: reduce)").matches === true) return;
		return call.watchLevel((level) => element.setAttribute("d", voicePath(level, performance.now() / 1000)));
	}, [call, still]);
	return (
		<svg className="call-voice" data-still={still ? "" : undefined} viewBox={`0 0 ${VOICE_BARS * 5} 20`} aria-hidden="true" focusable="false">
			<path ref={path} />
		</svg>
	);
}

/**
 * What a call to the desk is doing, whether it is working, and its clock,
 * parted by small dots, on the desk's card over the rail's dock. Whatever
 * comes first (a name) leads.
 */
function CallStatus({ call, roster, children }: { call: CallSession; roster: readonly RosterEntry[]; children?: ReactNode }) {
	const state = useCallSnapshot(call);
	const live = state.phase !== "ended";
	const working = callIsWorking(call, roster);
	return (
		<span className="call-bar-status" data-phase={state.phase}>
			{children}
			{/* Only the state is announced; the clock would be read out every second. */}
			<span aria-live="polite">{WORDS[state.phase]}</span>
			{working && live && state.phase !== "speaking" && (
				<>
					<span className="call-bar-dot" aria-hidden="true" />
					<span>Working</span>
				</>
			)}
			{live && state.phase !== "connecting" && (
				<>
					<span className="call-bar-dot" aria-hidden="true" />
					<Clock clock={state.clock} />
				</>
			)}
		</span>
	);
}

function Clock({ clock }: { clock: { base: number; since: number | null } }) {
	const [now, setNow] = useState(Date.now());
	useEffect(() => {
		if (clock.since === null) return;
		const timer = setInterval(() => setNow(Date.now()), 1000);
		return () => clearInterval(timer);
	}, [clock.since]);
	// Talk time: it stops while the call is on hold, and never counts the dialling.
	const ms = clock.base + (clock.since === null ? 0 : Math.max(0, now - clock.since));
	const seconds = Math.floor(ms / 1000);
	return (
		<span className="call-bar-clock">
			{Math.floor(seconds / 60)}:{String(seconds % 60).padStart(2, "0")}
		</span>
	);
}

/**
 * A call to the desk, as a card that grows up out of the rail's dock above
 * its search and call key: the handset ringed green and swelling with the
 * voice beside "Desk" and the status, then the voice bars and the
 * transcript, Hold and Hang up keys, the transcript opening above them. In
 * the faces-only rail, the ringed handset over Hang up. A plain hang-up
 * folds it away; trouble stays to be read, with Call again and Close.
 */
export function DeskCallCard({ call, roster, compact }: { call: CallSession; roster: readonly RosterEntry[]; compact: boolean }) {
	const state = useCallSnapshot(call);
	const card = useRef<HTMLElement>(null);
	const [transcript, setTranscript] = useState(false);
	useEffect(() => call.watchLevel((level) => card.current?.style.setProperty("--level", level.toFixed(3))), [call]);
	const live = state.phase !== "ended";
	const folding = !live && state.trouble === undefined;
	const speaking = state.phase === "speaking" || state.phase === "thinking";
	const mark = (
		<button
			type="button"
			className="desk-call-mark"
			title={speaking ? "Press to cut in" : undefined}
			aria-label={speaking ? "Cut in" : WORDS[state.phase]}
			aria-disabled={!speaking}
			onClick={() => {
				if (speaking) call.interrupt();
			}}
		>
			<PhoneIcon />
		</button>
	);
	const hangUp = (
		<button type="button" className="call-button call-button-end" title="Hang up" aria-label="Hang up" onClick={() => call.hangUp()}>
			<HangUpIcon />
		</button>
	);
	return (
		<section
			ref={card}
			className={compact ? "desk-call desk-call-compact" : "desk-call"}
			data-phase={state.phase}
			data-folding={folding ? "" : undefined}
			aria-label="Call with the desk"
			onAnimationEnd={(event) => {
				if (folding && event.target === event.currentTarget) closeCall();
			}}
		>
			{compact ? (
				<>
					{mark}
					{live ? hangUp : <CloseKey />}
				</>
			) : (
				<>
					{state.turnByTurnOffered && state.trouble && <LiveFailure call={call} text={state.trouble} />}
					{transcript && <CallTranscript lines={state.lines} name="The desk" />}
					<div className="desk-call-top">
						{mark}
						{/* Trouble takes the status's place: the keys' row is too narrow for both. */}
						{state.trouble !== undefined && !state.turnByTurnOffered ? (
							<span className="call-bar-status">
								<span className="desk-call-name">Desk</span>
								<span className="call-bar-dot" aria-hidden="true" />
								<CallTrouble text={state.trouble} />
							</span>
						) : (
							<CallStatus call={call} roster={roster}>
								<span className="desk-call-name">Desk</span>
								<span className="call-bar-dot" aria-hidden="true" />
							</CallStatus>
						)}
					</div>
					<div className="desk-call-keys">
						{live && state.phase !== "connecting" ? (
							<CallVoice call={call} still={state.phase === "held"} />
						) : (
							<span />
						)}
						<span className="min-w-0 flex-1" />
						<button
							type="button"
							className="call-button"
							title={transcript ? "Hide what was said" : "What was said"}
							aria-label="What was said"
							aria-pressed={transcript}
							onClick={() => setTranscript((was) => !was)}
						>
							<TranscriptIcon />
						</button>
						{live ? (
							<>
								<button
									type="button"
									className="call-button"
									disabled={state.phase === "connecting"}
									title={state.phase === "held" ? "Resume" : "Hold"}
									aria-label={state.phase === "held" ? "Resume" : "Hold"}
									onClick={() => call.hold(state.phase !== "held")}
								>
									{state.phase === "held" ? <PlayIcon /> : <PauseIcon />}
								</button>
								{hangUp}
							</>
						) : (
							<>
								{state.deskModel === true && <DeskModelKey call={call} />}
								<button type="button" className="call-button call-button-start" title="Call again" aria-label="Call again" onClick={() => void restartCall(call)}>
									<PhoneIcon />
								</button>
								<CloseKey />
							</>
						)}
					</div>
				</>
			)}
		</section>
	);
}

/**
 * This Mac heard a voice and no words: call again with the desk's own
 * model hearing instead, which is this Mac's choice of hearing from now
 * on, as picking it in Settings would be.
 */
function DeskModelKey({ call }: { call: CallSession }) {
	return (
		<button
			type="button"
			className="control btn"
			onClick={() => {
				setHearOnThisMac(false);
				void restartCall(call);
			}}
		>
			Use desk model
		</button>
	);
}

function CloseKey() {
	return (
		<button type="button" className="control btn-icon" title={`Close (${chordKeys("close")})`} aria-label="Close" onClick={closeCall}>
			<CloseIcon />
		</button>
	);
}

/**
 * The desk's call key, a handset (teammates' call keys are a soundwave): in
 * the rail's dock, or beside the rail's key while the rail is closed. On a
 * call to the desk it is green, and pressing it hangs up; while a teammate
 * is on the line it waits, disabled. The call itself shows in the island.
 */
export function DeskCallKey({
	call,
	available,
	onCall,
	className = "desk-call-key",
}: {
	call: CallSession | null;
	/** The desk can take a call. */
	available: boolean;
	onCall(): void;
	className?: string;
}) {
	const state = useCallSnapshot(call);
	const live = call !== null && state.phase !== "ended";
	const desk = live && call.target === undefined;
	if (!available && !desk) return null;
	const busy = live && !desk;
	const keys = chordKeys("desk");
	return (
		<button
			type="button"
			className={className}
			data-on={desk ? "" : undefined}
			disabled={busy}
			title={desk ? "Hang up on the desk" : busy ? `On a call with ${call.target?.name ?? "a teammate"}` : `Call the desk${keys === "" ? "" : ` (${keys})`}`}
			aria-label={desk ? "Hang up on the desk" : "Call the desk"}
			onClick={desk ? () => call.hangUp() : onCall}
		>
			<PhoneIcon />
		</button>
	);
}
