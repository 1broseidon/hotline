import { type ReactNode, type SyntheticEvent, useEffect, useState } from "react";
import { createPortal } from "react-dom";
import type { Attachment } from "../generated/contract";
import type { Sent } from "../serverFiles";
import { readWhole, TooLarge } from "../sentRead";
import { sizeText } from "../sizes";
import { ViewerBar } from "../ui/Viewer";
import { wire } from "../wire";

/**
 * The most of a picture, video or sound file read to show it in the window.
 * It is the most the desk keeps of any file a teammate sends (sent.rs,
 * MAX_BYTES), so every file a desk of today sends opens here; a desk that
 * one day keeps more has its larger files saved instead of read whole into
 * the window over the link, 512 KB a part.
 */
export const MEDIA_BYTES = 25 * 1024 * 1024;

/** What a picture, video or sound file is drawn as, and the type its bytes are given in the window. */
export type Media = { kind: "picture" | "video" | "audio"; type: string; label: string };

/**
 * The types the window draws, by name ending, each with the one type its
 * bytes are given. Nothing else is: the type a desk names is only matched
 * against this list, never handed on, so no file reaches the window as a
 * page or a script. An SVG is drawn only as a picture (`<img>`), where it
 * runs nothing and loads nothing.
 */
const MEDIA: Record<string, Media> = {
	png: { kind: "picture", type: "image/png", label: "PNG picture" },
	jpg: { kind: "picture", type: "image/jpeg", label: "JPEG picture" },
	jpeg: { kind: "picture", type: "image/jpeg", label: "JPEG picture" },
	gif: { kind: "picture", type: "image/gif", label: "GIF picture" },
	webp: { kind: "picture", type: "image/webp", label: "WebP picture" },
	heic: { kind: "picture", type: "image/heic", label: "HEIC picture" },
	heif: { kind: "picture", type: "image/heif", label: "HEIF picture" },
	svg: { kind: "picture", type: "image/svg+xml", label: "SVG picture" },
	mp4: { kind: "video", type: "video/mp4", label: "MP4 video" },
	m4v: { kind: "video", type: "video/x-m4v", label: "M4V video" },
	mov: { kind: "video", type: "video/quicktime", label: "MOV video" },
	webm: { kind: "video", type: "video/webm", label: "WebM video" },
	mp3: { kind: "audio", type: "audio/mpeg", label: "MP3 audio" },
	m4a: { kind: "audio", type: "audio/mp4", label: "M4A audio" },
	wav: { kind: "audio", type: "audio/wav", label: "WAV audio" },
	aac: { kind: "audio", type: "audio/aac", label: "AAC audio" },
	ogg: { kind: "audio", type: "audio/ogg", label: "Ogg audio" },
	oga: { kind: "audio", type: "audio/ogg", label: "Ogg audio" },
};

/** The types a desk names these files with (mime_guess, and the bytes for a picture), to their ending in `MEDIA`. */
const NAMED: Record<string, string> = {
	"image/png": "png",
	"image/jpeg": "jpg",
	"image/gif": "gif",
	"image/webp": "webp",
	"image/heic": "heic",
	"image/heif": "heif",
	"image/svg+xml": "svg",
	"video/mp4": "mp4",
	"video/x-m4v": "m4v",
	"video/quicktime": "mov",
	"video/webm": "webm",
	"audio/mpeg": "mp3",
	"audio/mp3": "mp3",
	"audio/mp4": "m4a",
	"audio/m4a": "m4a",
	"audio/x-m4a": "m4a",
	"audio/wav": "wav",
	"audio/x-wav": "wav",
	"audio/wave": "wav",
	"audio/aac": "aac",
	"audio/x-aac": "aac",
	"audio/ogg": "ogg",
};

/**
 * Types that say nothing about what a file is, so its name decides: none
 * given, the desk's "not text, nothing more known", and the text types an
 * SVG gets, since the desk calls a file text by its bytes and an SVG is
 * text.
 */
const UNSAID = new Set(["", "application/octet-stream", "text/plain", "text/xml", "application/xml"]);

