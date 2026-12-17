import { type ReactNode, useEffect, useState } from "react";
import type { Attachment, FileChunk } from "../generated/contract";
import { FolderIcon, OpenOutsideIcon, ProgressRing, SaveIcon } from "../icons";
import { openSentFile } from "../native";
import { onServer, openSent, type Progress, revealLabel, saveSent, showPath, type Sent } from "../serverFiles";
import { sizeText } from "../sizes";
import { Viewer } from "../ui/Viewer";
import { wire } from "../wire";
import { bytesOf, MediaPreview, mediaOf } from "./SentMedia";
import { SentPreview, isMarkdown, opensIn } from "./SentPreview";

/** One file a message carried: the message, its place in it, and the file. */
export type SentItem = { eventId: string; index: number; file: Attachment };

/**
 * The files that came with one turn, drawn as a messages app draws them:
 * pictures as themselves, one capped with its name and size under it, or
 * several in a strip; any other file a one-line row in one block, whose head
 * counts them, sums their size and saves them all.
 *
 * A teammate's file is read over the wire by its message, the way a phone
 * reads it, and nothing opens on its own: a picture opens in the window's own
 * viewer when pressed, a picture, video or sound sent as a file in the
 * window's media viewer (SentMedia.tsx), text in the window's preview, and a PDF, a web page
 * or a Word, Excel or PowerPoint file in its own app outside Hotline (a page
 * in the default browser), which its Open
 * key's arrow says; anything else has no Open (`opensIn`). Any of them can
 * be saved where the person chooses or shown in its folder. On a desk on a
 * server the file is brought down to open or save it, and its folder is the
 * server's (serverFiles.ts).
 *
 * Yours (`mine`) is read back from the copy the desk kept when it was sent,
 * at the phone's size, and full size on a press; a file that is not a
 * picture opens from where it was on this computer, since the desk keeps no
 * copy of it, so a desk on a server has nothing to open.
 */
export function SentFiles({ personaId, items, mine = false }: { personaId: string; items: SentItem[]; mine?: boolean }) {
	const pictures = items.filter((item) => item.file.kind === "image");
	const files = items.filter((item) => item.file.kind !== "image");
	return (
		<>
			{pictures.length === 1 && <Picture personaId={personaId} item={pictures[0]!} mine={mine} />}
			{pictures.length > 1 && <PictureStrip personaId={personaId} items={pictures} mine={mine} />}
			{files.length > 0 && <FileBlock personaId={personaId} items={files} mine={mine} />}
		</>
	);
}

/**
 * How a file opens when pressed away from its message (the menu's Files and
 * links), as its message's own key opens it: a picture in the window's
 * viewer (`picture`), a picture, video or sound sent as a file in the
 * window's media viewer (`media`), text in the window's preview (`viewer`), a PDF or the
 * like in its own app (`outside`), and a file you sent from where it was on
 * this computer (`own`). Null when its message has no Open for it: a file
 * you sent on a desk on another computer, or one no viewer reads.
 */
export function openWayOf(file: Attachment, mine: boolean): "picture" | "media" | "viewer" | "outside" | "own" | null {
	if (file.kind === "image") return "picture";
	if (mine) return onServer() ? null : "own";
	return opensIn(file);
}

/**
 * Opens a file the way its message does (`openWayOf`): what opens in the
 * window is drawn here until it is closed, and what opens outside is handed
 * on at once, a refusal said through `onRefused`.
 */
