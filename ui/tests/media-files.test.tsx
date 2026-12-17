import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test";
import type { Root } from "react-dom/client";
import type { Attachment } from "../src/generated/contract";
import { installDom } from "./dom";

// A picture, video or sound a teammate sent as a file opens in the window
// (SentMedia.tsx): by an allow-list of types, never by the type a desk
// serves, read whole from the desk up to the most a desk keeps, and let go
// when it is closed.

type SentMedia = typeof import("../src/components/SentMedia");
let mediaOf: SentMedia["mediaOf"];
let tooLargeToShow: SentMedia["tooLargeToShow"];
let MEDIA_BYTES: number;
let opensIn: typeof import("../src/components/SentPreview").opensIn;

const file = (name: string, mimeType?: string, size?: number): Attachment => ({
	kind: "file",
	name,
	path: `/files/ada/e1/${name}`,
	...(mimeType !== undefined ? { mimeType } : {}),
	...(size !== undefined ? { size } : {}),
});

describe("which files are a picture, a video or a sound", () => {
	test("by the type the desk named, from the list alone", () => {
		expect(mediaOf(file("clip.mp4", "video/mp4"))).toMatchObject({ kind: "video", type: "video/mp4" });
		expect(mediaOf(file("clip", "video/quicktime"))).toMatchObject({ kind: "video", type: "video/quicktime" });
		expect(mediaOf(file("song", "audio/mpeg"))).toMatchObject({ kind: "audio", type: "audio/mpeg" });
		expect(mediaOf(file("memo.m4a", "audio/m4a"))).toMatchObject({ kind: "audio", type: "audio/mp4" });
		expect(mediaOf(file("big.png", "image/png"))).toMatchObject({ kind: "picture", type: "image/png" });
		expect(mediaOf(file("photo.heic", "image/heic"))).toMatchObject({ kind: "picture", type: "image/heic" });
		expect(mediaOf(file("x", "Video/MP4; codecs=avc1"))).toMatchObject({ kind: "video", type: "video/mp4" });
	});

	test("by its name's ending, in any case, when the type says nothing", () => {
		expect(mediaOf(file("CLIP.MOV"))).toMatchObject({ kind: "video", type: "video/quicktime" });
		expect(mediaOf(file("talk.WebM", "application/octet-stream"))).toMatchObject({ kind: "video", type: "video/webm" });
		expect(mediaOf(file("beep.Wav", ""))).toMatchObject({ kind: "audio", type: "audio/wav" });
		expect(mediaOf(file("a.m4v"))).toMatchObject({ kind: "video", type: "video/x-m4v" });
		expect(mediaOf(file("a.aac"))).toMatchObject({ kind: "audio" });
		expect(mediaOf(file("a.ogg"))).toMatchObject({ kind: "audio", type: "audio/ogg" });
		expect(mediaOf(file("a.gif"))).toMatchObject({ kind: "picture", type: "image/gif" });
		expect(mediaOf(file("a.jpeg"))).toMatchObject({ kind: "picture", type: "image/jpeg" });
		expect(mediaOf(file("a.webp"))).toMatchObject({ kind: "picture", type: "image/webp" });
	});

	test("an SVG is a picture, though the desk calls it text by its bytes", () => {
		expect(mediaOf(file("chart.svg", "text/plain"))).toMatchObject({ kind: "picture", type: "image/svg+xml" });
		expect(mediaOf(file("chart.SVG", "image/svg+xml"))).toMatchObject({ kind: "picture", type: "image/svg+xml" });
		expect(opensIn(file("chart.svg", "text/plain"))).toBe("media");
	});

	test("text, a web page or anything off the list is never one, whatever it is called", () => {
		expect(mediaOf(file("clip.mp4", "text/html"))).toBeNull();
		expect(mediaOf(file("clip.mp4", "text/plain"))).toBeNull();
		expect(mediaOf(file("page.svg", "text/html"))).toBeNull();
		expect(mediaOf(file("x.mp4", "application/javascript"))).toBeNull();
		expect(mediaOf(file("stream.ts", "video/mp2t"))).toBeNull();
		expect(mediaOf(file("x.avi"))).toBeNull();
		expect(mediaOf(file("mp4"))).toBeNull();
		expect(mediaOf(file(".mp4"))).toBeNull();
		expect(mediaOf(file("notes.zip", "application/zip"))).toBeNull();
		// A picture the desk made a picture is drawn in the conversation.
		expect(mediaOf({ kind: "image", name: "shot.jpg", mimeType: "image/jpeg" })).toBeNull();
	});

	test("it opens in the window, and a PDF, a web page and text still go where they went", () => {
		expect(opensIn(file("clip.mp4", "video/mp4"))).toBe("media");
		expect(opensIn(file("clip.mov"))).toBe("media");
		expect(opensIn(file("song.mp3", "audio/mpeg"))).toBe("media");
		expect(opensIn(file("report.pdf", "application/pdf"))).toBe("outside");
		expect(opensIn(file("page.html", "text/html"))).toBe("outside");
		expect(opensIn(file("page.html"))).toBe("outside");
		expect(opensIn(file("notes.txt", "text/plain"))).toBe("viewer");
		expect(opensIn(file("archive.zip", "application/zip"))).toBeNull();
	});

	test("past the most a desk keeps, it is too large to read into the window", () => {
		expect(MEDIA_BYTES).toBe(25 * 1024 * 1024);
		expect(tooLargeToShow(MEDIA_BYTES)).toBe(false);
		expect(tooLargeToShow(MEDIA_BYTES + 1)).toBe(true);
		expect(tooLargeToShow(undefined)).toBe(false);
	});
});

