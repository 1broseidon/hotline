import { useEffect, useRef } from "react";
import { useWaitingDesks } from "../deskWatch";
import { useDesks } from "../desks";
import { UpDownIcon } from "../icons";
import { postToast } from "../native";
import { switchSpace, useActiveSpace, useShownSpaces } from "../spaces";
import { MenuButton } from "../ui/Menu";

/** The light lives in the switcher, the toast in the window: closing the rail
 * or opening Settings must not silence a request or repeat one on return. */
export function useSpaceNotices() {
	const waiting = useWaitingDesks();
	const spaces = useShownSpaces();
	const active = useActiveSpace();
	const notified = useRef<string[]>([]);
	useEffect(() => {
		for (const space of spaces) {
			if (space === active || !space.deskIds.some((id) => waiting.includes(id))) continue;
			if (space.deskIds.some((id) => notified.current.includes(id))) continue;
			void postToast(`space/${space.id}`, `${space.name} needs you`, "Switch Space to review.");
		}
		notified.current = waiting;
	}, [active, spaces, waiting]);
}

export function SpaceSwitcher({ compact }: { compact: boolean }) {
	const spaces = useShownSpaces();
	const active = useActiveSpace();
	const desks = useDesks();
	const waiting = useWaitingDesks();
	if (spaces.length < 2 || !active) return null;
	const needs = spaces.filter((space) => space !== active && space.deskIds.some((id) => waiting.includes(id)));
	const attention = needs.map((space) => `${space.name} needs you`).join(" · ");
	return (
		<MenuButton
			align="start"
			className="rail-space"
			label={`Switch Space: ${active.name}${attention ? ` · ${attention}` : ""}`}
			entries={spaces.map((space) => {
				const members = desks.filter((desk) => space.deskIds.includes(desk.id));
				const duplicate = spaces.some((other) => space !== other && space.name === other.name);
				const names = members.map((desk) => desk.name).join(", ");
				const detail = duplicate || members.length === 1 ? names : `${members.length} desks`;
				// A desk in no Space is listed by its own name, which is said once.
				const says = [needs.includes(space) && "Needs you", detail !== space.name && detail].filter(Boolean).join(" · ");
				return {
					kind: "item",
					id: space.id,
					checked: space === active,
					text: space.name,
					...(says ? { detail: says } : {}),
					onSelect: () => switchSpace(space.id),
				};
			})}
		>
			{compact ? <span aria-hidden="true">{Array.from(active.name)[0]}</span> : (
				<span className="min-w-0 flex-1 text-left">
					<span className="block truncate">{active.name}</span>
					{attention && <span className="block truncate text-xs font-normal" style={{ color: "var(--warn-ink)" }}>{attention}</span>}
				</span>
			)}
			{compact && attention && <span className="rail-space-light" />}
			<UpDownIcon className="size-4 shrink-0 text-ink-3" />
		</MenuButton>
	);
}