export function SentOpened({ personaId, item, mine, onClose, onRefused }: { personaId: string; item: SentItem; mine: boolean; onClose(): void; onRefused(said: string): void }) {
	const way = openWayOf(item.file, mine);
	const outside = way === "outside" || way === "own";
	// biome-ignore lint/correctness/useExhaustiveDependencies: one file, opened once, as it is pressed.
	useEffect(() => {
		if (!outside) return;
		(way === "own" ? openSentFile(item.file.path) : openSent({ personaId, ...item })).catch((failed: unknown) => onRefused(failed instanceof Error ? failed.message : String(failed)));
		onClose();
	}, []);
	const [error, act] = useRefusal();
	if (way === "picture") return <PictureOpened personaId={personaId} item={item} mine={mine} onClose={onClose} onRefused={onRefused} />;
	if (way !== "viewer" && way !== "media") return null;
	const sent = { personaId, ...item };
	return (
		<Previewed
			sent={sent}
			actions={
				<>
					<SentKeys sent={sent} onSave={(one) => act(() => saveSent(one))} />
					{error !== null && <span className="sent-error">{error}</span>}
				</>
			}
			onClose={onClose}
		/>
	);
}

/** A teammate's file opened in the window: a picture, video or sound in the media viewer, text in the preview. */
function Previewed({ sent, actions, onClose }: { sent: Sent; actions: ReactNode; onClose(): void }) {
	const media = mediaOf(sent.file);
	if (media !== null) return <MediaPreview sent={sent} media={media} actions={actions} onClose={onClose} />;
	return <SentPreview sent={sent} actions={actions} onClose={onClose} />;
}

/** A picture opened full size, once the conversation's size of it is read to show first. */
function PictureOpened({ personaId, item, mine, onClose, onRefused }: { personaId: string; item: SentItem; mine: boolean; onClose(): void; onRefused(said: string): void }) {
	const url = usePicture(personaId, item, mine);
	// biome-ignore lint/correctness/useExhaustiveDependencies: said once, when the read fails.
	useEffect(() => {
		if (url !== null) return;
		onRefused(`${item.file.name} could not be read.`);
		onClose();
	}, [url]);
	if (typeof url !== "string") return null;
	return <PictureViewer personaId={personaId} item={item} mine={mine} preview={url} onClose={onClose} />;
}

/** "PDF", "HTML", "MD": what kind of file a row is, from its name, in a few letters. */
function markOf(file: Attachment): string {
	if (file.mimeType === "application/pdf") return "PDF";
	if (isMarkdown(file)) return "MD";
	const dot = file.name.lastIndexOf(".");
	return dot > 0 && dot < file.name.length - 1 ? file.name.slice(dot + 1, dot + 5).toUpperCase() : "FILE";
}

/** What a row says at its end: whether the teammate made or changed the file, and its size. */
function factsOf(file: Attachment): string {
	const made = file.created === undefined ? undefined : file.created ? "Created" : "Edited";
	return [made, file.size !== undefined ? sizeText(file.size) : undefined].filter((part) => part !== undefined).join(" · ");
}

/** What went wrong with the last press, said under the block. */
function useRefusal(): [string | null, (work: () => Promise<unknown>) => void] {
	const [error, setError] = useState<string | null>(null);
	const act = (work: () => Promise<unknown>) => {
		setError(null);
		work().catch((failed: unknown) => setError(failed instanceof Error ? failed.message : String(failed)));
	};
	return [error, act];
}

/**
 * Files that are not pictures, one row each: a type mark, the name and the
 * size. A row's keys show where the size was on hover or keyboard focus, so
 * a column of files reads as a list and not as a form. Several have a head:
 * how many, their size together, and Save all, which asks where to put each
 * in turn and stops when a dialog is dismissed.
 */
