import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { type WorkMark, stockWords } from "../activity";
import { ChevronDownIcon } from "../icons";
import { Glyph } from "../ui/Glyph";
import { WORD_MOTION, wordStep } from "../wordMotion";

/**
 * What a teammate is doing, said in the chat (owner, 2026-12-09: "a rounded
 * pill like the same shape as the name tag … with the dancing mark and
 * status line"): the mark, moving by what it is on, and the line beside it,
 * in the name pill's shape, standing on the bubbles' edge. The conversation
 * keeps it in a row of its own above the message box (StatusRow); a thread
 * floats it over its foot. It fades in and out, and the mark is the only thing in it that
 * moves, but for a change of words (useWordMotion). Where the teammate has
 * given no words of its own the mark stands alone: the desk's stock words are its name, not drawn. A press does what `onToggle` says: opens the turn's path, or folds
 * the card that waits on the person. Stop is the message box's; a thread
 * with no box of its own (a run beside the conversation) has it here.
 */
export function StatusPill({
	activity,
	sleeping,
	open,
	title,
	onToggle,
	onStop,
}: WorkMark & {
	/** Whether what a press shows is shown. */
	open: boolean;
	/** The tooltip, what a press does; by default the conversation's: the turn's path, or the card's steps. */
	title?: string | undefined;
	onToggle(): void;
	onStop?: (() => void) | undefined;
}) {
	const blocked = activity.phase === "blocked";
	// The desk's stock words say nothing the mark does not: the mark alone,
	// with the words kept as its name (owner, 2026-12-09).
	const stock = stockWords(activity.word);
	const bare = stock || activity.word === "";
	const says = title ?? (blocked ? (open ? "Hide the steps" : "Show the steps") : open ? "Hide the path" : "Show the path");
	const shown = bare ? "" : activity.word;
	const motion = useWordMotion(shown, !blocked);
	return (
		<div ref={motion.pill} className="status-pill" data-sleeping={sleeping || undefined} data-blocked={blocked || undefined} data-resting={activity.phase === "rest" || undefined}>
			<button type="button" className="status-pill-key" aria-expanded={open} data-bare={bare || undefined} aria-label={activity.word === "" ? says : stock ? activity.word : undefined} title={says} onClick={onToggle}>
				<Glyph phase={activity.phase} />
				{(shown !== "" || motion.was !== undefined) && (
					<span className="status-pill-words">
						{shown !== "" && (
							<span ref={motion.word} className="status-pill-word">
								{shown}
							</span>
						)}
						{/* The old words are drawn from the attribute, not written, so the pill's text and name are only the new. */}
						{motion.was !== undefined && <span key={motion.was.n} ref={motion.gone} className="status-pill-was" data-words={motion.was.words} aria-hidden="true" />}
					</span>
				)}
				{blocked && <ChevronDownIcon className="status-pill-chevron" />}
			</button>
			{onStop !== undefined && !sleeping && (
				<button type="button" className="status-pill-stop" title="Interrupt (Esc)" onClick={onStop}>
					Stop
				</button>
			)}
		</div>
	);
}

/** Whether the words may move: the person has not asked for reduced motion, and the window can animate. */
function moves(): boolean {
	return window.matchMedia?.("(prefers-reduced-motion: reduce)").matches !== true && typeof document.documentElement.animate === "function";
}

/** How far in an animation is, eased; 1 once it has ended or when there is none. */
function progress(animation: Animation | undefined): number {
	if (animation === undefined || animation.playState === "finished" || animation.playState === "idle") return 1;
	return animation.effect?.getComputedTiming().progress ?? 0;
}

/** An animation whose being cancelled, by the next change or the pill going, is no error. */
function play(el: HTMLElement, keyframes: Keyframe[], options: KeyframeAnimationOptions): Animation {
	const animation = el.animate(keyframes, options);
	animation.finished.catch(() => {});
	return animation;
}

function curve(name: string): string {
	return window.getComputedStyle(document.documentElement).getPropertyValue(name).trim() || "ease-out";
}

/**
 * A change of the pill's words (variant C, owner 2026-12-16; wordMotion.ts):
 * the pill's width eases from where it stands to the new words', the old
 * words fade out over the new as those fade in, and one sweep of light
 * crosses the new words; then the pill is still until the words change
 * again. A change that lands mid-change takes over: the old words fade from
 * the strength they had reached, the width from where it stood, and only
 * the newest words are swept. The pill's first words are not a change; with
 * reduced motion the words just change.
 */
