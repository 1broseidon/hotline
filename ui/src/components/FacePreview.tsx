import { type CSSProperties, useEffect, useState } from "react";
import { Avatar } from "../ui/Avatar";
import { wire } from "../wire";

/**
 * A seed for a new teammate's face: plain, as the desk takes one (1 to 64
 * letters, digits, `-` and `_`), made as the form opens and again with
 * each roll of its dice, never as the name is typed.
 */
export function newFaceSeed(): string {
	return crypto.randomUUID();
}

/**
 * The face a teammate made with `seed` as its draft's `faceSeed` will wear,
 * drawn by the desk (`avatar.preview`), at `size`. Until the first arrives
 * its place is held empty, so nothing moves and no initial flashes; a new
 * seed keeps the face before it until its own is drawn, so a roll swaps one
 * face for the next without a blank between. If the desk cannot draw one,
 * the initial stands in, as it does for any teammate without a face.
 */
export function FacePreview({ seed, name, size }: { seed: string; name: string; size: number }) {
	const face = useFacePreview(seed);
	if (face === null) return <Avatar id={seed} name={name} size={size} />;
	return (
		<span aria-hidden="true" className="avatar face-preview" data-fills={face !== undefined || undefined} style={{ width: size, height: size } as CSSProperties}>
			{face !== undefined && <img className="avatar-picture" src={face} alt="" draggable={false} />}
		</span>
	);
}

/** The previewed face as an image URL: while a seed is drawn, the last one drawn (undefined before any); null if it cannot be. */
function useFacePreview(seed: string): string | null | undefined {
	const [drawn, setDrawn] = useState<{ seed: string; url: string | null } | undefined>(undefined);
	useEffect(() => {
		let gone = false;
		wire.command("avatar.preview", { seed }).then(
			({ svg }) => {
				if (!gone) setDrawn({ seed, url: `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}` });
			},
			() => {
				if (!gone) setDrawn({ seed, url: null });
			},
		);
		return () => {
			gone = true;
		};
	}, [seed]);
	if (drawn === undefined) return undefined;
	// A failed draw for an older seed does not blank the place while this one is drawn.
	return drawn.seed === seed || drawn.url !== null ? drawn.url : undefined;
}
