import { type CSSProperties, useEffect, useState } from "react";
import { Avatar } from "../ui/Avatar";
import { wire } from "../wire";

/**
 * A seed for a new teammate's face: plain, as the desk takes one (1 to 64
 * letters, digits, `-` and `_`), and made once per form, so the face stays
 * while the name is rolled.
 */
export function newFaceSeed(): string {
	return crypto.randomUUID();
}

/**
 * The face a teammate made with `seed` as its draft's `faceSeed` will wear,
 * drawn by the desk (`avatar.preview`), at `size`. Until it arrives its
 * place is held empty, so nothing moves and no initial flashes; if the desk
 * cannot draw one, the initial stands in, as it does for any teammate
 * without a face.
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

/** The previewed face as an image URL; undefined while it is drawn, null if it cannot be. */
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
	return drawn?.seed === seed ? drawn.url : undefined;
}
