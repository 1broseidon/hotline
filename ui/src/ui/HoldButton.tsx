import { type PointerEvent, useEffect, useRef, useState } from "react";
import { motionMs } from "../motion";

type Phase = "rest" | "holding" | "done";

/**
 * A red way out, held rather than confirmed (design.md, Motion: hold to
 * confirm). A press fills its row with danger from the leading edge over
 * `--dur-hold` and the words cross to "Keep holding"; letting go early
 * drains it and nothing happens; full, it acts at once and says what it did
 * (`done`). The pointer is captured, so a hand that drifts off the key
 * still holds it.
 *
 * Enter, Space and a screen reader press it without a pointer (a click with
 * no count), and holding is hard there: they get `onAsk`, the confirmation
 * the page already had. A window with no stylesheet, so no time to hold for,
 * asks the same way.
 *
 * The fill lies on the nearest positioned box: the settings row the key
 * stands in, or the key itself with `self`.
 */
export function HoldButton({
	children,
	done,
	label,
	disabled = false,
	className = "set-key set-key-danger",
	self = false,
	onHeld,
	onAsk,
}: {
	/** The bare verb: "Remove", "Leave", "Sign out". No ellipsis, since nothing follows it. */
	children: string;
	/** What happened, said once it is held: "Removed", "Left". */
	done: string;
	label?: string | undefined;
	disabled?: boolean;
	className?: string;
	/** Fill the key, not the row it stands in. */
	self?: boolean;
	onHeld(): void;
	onAsk(): void;
}) {
	const [phase, setPhase] = useState<Phase>("rest");
	const now = useRef<Phase>("rest");
	now.current = phase;
	const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
	/* The words cross only once they have changed: a page opening is not a press. */
	const crossed = useRef(false);
	if (phase !== "rest") crossed.current = true;
	const held = useRef(onHeld);
	held.current = onHeld;

	useEffect(() => () => clearTimeout(timer.current), []);
	// A key that is still there after it acted goes back to its verb.
	useEffect(() => {
		if (phase !== "done") return;
		const rest = setTimeout(() => setPhase("rest"), motionMs("--dur-said", true));
		return () => clearTimeout(rest);
	}, [phase]);

	const down = (event: PointerEvent<HTMLButtonElement>) => {
		if (event.button !== 0 || disabled || now.current !== "rest") return;
		const hold = motionMs("--dur-hold", true);
		if (hold <= 0) return;
		// No selection starting under the finger, no focus ring left behind.
		event.preventDefault();
		event.currentTarget.setPointerCapture?.(event.pointerId);
		setPhase("holding");
		timer.current = setTimeout(() => {
			timer.current = undefined;
			setPhase("done");
			held.current();
		}, hold);
	};
	const up = () => {
		if (now.current !== "holding") return;
		clearTimeout(timer.current);
		timer.current = undefined;
		setPhase("rest");
	};

	const words = phase === "holding" ? "Keep holding" : phase === "done" ? done : children;
	return (
		<button
			type="button"
			className={`${className} hold${self ? " hold-self" : ""}`}
			data-hold={phase}
			data-danger=""
			aria-label={label ?? children}
			disabled={disabled}
			onPointerDown={down}
			onPointerUp={up}
			onPointerCancel={up}
			onLostPointerCapture={up}
			onContextMenu={(event) => event.preventDefault()}
			onClick={(event) => {
				// A pointer's press is the hold above; a click with no count is the keyboard's or a reader's.
				if (event.detail === 0 || motionMs("--dur-hold", true) <= 0) onAsk();
			}}
		>
			<span className="hold-fill" aria-hidden="true" />
			<span key={words} className="hold-words" data-crossed={crossed.current || undefined}>
				{words}
			</span>
		</button>
	);
}