let act: typeof import("react").act;
let root: Root;
let container: HTMLDivElement;
let teardown: () => Promise<void>;
let urls: Map<string, Blob>;
let revoked: string[];
let restore: () => void;

beforeEach(async () => {
	const installed = installDom({ requestAnimationFrame: () => 0, cancelAnimationFrame: () => {} });
	teardown = installed.teardown;
	urls = new Map();
	revoked = [];
	const make = URL.createObjectURL;
	const revoke = URL.revokeObjectURL;
	URL.createObjectURL = (blob: Blob) => {
		const url = make(blob);
		urls.set(url, blob);
		return url;
	};
	URL.revokeObjectURL = (url: string) => {
		revoked.push(url);
		revoke(url);
	};
	restore = () => {
		URL.createObjectURL = make;
		URL.revokeObjectURL = revoke;
	};
	act = (await import("react")).act;
	({ mediaOf, tooLargeToShow, MEDIA_BYTES } = await import("../src/components/SentMedia"));
	({ opensIn } = await import("../src/components/SentPreview"));
	container = document.createElement("div");
	document.body.append(container);
	root = (await import("react-dom/client")).createRoot(container);
});

afterEach(async () => {
	await act(async () => root.unmount());
	container.remove();
	restore();
	await teardown();
});

/** What the desk answers `file.read` with: these bytes in parts of `part`, served under `served`; every offset asked for is kept. */
async function serve(bytes: Uint8Array, { part = bytes.length, served = "text/html", fail }: { part?: number; served?: string; fail?: string } = {}) {
	const { wire } = await import("../src/wire");
	const offsets: number[] = [];
	spyOn(wire, "command").mockImplementation((async (_cmd: string, params: { offset: number }) => {
		offsets.push(params.offset);
		if (fail !== undefined) throw new Error(fail);
		const end = Math.min(params.offset + part, bytes.length);
		return {
			name: "file",
			mimeType: served,
			size: bytes.length,
			offset: params.offset,
			data: Buffer.from(bytes.slice(params.offset, end)).toString("base64"),
			...(end < bytes.length ? { next: end } : {}),
		};
	}) as unknown as typeof wire.command);
	return offsets;
}

const settle = () => act(async () => new Promise((resolve) => setTimeout(resolve, 0)));

async function open(sent: Attachment) {
	const { MediaPreview, mediaOf } = await import("../src/components/SentMedia");
	const media = mediaOf(sent)!;
	await act(async () => root.render(<MediaPreview sent={{ personaId: "ada", eventId: "e1", index: 0, file: sent }} media={media} actions={null} onClose={() => {}} />));
	await settle();
}

const dialog = () => document.querySelector<HTMLElement>('[role="dialog"]')!;
const fact = () => dialog().querySelector(".open-band-fact")?.textContent;
const note = () => dialog().querySelector(".viewer-note")?.textContent;

