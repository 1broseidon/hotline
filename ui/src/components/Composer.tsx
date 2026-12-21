import { type PointerEvent as ButtonPointerEvent, type ReactNode, useEffect, useId, useLayoutEffect, useRef, useState, useSyncExternalStore } from "react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import type { Attachment, SessionState } from "../generated/contract";
import type { Refill } from "./Conversation";
import { VoiceMeter } from "./VoiceMeter";
import { ArrowUpIcon, CloseIcon, HangUpIcon, MicIcon, PlusIcon, StopIcon, StopKeyIcon, VoiceIcon } from "../icons";
import { isWorking } from "../activity";
import { readImage } from "@tauri-apps/plugin-clipboard-manager";
import { pickAttachments, stage } from "../serverFiles";
import { sizeText } from "../sizes";
import { deskWire } from "../desks";
import { conversationKey, readDraft, writeDraft } from "../drafts";
import { hotkeyLabel, useHotkeys } from "../hotkeys";
import { useCall, useCallSnapshot } from "../voice/call";
import {
	Dictation,
	SEND_AFTER_MS,
	SendCountdown,
	TapOrHold,
	afterDictation,
	dictationEngine,
	takeDictationRequests,
	useDictationAvailable,
} from "../voice/dictation";
import { useDeskModelOffer } from "../voice/desk";
import { motionMs } from "../motion";
import { setHearOnThisMac } from "../voice/hearing";

/** The field stops growing here, and scrolls from then on. */
const MAX_HEIGHT = 220;

/** How long Stop stands on a send alone, waiting for the session to say it works. */
const STARTS_WITHIN_MS = 2000;

/** A session that is started on the way, before what was typed is said. */
export function isDown(state: SessionState): boolean {
	return state === "idle" || state === "stopped" || state === "error";
}

/**
 * Where you type: one pill, the way a message to a person is typed.
 *
 * The field is always open, because the teammate is always there. Whether
 * a session is up behind them is plumbing: a message typed at one that is
 * not running starts it and then says the message, and nothing on screen
 * asks the person to know the difference. An empty field offers voice:
 * dictation where this Mac or the desk hears speech itself, the words
 * landing in the field to be read and sent by hand, and a call elsewhere. Words or files
 * replace it with Send. The keys right of the field merge and split
 * (ComposerKeys): Stop stands alone while the teammate works, and words
 * typed then bring Send out beside it, so a correction never needs an
 * interruption first. Attach is the
 * plus at the left end. A reply being composed is a one-line quote at the
 * head of the pill, and chips there are files picked, dropped or pasted,
 * never a path typed or pasted into it as words. Escape gives up a dictation
 * first, then puts the chips down, then the quote, then it interrupts a turn.
 * The threads running in the session, and the commands the teammate left
 * running, are counted on the band's menu key and listed in the menu. What
 * the teammate is doing is not in the pill: it is the status pill in the
 * row above it (StatusPill.tsx), and the pill keeps its one row while the
 * teammate works.
 */