function FileBlock({ personaId, items, mine }: { personaId: string; items: SentItem[]; mine: boolean }) {
	const [error, act] = useRefusal();
	const [previewing, setPreviewing] = useState<Sent | null>(null);
	/* A file coming down from a desk on another computer fills a ring where its mark stands, the
	 * menu's download ring (ProgressRing), from its first chunk to its last; nothing on this desk. */
	const [down, setDown] = useState<{ key: string; value: number } | null>(null);
	const sent = (item: SentItem): Sent => ({ personaId, ...item });
	const keyOf = (item: { eventId: string; index: number }) => `${item.eventId}/${item.index}`;
	const fill = (key: string): Progress => (done, whole) => setDown({ key, value: whole > 0 ? done / whole : 1 });
	const landed = (key: string) => setDown((was) => (was?.key === key ? null : was));
	/** Brings one file down, opened or saved, with its ring filling as it comes. */
	const bring = <T,>(one: Sent, work: (progress: Progress) => Promise<T>): Promise<T> => {
		const key = keyOf(one);
		return work(fill(key)).finally(() => landed(key));
	};
	const sizes = items.map((item) => item.file.size);
	const total = sizes.every((size) => size !== undefined) ? sizeText(sizes.reduce<number>((sum, size) => sum + size!, 0)) : undefined;
	const count = `${items.length} files`;
	const saveAll = async () => {
		for (const item of items) if ((await bring(sent(item), (progress) => saveSent(sent(item), progress))) === null) return;
	};
	const save = (one: Sent) => act(() => bring(one, (progress) => saveSent(one, progress)));
	return (
		<section className="file-block" aria-label={items.length === 1 ? items[0]!.file.name : count}>
			{items.length > 1 && (
				<div className="file-block-head">
					<span className="line-label">
						{count}
						{total !== undefined && (
							<>
								{" · "}
								<b>{total}</b>
							</>
						)}
					</span>
					{!mine && (
						<button type="button" className="line-key" onClick={() => act(saveAll)}>
							<SaveIcon />
							Save all
						</button>
					)}
				</div>
			)}
			{items.map((item) => (
				<div key={`${item.eventId}/${item.index}`} className="file-line" aria-busy={down?.key === keyOf(item) ? true : undefined}>
					<span className="file-mark" aria-hidden="true">
						{down?.key === keyOf(item) ? <ProgressRing value={down.value} /> : markOf(item.file)}
					</span>
					<span className="file-name">{item.file.name}</span>
					<span className="file-end">
						<span className="file-size">{factsOf(item.file)}</span>
						<span className="file-keys">
							{mine ? (
								!onServer() && (
									<button type="button" className="line-key" onClick={() => act(() => openSentFile(item.file.path))}>
										Open
									</button>
								)
							) : (
								<>
									{opensIn(item.file) === "outside" && (
										<button type="button" className="line-key" title="Opens outside Hotline" onClick={() => act(() => bring(sent(item), (progress) => openSent(sent(item), progress)))}>
											<OpenOutsideIcon />
											Open
										</button>
									)}
									{(opensIn(item.file) === "viewer" || opensIn(item.file) === "media") && (
										<button type="button" className="line-key" onClick={() => setPreviewing(sent(item))}>
											Open
										</button>
									)}
									<SentKeys sent={sent(item)} onSave={save} />
								</>
							)}
						</span>
					</span>
				</div>
			))}
			{error !== null && <p className="sent-error">{error}</p>}
			{previewing !== null && (
				<Previewed
					sent={previewing}
					actions={
						<>
							<SentKeys sent={previewing} onSave={save} />
							{error !== null && <span className="sent-error">{error}</span>}
						</>
					}
					onClose={() => setPreviewing(null)}
				/>
			)}
		</section>
	);
}

/** Save and Show in folder, on a row and over the viewer. */
function SentKeys({ sent, onSave }: { sent: Sent; onSave(sent: Sent): void }) {
	return (
		<>
			<button type="button" className="line-key" onClick={() => onSave(sent)}>
				<SaveIcon />
				Save
			</button>
			<button
				type="button"
				className="line-key"
				title={onServer() ? revealLabel() : "Show in folder"}
				aria-label={onServer() ? revealLabel() : "Show in folder"}
				onClick={() => showPath(sent.file.path)}
			>
				<FolderIcon />
			</button>
		</>
	);
}

/** The longer side a picture you sent is read back at: the phone's size for it. */
const OWN_PICTURE_EDGE = 1280;

/** A picture's URL to draw it in the conversation: yours at the phone's size, once the desk knows its message. */
function usePicture(personaId: string, item: SentItem, mine: boolean): string | null | undefined {
	return useSentFile(personaId, item.eventId, item.index, mine ? OWN_PICTURE_EDGE : undefined, !mine || !item.eventId.startsWith("saying:"));
}

