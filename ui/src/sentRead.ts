import type { FileChunk } from "./generated/contract";

/** Why a read stopped before the file was whole: the desk said it is larger than the reader takes. */
export class TooLarge extends Error {}

/** A desk that skips, repeats, grows or cuts short a file. */
const OUT_OF_ORDER = "The desk sent a part of this file out of order.";
const MORE_THAN_SAID = "The desk sent more of this file than it said it has.";
const CUT_SHORT = "The desk stopped before the end of this file.";

/** A file read whole: its parts in order, as many bytes as the desk said it has, and the type the desk named. */
export type ReadWhole = { parts: Uint8Array<ArrayBuffer>[]; size: number; mimeType: string };

/** Base64 to bytes by the engine's own decoder where there is one: a loop over a megabyte of characters is its own wait. */
async function bytesOf(base64: string): Promise<Uint8Array<ArrayBuffer>> {
	const native = (Uint8Array as unknown as { fromBase64?: (text: string) => Uint8Array<ArrayBuffer> }).fromBase64;
	if (native !== undefined) return native.call(Uint8Array, base64);
	const response = await fetch(`data:application/octet-stream;base64,${base64}`);
	return new Uint8Array(await response.arrayBuffer());
}

/**
 * The whole of a file a teammate sent, read from the desk a part at a time
 * with `read(offset)`. The desk is another computer, perhaps a broken or
 * a compromised one, so every part is checked against the one before it
 * before its bytes are kept: the size the first part gives must be a whole
 * number no larger than `cap` (else `TooLarge`, and no part after it is
 * asked for) and more than nothing unless `empty` allows it, and must not
 * change; each part must start where the last one ended, bring bytes unless
 * it is the last, and end where its `next` says; and the bytes must come to
 * exactly the size given, never past it. A desk that skips, repeats, grows
 * or cuts short a file is refused with an Error, and nothing it sent is
 * kept. `gone` stops it between parts, with null; `onProgress` hears how
 * far it is.
 */
export async function readWhole(
	read: (offset: number) => Promise<FileChunk>,
	{ cap, empty = false, gone = () => false, onProgress }: { cap: number; empty?: boolean; gone?: () => boolean; onProgress?: (fraction: number) => void },
): Promise<ReadWhole | null> {
	const parts: Uint8Array<ArrayBuffer>[] = [];
	let size: number | undefined;
	let mimeType = "";
	let at = 0;
	for (;;) {
		if (gone()) return null;
		const chunk = (await read(at)) as Partial<FileChunk> | null | undefined;
		if (gone()) return null;
		if (typeof chunk !== "object" || chunk === null || typeof chunk.data !== "string" || !Number.isSafeInteger(chunk.size) || chunk.offset !== at) throw new Error(OUT_OF_ORDER);
		const said = chunk.size!;
		if (size === undefined) {
			if (said > cap) throw new TooLarge();
			if (said < 0 || (said === 0 && !empty)) throw new Error(OUT_OF_ORDER);
			size = said;
			mimeType = typeof chunk.mimeType === "string" ? chunk.mimeType : "";
		} else if (said !== size) throw new Error(OUT_OF_ORDER);
		const last = chunk.next === undefined;
		if (!last && !Number.isSafeInteger(chunk.next)) throw new Error(OUT_OF_ORDER);
		// Base64 of n bytes is 4 × ⌈n / 3⌉ characters: more than the rest of the file could take is refused before it is decoded.
		if (chunk.data.length > 4 * Math.ceil((size - at) / 3)) throw new Error(MORE_THAN_SAID);
		let bytes: Uint8Array<ArrayBuffer>;
		try {
			bytes = await bytesOf(chunk.data);
		} catch {
			throw new Error(OUT_OF_ORDER);
		}
		const end = at + bytes.length;
		if (end > size || end > cap) throw new Error(MORE_THAN_SAID);
		if (last) {
			if (end !== size) throw new Error(CUT_SHORT);
		} else if (bytes.length === 0 || end === size || chunk.next !== end) {
			// A part with more to come must bring bytes, leave some to come, and say where it ended.
			throw new Error(bytes.length === 0 ? CUT_SHORT : OUT_OF_ORDER);
		}
		parts.push(bytes);
		at = end;
		onProgress?.(size > 0 ? at / size : 1);
		if (last) return { parts, size, mimeType };
	}
}