export function Composer({
	personaId,
	name,
	state,
	replyQuote,
	quoteLead = "Replying to ",
	onSend,
	onCall,
	onHangUp,
	refill,
	onCancel,
	onClearReply,
	onDraftChange,
	above,
	aboveInside = false,
	focused = false,
	embedded = false,
}: {
	personaId: string;
	name: string;
	state: SessionState;
	replyQuote: string | null;
	/** What the quote is to the line being written: a reply to a message, or a follow-up on an inbox topic. */
	quoteLead?: string;
	onSend(text: string, attachments: Attachment[]): void;
	onCall?: (() => void) | undefined;
	/** Ends the call to this teammate, while there is one. */
	onHangUp?: (() => void) | undefined;
	/** Words a refused send handed back; a new nonce fills the field again. */
	refill?: Refill;
	onCancel(): void;
	onClearReply(): void;
	onDraftChange?(hasContent: boolean): void;
	/** The peek, standing up out of the pill's top over the conversation's foot. */
	above?: ReactNode;
	/**
	 * `above` as the pill's first row instead, at its full width: the card
	 * waiting on the person, or the peek while the teammate works, opened
	 * from the status pill.
	 */
	aboveInside?: boolean;
	/** Takes the keys while true: a conversation with nothing said yet has nothing else to do. */
	focused?: boolean;
	/**
	 * Inside another composer's window (a side thread's): the same size and
	 * place as the conversation's, and it leaves file drops to the conversation's own composer, which is the one a drop
	 * on the window is meant for.
	 */
	embedded?: boolean;
}) {
	// Each conversation's draft is its own: switching teammates or threads
	// puts this one away and takes that one's out, rather than carrying the
	// words across or dropping them.
	const draftId = conversationKey(personaId);
	const destination = deskWire();
	const [text, setText] = useState(() => readDraft(draftId).text);
	const [attachments, setAttachments] = useState<Attachment[]>(() => readDraft(draftId).attachments);
	const [draftOf, setDraftOf] = useState(draftId);
	if (draftOf !== draftId) {
		const draft = readDraft(draftId);
		setDraftOf(draftId);
		setText(draft.text);
		setAttachments(draft.attachments);
	}
	useEffect(() => writeDraft(draftOf, { text, attachments }), [draftOf, text, attachments]);
	const [pasteFailed, setPasteFailed] = useState<string | null>(null);
	const area = useRef<HTMLTextAreaElement>(null);
	const working = isWorking({ state });
	const run = useRunKey(working, personaId);
	const shell = useRef<HTMLDivElement>(null);
	useEffect(() => {
		if (focused) area.current?.focus();
	}, [focused]);

	// Dictation writes into the field as the words come (voice/dictation.ts),
	// so it reads and writes the text through a ref that is never a render behind.
	// Where the person asked for it, words dictated are sent a moment after
	// they stop, unless they call it off; the send is the Send key's own.
	const textNow = useRef(text);
	textNow.current = text;
	const submitNow = useRef(() => {});
	const [countdown] = useState(() => new SendCountdown(() => submitNow.current()));
	const sendingSince = useSyncExternalStore(countdown.watch, () => countdown.counting);
	const [dictation] = useState(
		() =>
			new Dictation(dictationEngine(), {
				read: () => textNow.current,
				write: (next) => {
					textNow.current = next;
					setText(next);
				},
				done: (words) => {
					if (afterDictation() === "send") countdown.start(words);
				},
			}),
	);
	const heard = useSyncExternalStore(dictation.watch, () => dictation.view);
	// A key or the button tells a tap (start, and stop on the next) from a hold (talk while held).
	const keyPress = useRef(new TapOrHold());
	const pointerPress = useRef(new TapOrHold());
	const act = (action: "start" | "stop" | null) => {
		if (action === null) return;
		if (action === "stop") {
			void dictation.stop();
			return;
		}
		countdown.cancel();
		void dictation.start();
	};
	const dictationHere = useDictationAvailable();
	const offerDeskModel = useDeskModelOffer(heard.error);
	// A call has the microphone, so there is no dictating over one.
	const live = useCall();
	const callSnapshot = useCallSnapshot(live);
	const callLive = callSnapshot.phase !== "ended";
	const canDictate = dictationHere && !callLive;
	const dictating = heard.phase !== "idle";
	const dictateKeys = hotkeyLabel(useHotkeys().dictate);

	const hasContent = text.trim().length > 0 || attachments.length > 0;
	const hasDraft = text.length > 0 || attachments.length > 0 || replyQuote !== null;
	// With the field empty, the quiet mic dictates and the call key beside it
	// is the one that stands out; typing turns the call key into Send, and a
	// call in progress into Hang up.
	const mic = !hasDraft && canDictate;
	const hangUp = callLive && onHangUp !== undefined;
	// A call to someone else (the desk, another teammate) holds the line: the key waits, disabled.
	const call = !hasDraft && onCall !== undefined && !hangUp;
	const lineBusy = callLive && !hangUp ? `On a call with ${live?.target?.name ?? "the desk"}` : undefined;
	// The keys right of the field (design.md, Motion: the keys merge and
	// split), both read from this one render, so a send changes them together.
	// The edge key never moves; the side key stands beside it or is folded into it.
	const running = run.running;
	let edgeKey: ComposerKey | null = hangUp ? "hangup" : running && (!hasDraft || dictating) ? "stop" : hasDraft && !dictating ? "send" : call ? "call" : null;
	let sideKey: ComposerKey | null = dictating ? "dictating" : running && (hasDraft || hangUp) ? "stop" : !running && mic ? "dictate" : null;
	// One key alone stands at the edge.
	if (edgeKey === null) [edgeKey, sideKey] = [sideKey, null];
	const edge = useKeyPlace(edgeKey);
	const side = useKeyPlace(sideKey);
	const goo = `composer-goo-${useId().replace(/[^\w-]/g, "")}`;
	useEffect(() => { onDraftChange?.(hasContent); }, [hasContent, onDraftChange]);

	// What was heard stays in the field when a call takes the microphone,
	// the draft is put away, or the composer goes.
	useEffect(() => {
		if (callLive) dictation.release();
	}, [callLive, dictation]);
	// biome-ignore lint/correctness/useExhaustiveDependencies: a new draftOf means the draft was put away, which lets go of the mic too.
	useEffect(
		() => () => {
			dictation.release();
			countdown.cancel();
		},
		[dictation, countdown, draftOf],
	);

	// The Dictate shortcut is the conversation's, not a side thread's.
	const actNow = useRef(act);
	actNow.current = act;
	useEffect(() => {
		if (embedded || !canDictate) return;
		return takeDictationRequests((edge, at) => {
			const listening = dictation.view.phase !== "idle";
			const action = edge === "down" ? keyPress.current.down(at, listening) : keyPress.current.up(at);
			if (action === "start") area.current?.focus();
			actNow.current(action);
		});
	}, [embedded, dictation, canDictate]);

	// While a send counts down, Escape calls it off and Enter sends now,
	// wherever focus is.
	useEffect(() => {
		if (sendingSince === null) return;
		const onKey = (event: KeyboardEvent) => {
			if (event.key !== "Escape" && event.key !== "Enter") return;
			if ((event.target as Element | null)?.closest("[data-private-terminal]")) return;
			event.preventDefault();
			event.stopImmediatePropagation();
			if (event.key === "Escape") countdown.cancel();
			else countdown.sendNow();
		};
		window.addEventListener("keydown", onKey, true);
		return () => window.removeEventListener("keydown", onKey, true);
	}, [sendingSince, countdown]);

	/** The button: down starts or stops at once, and the release ends a hold, wherever the pointer is by then. */
	const pressKey = (event: ButtonPointerEvent) => {
		if (event.button !== 0) return;
		act(pointerPress.current.down(event.timeStamp, dictating));
		const release = (up: PointerEvent) => {
			window.removeEventListener("pointerup", release);
			window.removeEventListener("pointercancel", release);
			actNow.current(pointerPress.current.up(up.timeStamp));
		};
		window.addEventListener("pointerup", release);
		window.addEventListener("pointercancel", release);
	};

	// Escape gives up a dictation wherever focus is, before anything else
	// on the window hears it.
	useEffect(() => {
		if (!dictating) return;
		const onKey = (event: KeyboardEvent) => {
			if (event.key !== "Escape" || (event.target as Element | null)?.closest("[data-private-terminal]")) return;
			event.preventDefault();
			event.stopImmediatePropagation();
			dictation.cancel();
		};
		window.addEventListener("keydown", onKey, true);
		return () => window.removeEventListener("keydown", onKey, true);
	}, [dictating, dictation]);

	// Grow with content, up to a ceiling. Before paint, because measuring after
	// it draws a wrapped line at the old height for one frame first.
	// biome-ignore lint/correctness/useExhaustiveDependencies: the text and the teammate are what change the height.
	useLayoutEffect(() => {
		const el = area.current;
		if (!el) return;
		el.style.height = "auto";
		el.style.height = `${Math.min(el.scrollHeight, MAX_HEIGHT)}px`;
	}, [text, personaId]);

	// The quote is a decision just made: the field is where the answer goes.
	useLayoutEffect(() => {
		if (replyQuote !== null) area.current?.focus();
	}, [replyQuote]);

	// A drop or the picker is how a path becomes a chip. The field never
	// parses what was typed or pasted, so a path you meant as words stays words.
	useEffect(() => {
		if (embedded) return;
		let cancelled = false;
		let stop: (() => void) | undefined;
		// getCurrentWebview() throws in a browser tab before a promise exists,
		// so the catch below never runs unless the call itself is guarded.
		try {
			void getCurrentWebview()
				.onDragDropEvent((event) => {
					const payload = event.payload;
					if (payload.type !== "drop") return;
					setAttachments((known) => mergeDropped(known, payload.paths));
				})
				.then((unlisten) => {
					if (cancelled) {
						unlisten();
						return;
					}
					stop = unlisten;
				})
				.catch(() => {
					// The desk's drop channel is missing; chips still come from nowhere.
				});
		} catch {
			// A browser tab is not the desk; drops are a desktop thing.
		}
		return () => {
			cancelled = true;
			stop?.();
		};
	}, [embedded]);

	// Chips belong to the window, not only the field, so Escape puts them
	// down even when the field is not focused — and it does so before the
	// conversation's listener puts the quote down.
	useEffect(() => {
		if (attachments.length === 0 || dictating) return;
		const onKey = (event: KeyboardEvent) => {
			if (event.key !== "Escape" || (event.target as Element | null)?.closest("[data-private-terminal]")) return;
			event.preventDefault();
			event.stopPropagation();
			setAttachments([]);
		};
		window.addEventListener("keydown", onKey, true);
		return () => window.removeEventListener("keydown", onKey, true);
	}, [attachments.length, dictating]);

	const submit = () => {
		countdown.cancel();
		const trimmed = text.trim();
		if (!trimmed && attachments.length === 0) return;
		setText("");
		const sending = attachments;
		setAttachments([]);
		run.sent();
		onSend(trimmed, sending);
	};
	submitNow.current = submit;

	// A refused send hands its words back. Keyed by the moment they were sent,
	// so the same words can come back twice and still fill the field.
	const filled = useRef(0);
	useEffect(() => {
		if (refill === undefined || refill.nonce === filled.current) return;
		filled.current = refill.nonce;
		// Words handed back by a refused send keep what was typed since, after them.
		setText((typed) => (refill.merge === true && typed.trim() !== "" ? (refill.text === "" ? typed : `${refill.text}\n\n${typed}`) : refill.text));
		setAttachments((held) => (refill.merge === true ? [...refill.attachments, ...held.filter((one) => !refill.attachments.some((back) => back.path === one.path))] : refill.attachments));
		area.current?.focus();
	}, [refill]);

	// A pasted picture or file is bytes, not a path: the desk keeps a copy
	// and the chip names that.
	const paste = async (files: File[]) => {
		setPasteFailed(null);
		try {
			for (const file of files) {
				const name = pastedName(file);
				const kept = await stage(name, new Uint8Array(await file.arrayBuffer()), destination);
				setAttachments((known) => [...known, { ...fromDroppedPath(kept.path), name, size: kept.size }]);
			}
		} catch (error) {
			setPasteFailed(`Couldn't attach what was pasted: ${error instanceof Error ? error.message : String(error)}`);
		}
	};

	const attach = async () => {
		const picked = await pickAttachments();
		if (picked.length > 0) setAttachments((known) => mergeDropped(known, picked.map((file) => file.path)));
		area.current?.focus();
	};

	/** One key over its disc: every glyph is drawn, and the one for what the key is now shows, so a change crosses on the one element. */
	const key = (kind: ComposerKey, slot: string, place: KeyPlace<ComposerKey>) => (
		<button
			type="button"
			className={`composer-key ${slot} ${KEY_CLASS[kind]}`}
			data-key={kind}
			data-call={kind === "hangup" ? (callSnapshot.phase === "held" ? "held" : "live") : undefined}
			data-arrives={place.arrives || undefined}
			inert={place.leaving}
			disabled={!place.leaving && ((kind === "send" && !hasContent) || (kind === "call" && lineBusy !== undefined) || (kind === "dictating" && heard.phase === "finishing"))}
			title={
				kind === "send"
					? "Send (Enter)"
					: kind === "stop"
						? "Interrupt (Esc)"
						: kind === "call"
							? (lineBusy ?? `Call ${name}`)
							: kind === "hangup"
								? `End the call with ${name}`
								: kind === "dictate"
									? withKeys("Dictate", dictateKeys)
									: heard.phase === "starting"
										? "Stop (Esc)"
										: withKeys("Stop dictating", dictateKeys)
			}
			aria-label={
				kind === "send"
					? "Send"
					: kind === "stop"
						? "Interrupt"
						: kind === "call"
							? `Call ${name}`
							: kind === "hangup"
								? "End the call"
								: kind === "dictate"
									? "Dictate"
									: heard.phase === "starting"
										? "Stop"
										: "Stop dictating"
			}
			// Dictation starts and stops on the way down; a pointer's click after it does nothing more.
			onPointerDown={kind === "dictate" || kind === "dictating" ? pressKey : undefined}
			onClick={(event) => {
				if (kind === "send") submit();
				else if (kind === "stop") {
					run.stop();
					onCancel();
				} else if (kind === "call") onCall?.();
				else if (kind === "hangup") onHangUp?.();
				else if (event.detail === 0) dictation.toggle();
			}}
		>
			<span className="key-glyph key-stop">
				<StopKeyIcon />
			</span>
			<span className="key-glyph key-arrow">
				<ArrowUpIcon />
			</span>
			<span className="key-glyph key-voice">
				<VoiceIcon />
			</span>
			<span className="key-glyph key-mic">
				<MicIcon />
			</span>
			{kind === "dictating" && (
				<span className="key-glyph key-meter">
					<VoiceMeter source={dictation.watchLevel} state={heard.phase === "listening" ? "listening" : heard.phase === "finishing" ? "finishing" : "waiting"} />
					<StopIcon className="composer-dictating-stop" />
				</span>
			)}
			{kind === "hangup" && <HangUpIcon className="composer-call-end" />}
		</button>
	);

	return (
		/* Positioned, so it paints over the scroller before it, which is
		   positioned too and would otherwise sit on the pill's top edge. */
		<div className="relative shrink-0 px-6 pb-4">
			<div ref={shell} className="relative mx-auto w-full max-w-[43rem]">
				{!aboveInside && above}
				<div className="composer" data-rows={aboveInside || undefined}>
					{aboveInside && above}
					<button type="button" className="composer-key composer-attach" title="Attach a file" aria-label="Attach a file" onClick={() => void attach()}>
						<PlusIcon />
					</button>
					<div className="composer-body">
						{sendingSince !== null && (
							<p className="composer-sending" role="status">
								<svg key={sendingSince} className="send-ring" viewBox="0 0 16 16" aria-hidden="true">
									<circle cx="8" cy="8" r="6" pathLength="1" style={{ animationDuration: `${SEND_AFTER_MS}ms` }} />
								</svg>
								<span className="min-w-0 flex-1 truncate">Sending to {name}…</span>
								<span className="text-ink-3">Esc to cancel</span>
							</p>
						)}
						{replyQuote !== null && (
							<div className="flex items-center gap-2 pt-1">
								<p className="quote mb-0 min-w-0 flex-1">
									<span className="text-ink-3">{quoteLead}</span>
									{replyQuote}
								</p>
								<button type="button" className="chip-x" aria-label={quoteLead === "Replying to " ? "Stop replying" : "Stop following up"} onClick={onClearReply}>
									<CloseIcon />
								</button>
							</div>
						)}
						{attachments.length > 0 && (
							<ul className="flex flex-wrap gap-1.5 pt-1.5">
								{attachments.map((item) => (
									<li key={item.path} className="chip" title={item.path}>
										<span className="chip-name">{item.name}</span>
										{item.size !== undefined && <span className="chip-size">{sizeText(item.size)}</span>}
										<button
											type="button"
											className="chip-x"
											aria-label={`Remove ${item.name}`}
											onClick={() => setAttachments((known) => known.filter((one) => one.path !== item.path))}
										>
											<CloseIcon />
										</button>
									</li>
								))}
							</ul>
						)}
						<textarea
							ref={area}
							rows={1}
							value={text}
							aria-label={`Message ${name}`}
							placeholder={heard.phase === "listening" ? "Listening…" : heard.phase === "starting" ? "Getting ready to listen…" : "Message"}
							readOnly={heard.phase === "listening" || heard.phase === "finishing"}
							onChange={(event) => {
								setText(event.target.value);
								dictation.clearError();
								countdown.cancel();
							}}
							onPointerDown={() => countdown.cancel()}
							onPaste={(event) => {
								const files = Array.from(event.clipboardData.files);
								if (files.length > 0) {
									event.preventDefault();
									void paste(files);
									return;
								}
								// Some webviews (WebKitGTK) keep a copied picture from the page; the
								// shell can still read it when there is no text.
								if (event.clipboardData.getData("text/plain") === "") {
									void shellPicture().then((file) => file && paste([file]));
								}
							}}
							onKeyDown={(event) => {
								// While dictating, Enter stops, as a tap would.
								if (dictating && event.key === "Enter") {
									event.preventDefault();
									if (heard.phase === "listening") void dictation.stop();
									return;
								}
								if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
									event.preventDefault();
									submit();
									return;
								}
								// Chips are put down on the window first (capture), so
								// Escape clears them before this field sees the key.
								if (event.key === "Escape" && replyQuote !== null) {
									event.preventDefault();
									onClearReply();
									return;
								}
								// Interrupting with nothing to say is still just Escape,
								// whatever is sitting half-written in the field.
								if (event.key === "Escape" && working) {
									event.preventDefault();
									onCancel();
								}
							}}
						/>
						{pasteFailed !== null && <p className="pt-1 text-xs text-danger">{pasteFailed}</p>}
						{heard.error !== null && (
							<p className="flex items-center gap-2 pt-1 text-xs text-danger">
								<span className="min-w-0">{heard.error}</span>
								{offerDeskModel && (
									<button
										type="button"
										className="control btn"
										onClick={() => {
											// The desk's model hears from now on, as picking it in Settings would.
											setHearOnThisMac(false);
											act("start");
										}}
									>
										Use desk model
									</button>
								)}
							</p>
						)}
					</div>
					<span className="composer-keys" data-keys={(edge.kind === null ? 0 : 1) + (side.kind === null ? 0 : 1)}>
						<svg className="key-goo" aria-hidden="true">
							<filter id={goo} x="-50%" y="-50%" width="200%" height="200%" colorInterpolationFilters="sRGB">
								<feGaussianBlur in="SourceGraphic" stdDeviation={GOO_BLUR} result="blur" />
								<feColorMatrix in="blur" mode="matrix" values={`1 0 0 0 0  0 1 0 0 0  0 0 1 0 0  0 0 0 ${GOO_EDGE}`} />
							</filter>
						</svg>
						<span className="key-discs" style={{ filter: `url(#${goo})` }} aria-hidden="true">
							<span className="key-disc disc-side" data-key={side.shown ?? edge.shown ?? undefined} data-off={(side.shown === null && edge.shown === "send" && !hasContent) || undefined} />
							<span
								className="key-disc disc-edge"
								data-key={edge.shown ?? undefined}
								data-call={edge.shown === "hangup" && callSnapshot.phase === "held" ? "held" : undefined}
								data-off={(edge.shown === "send" && !hasContent) || (edge.shown === "call" && lineBusy !== undefined) || undefined}
							/>
						</span>
						{side.shown !== null && key(side.shown, "key-side", side)}
						{edge.shown !== null && key(edge.shown, "key-edge", edge)}
					</span>
				</div>
			</div>
		</div>
	);
}