describe("a picture, video or sound opens over the window", () => {
	test("a picture is drawn from a URL of the list's type, never the type the desk served", async () => {
		await serve(new TextEncoder().encode("<svg xmlns='http://www.w3.org/2000/svg'/>"), { served: "text/html" });
		await open(file("chart.svg", "text/plain", 42));
		const img = dialog().querySelector("img")!;
		expect(img.getAttribute("alt")).toBe("chart.svg");
		expect(urls.get(img.getAttribute("src")!)?.type).toBe("image/svg+xml");
		// Never inlined into the page: the only SVG in it is the band's icons.
		expect(dialog().querySelector(".viewer-stage svg")).toBeNull();
		expect(fact()).toBe("chart.svg · SVG picture · 42 B");
		expect(note()).toBeUndefined();
	});

	test("a video has the engine's controls, shows its first frame, and never starts on its own", async () => {
		const offsets = await serve(new Uint8Array(1200).fill(7), { part: 512, served: "video/mp4" });
		await open(file("demo.mp4", "video/mp4", 1200));
		expect(offsets).toEqual([0, 512, 1024]);
		const video = dialog().querySelector("video")!;
		expect(video.hasAttribute("controls")).toBe(true);
		expect(video.hasAttribute("autoplay")).toBe(false);
		// Its bytes are already in the window, so loading them costs nothing and draws the first frame.
		expect(video.getAttribute("preload")).toBe("auto");
		const blob = urls.get(video.getAttribute("src")!)!;
		expect(blob.type).toBe("video/mp4");
		expect(blob.size).toBe(1200);
		expect(fact()).toBe("demo.mp4 · MP4 video · 1 KB");
	});

	test("a sound is a small player with the engine's controls", async () => {
		await serve(new Uint8Array(64), { served: "application/octet-stream" });
		await open(file("memo.m4a", "audio/m4a", 64));
		const audio = dialog().querySelector("audio.viewer-sound")!;
		expect(audio.hasAttribute("controls")).toBe(true);
		expect(audio.hasAttribute("autoplay")).toBe(false);
		expect(urls.get(audio.getAttribute("src")!)?.type).toBe("audio/mp4");
	});

	test("while it is read the stage says so, and how far once it is part way", async () => {
		const { wire } = await import("../src/wire");
		let answer: (chunk: unknown) => void = () => {};
		spyOn(wire, "command").mockImplementation((() => new Promise((resolve) => (answer = resolve))) as unknown as typeof wire.command);
		await open(file("demo.mp4", "video/mp4", 1000));
		expect(note()).toBe("Reading file…");
		expect(dialog().querySelector("video")).toBeNull();
		await act(async () => answer({ name: "demo.mp4", mimeType: "video/mp4", size: 1000, offset: 0, data: Buffer.alloc(400).toString("base64"), next: 400 }));
		await settle();
		expect(note()).toBe("Reading file… 40%");
	});

	test("too large to show is said without reading it, and Save is the way on", async () => {
		const offsets = await serve(new Uint8Array(8));
		const { MediaPreview, mediaOf } = await import("../src/components/SentMedia");
		const big = file("long.mov", "video/quicktime", 26 * 1024 * 1024);
		await act(async () =>
			root.render(<MediaPreview sent={{ personaId: "ada", eventId: "e1", index: 0, file: big }} media={mediaOf(big)!} actions={<button type="button">Save</button>} onClose={() => {}} />),
		);
		await settle();
		expect(offsets).toEqual([]);
		expect(note()).toBe("long.mov is too large to show here. Save it to open it in another app.");
		expect([...dialog().querySelectorAll(".open-band button")].map((key) => key.textContent)).toContain("Save");
	});

	test("a desk that answers a larger file than its message said stops being read at once", async () => {
		const offsets = await serve(new Uint8Array(30 * 1024 * 1024), { part: 512 * 1024, served: "video/mp4" });
		await open(file("clip.mp4", "video/mp4"));
		expect(offsets).toEqual([0]);
		expect(note()).toBe("clip.mp4 is too large to show here. Save it to open it in another app.");
	});

	test("a read that fails says why", async () => {
		await serve(new Uint8Array(0), { fail: "That message has no file." });
		await open(file("memo.mp3", "audio/mpeg", 10));
		expect(note()).toBe("memo.mp3 could not be read. That message has no file.");
		expect(dialog().querySelector("audio")).toBeNull();
	});

	test("one the engine cannot draw or play says so", async () => {
		await serve(new Uint8Array(16), { served: "image/heic" });
		await open(file("photo.heic", "image/heic", 16));
		await act(async () => dialog().querySelector("img")!.dispatchEvent(new window.Event("error")));
		expect(note()).toBe("This picture could not be shown here. Save it to open it in another app.");
		expect(dialog().querySelector("img")).toBeNull();
	});

	test("the file stays in the viewer: no link to it, no drag out, no system menu, and controls with no Download", async () => {
		const held = (element: Element) => {
			expect(element.getAttribute("draggable")).toBe("false");
			for (const kind of ["dragstart", "contextmenu"]) {
				const event = new window.Event(kind, { bubbles: true, cancelable: true });
				element.dispatchEvent(event);
				expect(event.defaultPrevented).toBe(true);
			}
		};
		await serve(new Uint8Array(16), { served: "image/png" });
		await open(file("shot.png", "image/png", 16));
		held(dialog().querySelector("img")!);
		expect(dialog().querySelector("a")).toBeNull();
		await act(async () => root.render(null));

		await serve(new Uint8Array(16), { served: "video/mp4" });
		await open(file("demo.mp4", "video/mp4", 16));
		const video = dialog().querySelector("video")!;
		held(video);
		expect(video.hasAttribute("controls")).toBe(true);
		expect(video.getAttribute("controlslist")).toBe("nodownload noremoteplayback");
		expect(video.hasAttribute("disablepictureinpicture")).toBe(true);
		expect(dialog().querySelector("a")).toBeNull();
		await act(async () => root.render(null));

		await serve(new Uint8Array(16), { served: "audio/mpeg" });
		await open(file("memo.mp3", "audio/mpeg", 16));
		const audio = dialog().querySelector("audio")!;
		held(audio);
		expect(audio.hasAttribute("controls")).toBe(true);
		expect(audio.getAttribute("controlslist")).toBe("nodownload noremoteplayback");
		expect(dialog().querySelector("a")).toBeNull();
	});

	test("closed, its URL is let go and no more of it is read", async () => {
		await serve(new Uint8Array(32), { served: "video/webm" });
		await open(file("talk.webm", "video/webm", 32));
		const url = dialog().querySelector("video")!.getAttribute("src")!;
		await act(async () => root.render(null));
		expect(revoked).toContain(url);

		const { wire } = await import("../src/wire");
		let answer: (chunk: unknown) => void = () => {};
		const asked: number[] = [];
		spyOn(wire, "command").mockImplementation(((_cmd: string, params: { offset: number }) => {
			asked.push(params.offset);
			return new Promise((resolve) => (answer = resolve));
		}) as unknown as typeof wire.command);
		await open(file("long.mp4", "video/mp4", 1000));
		await act(async () => root.render(null));
		await act(async () => answer({ name: "long.mp4", mimeType: "video/mp4", size: 1000, offset: 0, data: Buffer.alloc(500).toString("base64"), next: 500 }));
		await settle();
		expect(asked).toEqual([0]);
		expect(urls.size).toBe(1);
	});
});