/**
 * Whether a teammate's file is a picture, a video or a sound the window
 * shows, by its type when the desk named one this list knows, else by its
 * name's ending in any case when the type says nothing. A picture the desk
 * made a picture (`kind: "image"`) is drawn in the conversation, not here.
 * Text types other than those an SVG gets, and a web page above all, are
 * never media whatever the name says.
 */
export function mediaOf(file: Pick<Attachment, "kind" | "name" | "mimeType">): Media | null {
	if (file.kind === "image") return null;
	const type = (file.mimeType ?? "").toLowerCase().split(";")[0]!.trim();
	const named = NAMED[type];
	if (named !== undefined) return MEDIA[named]!;
	if (!UNSAID.has(type)) return null;
	const dot = file.name.lastIndexOf(".");
	const ending = dot > 0 ? file.name.slice(dot + 1).toLowerCase() : "";
	const media = MEDIA[ending];
	// Text that is not an SVG is text, whatever it is called.
	if (media === undefined || (type.length > 0 && type !== "application/octet-stream" && ending !== "svg")) return null;
	return media;
}

/** Whether a file is too large to read whole into the window, by its size when the desk gave one. */
export function tooLargeToShow(size: number | undefined): boolean {
	return size !== undefined && size > MEDIA_BYTES;
}

/**
 * The whole file read from the desk a part at a time (readWhole: a desk
 * that skips, repeats, grows or cuts short a file is refused), as one Blob
 * of the list's own type for it. `gone` stops it between parts once the
 * viewer is closed; `onProgress` hears how far it is.
 */
async function readMedia(sent: Sent, media: Media, gone: () => boolean, onProgress: (fraction: number) => void): Promise<Blob | null> {
	const { personaId, eventId, index } = sent;
	const whole = await readWhole((offset) => wire.command("file.read", { personaId, eventId, index, offset }), { cap: MEDIA_BYTES, gone, onProgress });
	return whole === null ? null : new Blob(whole.parts, { type: media.type });
}

type Shown = { phase: "reading"; progress: number } | { phase: "ready"; url: string } | { phase: "large" } | { phase: "failed"; reason: string } | { phase: "unplayable" };

/** What the stage says in place of a file it is not drawing, in the words the window says them elsewhere. */
function noteOf(shown: Shown, file: Attachment, media: Media): string | null {
	if (shown.phase === "reading") return shown.progress > 0 && shown.progress < 1 ? `Reading file… ${Math.round(shown.progress * 100)}%` : "Reading file…";
	if (shown.phase === "large") return `${file.name} is too large to show here. Save it to open it in another app.`;
	if (shown.phase === "failed") return shown.reason;
	if (shown.phase === "unplayable") {
		const what = media.kind === "picture" ? "picture could not be shown" : media.kind === "video" ? "video could not be played" : "sound could not be played";
		return `This ${what} here. Save it to open it in another app.`;
	}
	return null;
}

/**
 * What keeps the file in the viewer: it cannot be dragged out as its blob
 * URL, and it has no system menu, whose Open in New Window or Download
 * would take that URL out of the viewer, as the window has none on its
 * chrome (App.tsx). The band's Save is the way to keep it. Each of the
 * picture, the video and the sound is drawn `draggable={false}` with it.
 */
const keptIn = (event: SyntheticEvent) => event.preventDefault();

/** The engine's controls with no Download or cast of their own (a video has no picture-in-picture either): the band's Save keeps the file. */
const CONTROLS_LIST = "nodownload noremoteplayback";

/**
 * A picture, video or sound file a teammate sent, opened over the window as
 * a picture is (ui/Viewer.tsx): the band with its name, kind and size and
 * the keys to save it, and the file on the stage under it, fitted to the
 * window and never drawn past its own size. A video and a sound have the
 * engine's own controls and start only when played; a video loads ahead
 * from the bytes already here, so its first frame stands in its place. The
 * file is read whole from the desk while the stage says how far, given the
 * list's type (`mediaOf`) and let go when the viewer closes. A file past `MEDIA_BYTES`
 * is not read, a read that fails says why, and one the engine cannot draw
 * says so; the band's Save is the way on from each.
 */