/**
 * Whether a run goes, as far as the Stop key is concerned. It is from the
 * moment a message is sent, so Stop opens on the same frame as the send,
 * until the session says the run is over; a refused Stop leaves it going,
 * since the run goes on. Another conversation in the same composer starts
 * with none of this.
 */
function useRunKey(working: boolean, personaId: string) {
	const [sent, setSent] = useState(false);
	const [stopped, setStopped] = useState(false);
	const [sentFor, setSentFor] = useState(personaId);
	if (sentFor !== personaId) {
		setSentFor(personaId);
		setSent(false);
		setStopped(false);
	}
	// The session took the run up, or a send it never took up (refused, or queued behind nothing) stops standing as Stop.
	useEffect(() => {
		if (!sent) return;
		if (working) {
			setSent(false);
			return;
		}
		const wait = setTimeout(() => setSent(false), STARTS_WITHIN_MS);
		return () => clearTimeout(wait);
	}, [sent, working]);
	return {
		running: working || (sent && !stopped),
		sent: () => {
			setStopped(false);
			setSent(true);
		},
		stop: () => {
			setSent(false);
			setStopped(true);
		},
	};
}

/** What a key right of the field is. */
type ComposerKey = "send" | "call" | "hangup" | "stop" | "dictate" | "dictating";