/**
 * One picture, at most a little over a phone's width and 260px tall, cropped
 * from the top when it is taller, with its name and size under it. Its place
 * is held at its own shape until it arrives; pressed, it opens full size.
 */
function Picture({ personaId, item, mine }: { personaId: string; item: SentItem; mine: boolean }) {
	const url = usePicture(personaId, item, mine);
	const [viewing, setViewing] = useState(false);
	const { file } = item;
	const frame = {
		aspectRatio: file.width !== undefined && file.height !== undefined ? `${file.width} / ${file.height}` : "4 / 3",
		...(file.width !== undefined ? { width: `min(${file.width}px, 320px)` } : {}),
	};
	if (url === null && mine) {
		return (
			<span className="chip max-w-full pr-2">
				<span className="chip-name">{file.name}</span>
			</span>
		);
	}
	if (url === null) return <p className="sent-missing">{`${file.name} could not be read.`}</p>;
	return (
		<figure className="picture" data-mine={mine || undefined}>
			{url === undefined ? (
				<div className="picture-frame sent-placeholder" style={frame} />
			) : (
				<button type="button" className="picture-frame picture-open" style={frame} title="Open full size" onClick={() => setViewing(true)}>
					<img decoding="async" src={url} alt={file.name} />
				</button>
			)}
			<figcaption className="picture-caption">
				<span className="chip-name">{file.name}</span>
				{file.size !== undefined && <span className="shrink-0"> · {sizeText(file.size)}</span>}
			</figcaption>
			{viewing && url !== undefined && <PictureViewer personaId={personaId} item={item} mine={mine} preview={url} onClose={() => setViewing(false)} />}
		</figure>
	);
}

/** How many pictures a strip shows before its last tile counts the rest. */
const STRIP = 3;

/**
 * Several pictures from one turn, side by side in one shape with its outer
 * corners rounded alike. Past three, the last tile says how many more, and
 * pressing it lays them all out; any other tile opens its picture full size.
 */
function PictureStrip({ personaId, items, mine }: { personaId: string; items: SentItem[]; mine: boolean }) {
	const [all, setAll] = useState(false);
	const shown = all ? items : items.slice(0, STRIP);
	const more = items.length - shown.length;
	return (
		<section className="picture-strip" data-tiles={all ? "all" : shown.length} data-mine={mine || undefined} aria-label={`${items.length} pictures`}>
			{shown.map((item, at) => (
				<PictureTile
					key={`${item.eventId}/${item.index}`}
					personaId={personaId}
					item={item}
					mine={mine}
					{...(at === shown.length - 1 && more > 0 ? { more, onMore: () => setAll(true) } : {})}
				/>
			))}
		</section>
	);
}

function PictureTile({ personaId, item, mine, more, onMore }: { personaId: string; item: SentItem; mine: boolean; more?: number; onMore?(): void }) {
	const url = usePicture(personaId, item, mine);
	const [viewing, setViewing] = useState(false);
	const ready = typeof url === "string";
	// The count of the rest works before its picture arrives; a picture opens once it has.
	return (
		<>
			<button
				type="button"
				className={`picture-tile ${ready ? "picture-open" : "sent-placeholder"}`}
				disabled={more === undefined && !ready}
				aria-label={more !== undefined ? `Show ${more} more` : url === null ? `${item.file.name} could not be read` : item.file.name}
				title={more !== undefined ? "Show all" : ready ? "Open full size" : undefined}
				onClick={() => (onMore !== undefined ? onMore() : setViewing(true))}
			>
				{ready && <img decoding="async" src={url} alt="" />}
				{more !== undefined && (
					<span className="picture-more">
						<span>+{more}</span>
					</span>
				)}
			</button>
			{viewing && ready && <PictureViewer personaId={personaId} item={item} mine={mine} preview={url} onClose={() => setViewing(false)} />}
		</>
	);
}

