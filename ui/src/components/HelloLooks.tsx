import { type CSSProperties, type ReactNode, useEffect, useId, useRef, useState } from "react";
import { ownBubble } from "../bubbles";
import { ArrowRightIcon } from "../icons";
import { type Connection, wire } from "../wire";

/**
 * TEMPORARY (feat/welcome-pizazz): three candidate looks for the greeting,
 * picked with `?hello=a|b|c` on the window's address so all of them can be
 * shot from one build. Without it the greeting is the one that shipped.
 * Remove this file, `helloLook` and its call in Welcome.tsx's `Hello` once
 * one look is chosen.
 */
export type Look = "a" | "b" | "c";

/** The look the address asks for, or null for the greeting as it is. */
export function helloLook(): Look | null {
	const asked = new URLSearchParams(globalThis.location?.search ?? "").get("hello");
	if (asked === "now") return null;
	return asked === "b" || asked === "c" ? asked : "a";
}

/**
 * The greeting in one of the looks: the same words, the same one key
 * (focused when it comes up) and the same Start, over a ground of its own
 * that fills the pane behind the stage.
 *
 * A: the team shows up — faces the desk draws (`avatar.preview`) gather in
 * an arch over the mark. B: the mark comes alive — big, blinking, on a
 * slow aurora. C: the waterline — the mark as a horizon at the pane's foot,
 * looking up at the words.
 */
export function HelloLook({ look, onStart }: { look: Look; onStart(): void }) {
	const start = useRef<HTMLButtonElement>(null);
	useEffect(() => start.current?.focus({ preventScroll: true }), []);
	return (
		<>
			<div className="wz-ground" data-look={look} aria-hidden="true">
				{look === "b" && <Aurora />}
				{look === "c" && <Horizon />}
			</div>
			<div className="wz-stage wz-hello wz-look" data-look={look}>
				{look === "a" && <Gathering />}
				{look === "b" && (
					<span className="wz-halo">
						<span className="wz-halo-ring" />
						<LiveMark width={208} blink />
					</span>
				)}
				<h1 className="wz-title">Welcome to Hotline</h1>
				<p className="wz-lead">Your own assistant team</p>
				<button ref={start} type="button" className="control wz-cta wz-key" data-tone={look === "b" ? "mint" : "ink"} onClick={onStart}>
					<span>Start</span>
					<span className="wz-key-arrow">
						<ArrowRightIcon />
					</span>
				</button>
			</div>
		</>
	);
}

/**
 * The plain mark (ui/HotlineMark.tsx's toad, off the hook) drawn for the
 * greeting: lit from above by a gradient the theme names, its pupils
 * punched through so the ground shows in them, raised by `gaze` units to
 * look up, and, when `blink`, a lid that drops over each pupil for a moment
 * every few seconds. The lid is the mark's own fill, outside the mask, so
 * only a transform moves.
 */
function LiveMark({ width, blink = false, gaze = 0, className }: { width: number | string; blink?: boolean; gaze?: number; className?: string }) {
	const id = useId().replace(/[^a-zA-Z0-9-]/g, "");
	const top = 28 - gaze;
	const fill = `url(#${id}-fill)`;
	return (
		<svg className={`wz-live-mark${className ? ` ${className}` : ""}`} viewBox="4 19.5 56 28.5" width={width} aria-hidden="true" focusable="false">
			<defs>
				<linearGradient id={`${id}-fill`} gradientUnits="userSpaceOnUse" x1="0" y1="19.5" x2="0" y2="48">
					<stop offset="0" className="wz-mark-top" />
					<stop offset="1" className="wz-mark-foot" />
				</linearGradient>
				<mask id={`${id}-pupils`} maskUnits="userSpaceOnUse" x="0" y="0" width="64" height="64">
					<rect width="64" height="64" fill="#fff" />
					<rect x="14.5" y={top} width="11" height="4" rx="2" fill="#000" />
					<rect x="38.5" y={top} width="11" height="4" rx="2" fill="#000" />
				</mask>
			</defs>
			<g fill={fill}>
				<g mask={`url(#${id}-pupils)`}>
					<rect x="4" y="30" width="56" height="18" rx="6" />
					<circle cx="20" cy="30" r="10.5" />
					<circle cx="44" cy="30" r="10.5" />
				</g>
				{blink && (
					<>
						<rect className="wz-lid" x="14.2" y={top - 0.3} width="11.6" height="3" />
						<rect className="wz-lid" x="38.2" y={top - 0.3} width="11.6" height="3" />
					</>
				)}
			</g>
		</svg>
	);
}