const KEY_CLASS: Record<ComposerKey, string> = {
	send: "composer-send",
	call: "composer-call",
	hangup: "composer-call",
	stop: "composer-stop",
	dictate: "composer-mic",
	dictating: "composer-dictating",
};

/**
 * The goo the keys' discs are drawn through: blurred, then cut back to a
 * hard edge, so two discs near each other join with a neck like liquid and
 * part the same way. The blur is the reach of the join (px), and the edge
 * is the alpha's slope and offset: steep, so the cut is crisp, and cut just
 * under half, so a disc at rest keeps nearly all its size.
 */
const GOO_BLUR = 4;
const GOO_EDGE = "22 -10";

type KeyPlace<K> = { kind: K | null; shown: K | null; leaving: boolean; arrives: boolean };

/**
 * What a key's place holds: the key it is now, or, for the 220ms the side
 * key takes to fold away, the key it was, so its glyph fades as it travels
 * instead of vanishing. A key that has been away buds out as it comes back;
 * one that stands there from the first paint does not.
 */
function useKeyPlace<K extends string>(kind: K | null): KeyPlace<K> {
	const [last, setLast] = useState(kind);
	const [wasClosed, setWasClosed] = useState(kind === null);
	if (kind !== null && kind !== last) setLast(kind);
	if (kind === null && !wasClosed) setWasClosed(true);
	useEffect(() => {
		if (kind !== null || last === null) return;
		// Under reduced motion the key folds away at once.
		const folding = motionMs("--dur-move");
		if (folding === 0) {
			setLast(null);
			return;
		}
		const wait = setTimeout(() => setLast(null), folding);
		return () => clearTimeout(wait);
	}, [kind, last]);
	return { kind, shown: kind ?? last, leaving: kind === null && last !== null, arrives: wasClosed };
}