/**
 * Full size in the window's viewer. Yours is shown at the bubble's size until
 * the whole picture is read; a teammate's was read whole, and carries Save and
 * Show in folder over it.
 */
function PictureViewer({ personaId, item, mine, preview, onClose }: { personaId: string; item: SentItem; mine: boolean; preview: string; onClose(): void }) {
	const full = useSentFile(personaId, item.eventId, item.index, undefined, mine);
	const [error, act] = useRefusal();
	const fact = [item.file.name, item.file.size !== undefined ? sizeText(item.file.size) : null].filter(Boolean).join(" · ");
	if (mine) return <Viewer src={full ?? preview} alt={item.file.name} fact={fact} onClose={onClose} />;
	return (
		<Viewer
			src={preview}
			alt={item.file.name}
			fact={fact}
			onClose={onClose}
			actions={
				<>
					<SentKeys sent={{ personaId, ...item }} onSave={(one) => act(() => saveSent(one))} />
					{error !== null && <span className="sent-error">{error}</span>}
				</>
			}
		/>
	);
}

/** How many pictures stay readable after their bubble leaves the screen. */
const KEPT = 48;
const pictures = new Map<string, { read: Promise<string>; url?: string }>();

const pictureKey = (personaId: string, eventId: string, index: number, edge?: number) => `${personaId}/${eventId}/${index}/${edge ?? "full"}`;

/**
 * The file's bytes as a URL the page can draw, read a part at a time. A sent
 * file never changes, so it is read once and the URL kept: switching back to a
 * teammate draws their pictures at once, and a URL is only let go when it is
 * the least recently asked for. A failed read is forgotten, so the next ask
 * tries again. A computer capture the desk kept is read the same way, by its
 * line (transcript/ComputerFrame.tsx).
 */
export function sentUrl(personaId: string, eventId: string, index: number, edge?: number): Promise<string> {
	const key = pictureKey(personaId, eventId, index, edge);
	const known = pictures.get(key);
	if (known !== undefined) {
		pictures.delete(key);
		pictures.set(key, known);
		return known.read;
	}
	const kept: { read: Promise<string>; url?: string } = { read: readSent(personaId, eventId, index, edge) };
	pictures.set(key, kept);
	kept.read.then(
		(url) => {
			kept.url = url;
		},
		() => {
			if (pictures.get(key) === kept) pictures.delete(key);
		},
	);
	if (pictures.size > KEPT) {
		const oldest = pictures.keys().next().value as string;
		const gone = pictures.get(oldest);
		pictures.delete(oldest);
		void gone?.read.then((url) => URL.revokeObjectURL(url), () => {});
	}
	return kept.read;
}

async function readSent(personaId: string, eventId: string, index: number, edge?: number): Promise<string> {
	const parts: Uint8Array<ArrayBuffer>[] = [];
	let type = "";
	let offset: number | undefined = 0;
	while (offset !== undefined) {
		const chunk: FileChunk = await wire.command("file.read", { personaId, eventId, index, offset, ...(edge !== undefined ? { size: edge } : {}) });
		type = chunk.mimeType;
		parts.push(await bytesOf(chunk.data));
		offset = chunk.next;
	}
	return URL.createObjectURL(new Blob(parts, { type }));
}

function useSentFile(personaId: string, eventId: string, index: number, edge?: number, ready = true): string | null | undefined {
	// A file already read is drawn in the render that asks for it: a row
	// that comes back into the page shows its picture, not a placeholder.
	const [url, setUrl] = useState<string | null | undefined>(() => (ready ? pictures.get(pictureKey(personaId, eventId, index, edge))?.url : undefined));
	useEffect(() => {
		if (!ready) return;
		let gone = false;
		sentUrl(personaId, eventId, index, edge).then(
			(made) => {
				if (!gone) setUrl(made);
			},
			() => {
				if (!gone) setUrl(null);
			},
		);
		return () => {
			gone = true;
		};
	}, [personaId, eventId, index, edge, ready]);
	return url;
}