/**
 * A desk that answers `file.read` as `answer` says for the part it is
 * asked for; every offset asked for is kept.
 */
async function script(answer: (offset: number) => { size: number; offset: number; bytes: number; next?: number }) {
	const { wire } = await import("../src/wire");
	const offsets: number[] = [];
	spyOn(wire, "command").mockImplementation((async (_cmd: string, params: { offset: number }) => {
		const { bytes, ...said } = answer(params.offset);
		offsets.push(params.offset);
		return { name: "clip.mp4", mimeType: "video/mp4", data: Buffer.alloc(bytes, 7).toString("base64"), ...said };
	}) as unknown as typeof wire.command);
	return offsets;
}

/** Nothing the desk sent was kept: no URL made, nothing drawn, and the stage says the read failed. */
function refused(reason: string) {
	expect(urls.size).toBe(0);
	expect(dialog().querySelector("video")).toBeNull();
	expect(note()).toBe(`clip.mp4 could not be read. ${reason}`);
}

describe("a desk that answers a file it does not have", () => {
	const OUT_OF_ORDER = "The desk sent a part of this file out of order.";

	test("whole in several parts, each where the last ended, it is drawn", async () => {
		const offsets = await script((offset) => ({ size: 1300, offset, bytes: Math.min(500, 1300 - offset), ...(offset + 500 < 1300 ? { next: offset + 500 } : {}) }));
		await open(file("clip.mp4", "video/mp4", 1300));
		expect(offsets).toEqual([0, 500, 1000]);
		expect(urls.get(dialog().querySelector("video")!.getAttribute("src")!)?.size).toBe(1300);
	});

	test("a part that repeats one already read is refused", async () => {
		// Asked for 500, it answers the first part again.
		const offsets = await script(() => ({ size: 1000, offset: 0, bytes: 500, next: 500 }));
		await open(file("clip.mp4", "video/mp4", 1000));
		expect(offsets).toEqual([0, 500]);
		refused(OUT_OF_ORDER);
	});

	test("a part that skips ahead of where the last ended is refused", async () => {
		// Its first part brings 500 bytes but says the next starts at 700.
		const offsets = await script((offset) => (offset === 0 ? { size: 1000, offset, bytes: 500, next: 700 } : { size: 1000, offset, bytes: 1000 - offset }));
		await open(file("clip.mp4", "video/mp4", 1000));
		expect(offsets).toEqual([0]);
		refused(OUT_OF_ORDER);
	});

	test("more bytes than the size it gave are refused", async () => {
		const offsets = await script((offset) => ({ size: 600, offset, bytes: 500, ...(offset === 0 ? { next: 500 } : {}) }));
		await open(file("clip.mp4", "video/mp4"));
		expect(offsets).toEqual([0, 500]);
		refused("The desk sent more of this file than it said it has.");
	});

	test("an end before the size it gave is refused", async () => {
		const offsets = await script((offset) => ({ size: 2000, offset, bytes: 500, ...(offset === 0 ? { next: 500 } : {}) }));
		await open(file("clip.mp4", "video/mp4", 2000));
		expect(offsets).toEqual([0, 500]);
		refused("The desk stopped before the end of this file.");
	});

	test("a size that changes part way is refused", async () => {
		const offsets = await script((offset) => (offset === 0 ? { size: 1000, offset, bytes: 500, next: 500 } : { size: 1500, offset, bytes: 1000, next: 1500 }));
		await open(file("clip.mp4", "video/mp4", 1000));
		expect(offsets).toEqual([0, 500]);
		refused(OUT_OF_ORDER);
	});

	test("a size past the most the window reads, given in the first part, reads no further and keeps nothing", async () => {
		const offsets = await script((offset) => ({ size: MEDIA_BYTES + 1, offset, bytes: 512, next: offset + 512 }));
		await open(file("clip.mp4", "video/mp4"));
		expect(offsets).toEqual([0]);
		expect(urls.size).toBe(0);
		expect(note()).toBe("clip.mp4 is too large to show here. Save it to open it in another app.");
	});

	test("an empty part that is not the end is refused, not asked for again and again", async () => {
		const offsets = await script((offset) => ({ size: 1000, offset, bytes: 0, next: offset }));
		await open(file("clip.mp4", "video/mp4", 1000));
		expect(offsets).toEqual([0]);
		refused("The desk stopped before the end of this file.");
	});

	test("a size that is no whole number, or nothing at all, is refused", async () => {
		await script((offset) => ({ size: 12.5, offset, bytes: 12 }));
		await open(file("clip.mp4", "video/mp4"));
		refused(OUT_OF_ORDER);
		await act(async () => root.render(null));
		await script((offset) => ({ size: 0, offset, bytes: 0 }));
		await open(file("clip.mp4", "video/mp4"));
		refused(OUT_OF_ORDER);
	});

	test("a picture or a screen capture in the conversation is read as strictly", async () => {
		await script(() => ({ size: 1000, offset: 0, bytes: 500, next: 500 }));
		const { sentUrl } = await import("../src/components/SentFile");
		await expect(sentUrl("ada", "strict", 0)).rejects.toThrow(OUT_OF_ORDER);
		expect(urls.size).toBe(0);
	});
});

describe("in the conversation", () => {
	test("a video's row is the file row, with an Open that opens it in the window", async () => {
		await serve(new Uint8Array(32), { served: "video/mp4" });
		const { SentFiles } = await import("../src/components/SentFile");
		await act(async () => root.render(<SentFiles personaId="ada" items={[{ eventId: "e1", index: 0, file: file("demo.mp4", "video/mp4", 32) }]} />));
		const row = container.querySelector(".file-line")!;
		expect(row.querySelector(".file-mark")?.textContent).toBe("MP4");
		const keys = [...row.querySelectorAll(".file-keys button")];
		const openKey = keys.find((key) => key.textContent === "Open")!;
		expect(openKey.getAttribute("title")).toBeNull();
		await act(async () => (openKey as HTMLButtonElement).click());
		await settle();
		expect(dialog().getAttribute("data-media")).toBe("video");
		expect(dialog().querySelector("video")).not.toBeNull();
	});
});