/** "Dictate (⌃⌥H)", or the bare words when the shortcut is off. */
function withKeys(words: string, keys: string): string {
	return keys === "" ? words : `${words} (${keys})`;
}

/** A screenshot pastes as `image.png`; one name per paste keeps chips apart. */
function pastedName(file: File): string {
	if (file.name !== "" && !/^image\.[a-z]+$/i.test(file.name)) return file.name;
	const extension = file.type.startsWith("image/") ? file.type.slice(6).replace("jpeg", "jpg").replace("svg+xml", "svg") : "png";
	const now = new Date();
	const time = [now.getHours(), now.getMinutes(), now.getSeconds()].map((part) => String(part).padStart(2, "0")).join(".");
	return `Pasted image ${time}.${extension}`;
}

/** The picture on the system clipboard as a PNG, through the shell; null when there is none. */
async function shellPicture(): Promise<File | null> {
	try {
		const image = await readImage();
		const [{ width, height }, rgba] = await Promise.all([image.size(), image.rgba()]);
		const canvas = document.createElement("canvas");
		canvas.width = width;
		canvas.height = height;
		canvas.getContext("2d")?.putImageData(new ImageData(new Uint8ClampedArray(rgba), width, height), 0, 0);
		const png = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, "image/png"));
		return png && new File([png], "image.png", { type: "image/png" });
	} catch {
		// No picture there, or no shell: a browser tab.
		return null;
	}
}