export function MediaPreview({ sent, media, actions, onClose }: { sent: Sent; media: Media; actions: ReactNode; onClose(): void }) {
	const { file } = sent;
	const [shown, setShown] = useState<Shown>(() => (tooLargeToShow(file.size) ? { phase: "large" } : { phase: "reading", progress: 0 }));
	const [actual, setActual] = useState(false);
	const large = shown.phase === "large";
	// biome-ignore lint/correctness/useExhaustiveDependencies: one file, read once for as long as it is open; `sent` and `media` do not change under it.
	useEffect(() => {
		if (large) return;
		let gone = false;
		let url: string | null = null;
		readMedia(sent, media, () => gone, (progress) => {
			if (!gone) setShown({ phase: "reading", progress });
		}).then(
			(blob) => {
				if (gone || blob === null) return;
				url = URL.createObjectURL(blob);
				setShown({ phase: "ready", url });
			},
			(failure: unknown) => {
				if (gone) return;
				if (failure instanceof TooLarge) return setShown({ phase: "large" });
				const said = failure instanceof Error ? failure.message : String(failure);
				setShown({ phase: "failed", reason: said ? `${file.name} could not be read. ${said}` : `${file.name} could not be read.` });
			},
		);
		return () => {
			gone = true;
			if (url !== null) URL.revokeObjectURL(url);
		};
	}, [large]);
	useEffect(() => {
		const close = (event: KeyboardEvent) => {
			if (event.key !== "Escape") return;
			event.stopPropagation();
			onClose();
		};
		window.addEventListener("keydown", close, true);
		return () => window.removeEventListener("keydown", close, true);
	}, [onClose]);
	const fact = [file.name, media.label, file.size !== undefined ? sizeText(file.size) : null].filter(Boolean).join(" · ");
	const unplayable = () => setShown({ phase: "unplayable" });
	const note = noteOf(shown, file, media);
	return createPortal(
		// biome-ignore lint/a11y/useKeyWithClickEvents: a press beside the file is the pointer's way out; the keyboard's is Escape or Back.
		<div
			className="viewer"
			role="dialog"
			aria-modal="true"
			aria-label={file.name}
			data-media={media.kind}
			onClick={(event) => {
				if (event.target === event.currentTarget) onClose();
			}}
		>
			<ViewerBar fact={fact} onClose={onClose}>
				{actions}
			</ViewerBar>
			{/* biome-ignore lint/a11y/noStaticElementInteractions lint/a11y/useKeyWithClickEvents: a press beside the file is the pointer's way out; the keyboard's is Escape or Back. */}
			<div
				className={`viewer-stage ${actual ? "viewer-actual" : ""}`}
				onClick={(event) => {
					if (event.target === event.currentTarget) onClose();
				}}
			>
				{shown.phase === "ready" && media.kind === "picture" && (
					// biome-ignore lint/a11y/useKeyWithClickEvents: its own size is the pointer's look closer, as in the picture viewer (ui/Viewer.tsx); the picture fitted is all of it.
					<img src={shown.url} alt={file.name} draggable={false} onDragStart={keptIn} onContextMenu={keptIn} title={actual ? "Fit to the window" : "Show at full size"} onClick={() => setActual((was) => !was)} onError={unplayable} />
				)}
				{shown.phase === "ready" && media.kind === "video" && (
					// biome-ignore lint/a11y/useMediaCaption: a teammate's video comes with no captions to give it.
					<video className="viewer-video" src={shown.url} controls controlsList={CONTROLS_LIST} disablePictureInPicture draggable={false} onDragStart={keptIn} onContextMenu={keptIn} playsInline preload="auto" aria-label={file.name} onError={unplayable} />
				)}
				{shown.phase === "ready" && media.kind === "audio" && (
					// biome-ignore lint/a11y/useMediaCaption: a teammate's sound comes with no captions to give it.
					<audio className="viewer-sound" src={shown.url} controls controlsList={CONTROLS_LIST} draggable={false} onDragStart={keptIn} onContextMenu={keptIn} preload="metadata" aria-label={file.name} onError={unplayable} />
				)}
				{note !== null && (
					<p className="viewer-note" role={shown.phase === "reading" ? "status" : "alert"}>
						{note}
					</p>
				)}
			</div>
		</div>,
		document.body,
	);
}