function useWordMotion(shown: string, sweeps: boolean) {
	const pill = useRef<HTMLDivElement>(null);
	const word = useRef<HTMLSpanElement>(null);
	const gone = useRef<HTMLSpanElement>(null);
	// The old words, drawn over the new while they fade, keyed so each change draws its own.
	const [was, setWas] = useState<{ words: string; n: number } | undefined>(undefined);
	const [prev, setPrev] = useState(shown);
	if (prev !== shown) {
		setPrev(shown);
		setWas(prev !== "" && moves() ? { words: prev, n: (was?.n ?? 0) + 1 } : undefined);
	}
	const drawn = useRef(shown);
	// The pill's width at rest, what a change eases from.
	const rest = useRef(0);
	const live = useRef<{ width?: Animation; out?: Animation; in?: Animation; sweep?: Animation }>({});

	useLayoutEffect(() => {
		const el = pill.current;
		if (!el) return;
		rest.current = el.getBoundingClientRect().width;
		if (typeof ResizeObserver !== "function") return;
		// A wider window or a chevron changes it too; not while a change eases it.
		const observer = new ResizeObserver(() => {
			if (progress(live.current.width) === 1) rest.current = el.getBoundingClientRect().width;
		});
		observer.observe(el);
		return () => observer.disconnect();
	}, []);

	useLayoutEffect(() => {
		const before = drawn.current;
		drawn.current = shown;
		const el = pill.current;
		if (before === shown || !el) return;
		const now = live.current;
		const faded = progress(now.in);
		const swept = progress(now.sweep);
		const from = progress(now.width) < 1 ? el.getBoundingClientRect().width : rest.current;
		for (const animation of Object.values(now)) animation?.cancel();
		live.current = {};
		el.removeAttribute("data-moving");
		if (word.current) word.current.removeAttribute("data-sweep");
		const to = el.getBoundingClientRect().width;
		rest.current = to;
		const step = wordStep(before, shown, { reduced: !moves(), sweeps, shown: faded });
		if (step === undefined) return;
		const ease = curve("--ease-out");
		const m = WORD_MOTION;
		if (step.width && Math.abs(to - from) >= 1) {
			el.setAttribute("data-moving", "");
			const width = play(el, [{ width: `${from}px` }, { width: `${to}px` }], { duration: m.widthMs, easing: ease });
			width.onfinish = () => el.removeAttribute("data-moving");
			live.current.width = width;
		}
		const old = gone.current;
		if (step.out !== undefined && old) {
			// Caught mid-sweep, the old words keep the light where it stood.
			if (swept < 1) {
				old.setAttribute("data-sweep", "");
				old.style.backgroundPosition = `${(1 - swept) * 100}% 0`;
			}
			live.current.out = play(old, [{ opacity: step.out }, { opacity: 0 }], { duration: m.outMs, easing: ease, fill: "forwards" });
		}
		const next = word.current;
		if (step.in && next) {
			live.current.in = play(next, [{ opacity: 0 }, { opacity: 1 }], { duration: m.inMs, delay: m.inDelayMs, easing: ease, fill: "backwards" });
		}
		if (step.sweep && next) {
			next.setAttribute("data-sweep", "");
			const sweep = play(next, [{ backgroundPosition: "100% 0" }, { backgroundPosition: "0% 0" }], {
				duration: m.sweepMs,
				delay: m.sweepDelayMs,
				easing: curve("--ease-in-out"),
				fill: "backwards",
			});
			sweep.onfinish = () => next.removeAttribute("data-sweep");
			live.current.sweep = sweep;
		}
	}, [shown, sweeps]);

	// The old words go once they have faded.
	useEffect(() => {
		if (was === undefined) return;
		const out = live.current.out;
		if (out === undefined) {
			setWas(undefined);
			return;
		}
		let on = true;
		out.finished.then(
			() => on && setWas(undefined),
			() => {},
		);
		return () => {
			on = false;
		};
	}, [was]);

	useEffect(
		() => () => {
			for (const animation of Object.values(live.current)) animation?.cancel();
		},
		[],
	);

	return { pill, word, gone, was };
}

/** How long the row stays open with nothing in it, so a gap between two states never closes and opens it again. */
export const ROW_CLOSE_MS = 300;

type Status = WorkMark & { open: boolean; onToggle(): void };

/**
 * The conversation's row for its status pill, over the message box. At rest
 * it is closed, and the last line stands its usual gap over the box; when a
 * status comes it opens, easing its height while the conversation stays on
 * its last line, so the bubbles rise by the row's height rather than jump
 * (a conversation scrolled up stays where it is read). It stays open while
 * one state hands to the next and its words change, and closes only once
 * nothing has been said for ROW_CLOSE_MS.
 */
export function StatusRow({ status }: { status: Status | undefined }) {
	const on = status !== undefined;
	const [held, setHeld] = useState(on);
	useEffect(() => {
		if (on) {
			setHeld(true);
			return;
		}
		const timer = window.setTimeout(() => setHeld(false), ROW_CLOSE_MS);
		return () => window.clearTimeout(timer);
	}, [on]);
	return (
		<div className="status-row relative shrink-0 px-6" data-open={on || held || undefined}>
			<div className="mx-auto flex w-full max-w-[43rem]">
				{status !== undefined && <StatusPill activity={status.activity} sleeping={status.sleeping} open={status.open} onToggle={status.onToggle} />}
			</div>
		</div>
	);
}
