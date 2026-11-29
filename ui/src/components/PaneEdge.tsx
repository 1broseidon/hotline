import { useEffect, useRef, useState } from "react";
import { clampDock, DOCK_MAX, DOCK_MIN, DOCK_STEP, DOCK_WIDTH, draggedDock } from "../dock";

/**
 * The right-hand pane's edge: the gutter between it and the conversation,
 * which you drag, the way the team's is. A double-click puts it back to its
 * default width; on the keyboard the arrows step it, and Home and End take
 * it to its narrowest and widest.
 */
export function PaneEdge({ width, onWidth }: { width: number; onWidth(width: number): void }) {
	const [dragging, setDragging] = useState(false);
	const start = useRef({ x: 0, width });
	useEffect(() => {
		if (!dragging) return;
		document.documentElement.setAttribute("data-resizing", "");
		return () => document.documentElement.removeAttribute("data-resizing");
	}, [dragging]);
	return (
		// biome-ignore lint/a11y/useSemanticElements: a handle that takes focus and arrow keys is ARIA's window splitter, which an <hr> cannot be.
		<div
			role="separator"
			aria-orientation="vertical"
			aria-label="Resize the pane"
			aria-valuemin={DOCK_MIN}
			aria-valuemax={DOCK_MAX}
			aria-valuenow={width}
			tabIndex={0}
			title="Drag to resize"
			className="dock-edge"
			data-dragging={dragging || undefined}
			onPointerDown={(event) => {
				if (event.button !== 0) return;
				event.preventDefault();
				event.currentTarget.setPointerCapture(event.pointerId);
				start.current = { x: event.clientX, width };
				setDragging(true);
			}}
			onPointerMove={(event) => {
				if (!dragging) return;
				onWidth(draggedDock(start.current.width, start.current.x, event.clientX));
			}}
			onPointerUp={() => setDragging(false)}
			onPointerCancel={() => setDragging(false)}
			onDoubleClick={() => onWidth(DOCK_WIDTH)}
			onKeyDown={(event) => {
				if (event.key === "ArrowLeft") onWidth(clampDock(width + DOCK_STEP));
				else if (event.key === "ArrowRight") onWidth(clampDock(width - DOCK_STEP));
				else if (event.key === "Home") onWidth(DOCK_MIN);
				else if (event.key === "End") onWidth(DOCK_MAX);
				else return;
				event.preventDefault();
			}}
		/>
	);
}