/* ------------------------------------------------------------------- A */

/**
 * Six teammates' faces, as the desk would draw them for these seeds, on the
 * back half of a ring around the mark seen from a little above: the two at
 * the ends nearest and a little larger, the two at the top farthest. The
 * seeds are ones whose face the desk draws in its soft styles (face.rs
 * `setup_ask` picks the style from the seed's hash: these land on moods and
 * sprouts, never the pixel screen), and their bubbles are six different hues.
 */
const CAST: readonly { seed: string; angle: number }[] = [
	{ seed: "hello-6", angle: 196 },
	{ seed: "hello-14", angle: 150 },
	{ seed: "hello-89", angle: 110 },
	{ seed: "hello-58", angle: 70 },
	{ seed: "hello-25", angle: 30 },
	{ seed: "hello-24", angle: -16 },
];
/** The ring's half-axes, in px, around the mark's centre. */
const RING = { x: 186, y: 120 };

function Gathering() {
	const faces = useDrawnFaces(CAST.map((one) => one.seed));
	return (
		<div className="wz-gathering">
			{CAST.map(({ seed, angle }, index) => {
				const rad = (angle * Math.PI) / 180;
				const depth = Math.max(0, Math.sin(rad));
				const x = Math.cos(rad) * RING.x;
				const y = -Math.sin(rad) * RING.y;
				const size = Math.round(60 - 14 * depth);
				const face = faces.get(seed);
				return (
					<span
						key={seed}
						className="wz-member"
						data-bubble={ownBubble(seed)}
						style={
							{
								"--x": `${x.toFixed(1)}px`,
								"--y": `${y.toFixed(1)}px`,
								"--size": `${size}px`,
								"--late": `${Math.round(180 + (1 - depth) * 260 + index * 30)}ms`,
								"--float": `${(7.2 + ((index * 1.7) % 3.4)).toFixed(1)}s`,
								"--float-at": `${(-index * 1.9).toFixed(1)}s`,
							} as CSSProperties
						}
					>
						<span className="wz-member-float">
							<span className="wz-member-face">{face ? <img src={face} alt="" draggable={false} /> : null}</span>
						</span>
					</span>
				);
			})}
			<LiveMark width={156} className="wz-gathering-mark" />
		</div>
	);
}

/**
 * The faces the desk draws for `seeds` (`avatar.preview`), asked once the
 * socket is open: the greeting comes up with the window, before the wire
 * has dialled. A face not drawn yet, or that cannot be, keeps its place as
 * its bubble's disc.
 */
function useDrawnFaces(seeds: readonly string[]): Map<string, string> {
	const [faces, setFaces] = useState<Map<string, string>>(new Map());
	const [connection, setConnection] = useState<Connection>("connecting");
	useEffect(() => wire.onConnection(setConnection), []);
	// biome-ignore lint/correctness/useExhaustiveDependencies: the seeds are a constant cast; asked again only when the socket comes back.
	useEffect(() => {
		if (connection !== "open") return;
		let gone = false;
		for (const seed of seeds) {
			if (faces.has(seed)) continue;
			wire.command("avatar.preview", { seed }).then(
				({ svg }) => {
					if (!gone) setFaces((was) => new Map(was).set(seed, `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`));
				},
				() => {},
			);
		}
		return () => {
			gone = true;
		};
	}, [connection]);
	return faces;
}

/* ------------------------------------------------------------------- B */

/** Three soft lights drifting on slow, unequal loops, so the ground never repeats in step. */
function Aurora(): ReactNode {
	return (
		<>
			<span className="wz-light" data-light="1" />
			<span className="wz-light" data-light="2" />
			<span className="wz-light" data-light="3" />
		</>
	);
}

/* ------------------------------------------------------------------- C */

/** The mark as the horizon: huge, sunk to below its pupils in the pane's foot, looking up. */
function Horizon(): ReactNode {
	return (
		<>
			<span className="wz-sky" />
			<span className="wz-rise">
				<LiveMark width="100%" blink gaze={3.2} />
			</span>
			<span className="wz-water" />
			<span className="wz-ripple" style={{ "--wide": 1.14, "--fade": 0.7 } as CSSProperties} />
			<span className="wz-ripple" style={{ "--wide": 1.34, "--fade": 0.35 } as CSSProperties} />
		</>
	);
}