/**
 * A dropped path becomes a chip. Size is omitted unless the drop named it —
 * Tauri's drop names paths, not bytes, and guessing from disk is a second
 * hop this window does not take.
 */
function mergeDropped(known: Attachment[], paths: string[]): Attachment[] {
	const have = new Set(known.map((item) => item.path));
	const next = known.slice();
	for (const path of paths) {
		if (have.has(path)) continue;
		have.add(path);
		next.push(fromDroppedPath(path));
	}
	return next;
}

function fromDroppedPath(path: string): Attachment {
	const name = basename(path);
	const extension = name.includes(".") ? (name.split(".").pop() ?? "").toLowerCase() : "";
	const kind = IMAGE_EXTENSIONS.has(extension) ? "image" : "file";
	const mimeType = MIME_BY_EXTENSION[extension];
	return mimeType === undefined ? { kind, name, path } : { kind, name, path, mimeType };
}

function basename(path: string): string {
	const slash = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
	return slash === -1 ? path : path.slice(slash + 1);
}

const IMAGE_EXTENSIONS = new Set([
	"avif", "bmp", "gif", "heic", "heif", "ico", "jpeg", "jpg", "png", "svg", "tif", "tiff", "webp",
]);

const MIME_BY_EXTENSION: Record<string, string> = {
	avif: "image/avif",
	bmp: "image/bmp",
	css: "text/css",
	csv: "text/csv",
	gif: "image/gif",
	heic: "image/heic",
	heif: "image/heif",
	htm: "text/html",
	html: "text/html",
	ico: "image/x-icon",
	jpeg: "image/jpeg",
	jpg: "image/jpeg",
	js: "text/javascript",
	json: "application/json",
	md: "text/markdown",
	mp3: "audio/mpeg",
	mp4: "video/mp4",
	pdf: "application/pdf",
	png: "image/png",
	svg: "image/svg+xml",
	tif: "image/tiff",
	tiff: "image/tiff",
	txt: "text/plain",
	wav: "audio/wav",
	webm: "video/webm",
	webp: "image/webp",
	xml: "application/xml",
	zip: "application/zip",
};
