import {
	useCallback,
	useEffect,
	useLayoutEffect,
	useRef,
	useState,
	type CSSProperties,
	type KeyboardEvent,
	type ReactNode,
	type RefObject,
} from "react";
import { createPortal } from "react-dom";
import { CheckIcon, ChevronDownIcon, UpDownIcon } from "../icons";
import { motionMs } from "../motion";

/**
 * The window's one popover: a pull-down's list, the overflow menu, a form's
 * choice. It hangs under its anchor, flips above when the window is short
 * (a split key's stands on the key, and flips below), and is driven by the keyboard the way a native menu is — arrows, Home and
 * End, Enter, Escape, and typing a letter to jump. Click-away closes it.
 * It grows from the corner nearest its key and shrinks back there, faster,
 * as it closes (design.md, Motion: menus grow from their key).
 */

export type MenuEntry =
	| {
			kind: "item";
			id: string;
			text: string;
			detail?: string;
			shortcut?: string;
			checked?: boolean;
			disabled?: boolean;
			danger?: boolean;
			/** A mark before the text: who made or serves what the item names. */
			icon?: ReactNode;
			onSelect(): void;
	  }
	/** `card`: who the menu is about, a face over its name and line, not a section's label. */
	| { kind: "heading"; text: string; icon?: ReactNode; detail?: string; card?: boolean }
	| { kind: "rule" };

/**
 * The corner a menu grows from: the one nearest the key that opened it.
 * Below its key it grows from its top edge and above it from its bottom,
 * on whichever side the key's middle is nearer.
 */
export function menuOrigin(key: { top: number; left: number; width: number }, menu: { top: number; left: number; width: number }): string {
	const middle = key.left + key.width / 2;
	const side = Math.abs(middle - menu.left) <= Math.abs(menu.left + menu.width - middle) ? "left" : "right";
	return `${menu.top < key.top ? "bottom" : "top"} ${side}`;
}

/**
 * A menu's three states: shut, open, and closing, which keeps it on screen
 * for the `--dur-press` it takes to shrink away. With no time to take
 * (reduced motion, or no stylesheet) it shuts at once.
 */
function useMenuOpen() {
	const [state, setState] = useState<"shut" | "open" | "closing">("shut");
	const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
	useEffect(() => () => clearTimeout(timer.current), []);
	const setOpen = useCallback((open: boolean) => {
		clearTimeout(timer.current);
		if (open) {
			setState("open");
			return;
		}
		const leave = motionMs("--dur-press");
		if (leave <= 0) {
			setState("shut");
			return;
		}
		setState((was) => (was === "shut" ? "shut" : "closing"));
		timer.current = setTimeout(() => setState((was) => (was === "closing" ? "shut" : was)), leave);
	}, []);
	return { open: state === "open", shown: state !== "shut", closing: state === "closing", setOpen };
}

function Menu({
	anchor,
	on,
	entries,
	align = "start",
	highlightChecked = false,
	fit = false,
	closing = false,
	onClose,
}: {
	anchor: HTMLElement;
	/** The whole key the anchor is one end of: the menu stands on it, edge to edge, and opens upward. */
	on?: HTMLElement | null;
	entries: MenuEntry[];
	align?: "start" | "end";
	/** As wide as the key it hangs from at least, its edges on the key's: a pull-down standing for a whole header. */
	fit?: boolean;
	/** Open on the checked item, the way a pull-down does; a menu of actions opens on nothing. */
	highlightChecked?: boolean;
	/** On its way out: shrinking toward its key, no longer taking the pointer. */
	closing?: boolean;
	onClose(): void;
}) {
	const root = useRef<HTMLDivElement>(null);
	const [style, setStyle] = useState<CSSProperties>({ visibility: "hidden" });
	const items = entries.filter((one): one is Extract<MenuEntry, { kind: "item" }> => one.kind === "item");
	const [active, setActive] = useState(() =>
		highlightChecked ? items.findIndex((one) => one.checked && !one.disabled) : -1,
	);

	/* Placed again after every render: what the menu hangs from can move under it while it is
	 * open (a row the list sorted elsewhere when its desk's state moved), and the menu follows.
	 * Only a place that differs is set, so a render that moved nothing settles at once. */
	useLayoutEffect(() => {
		const el = root.current;
		if (!el) return;
		const at = (on ?? anchor).getBoundingClientRect();
		if (style.visibility !== "hidden") {
			const height = el.offsetHeight;
			const width = el.offsetWidth;
			const above = typeof style.top === "number" && style.top < at.top;
			const top = above ? Math.max(8, at.top - 4 - height) : at.bottom + 4;
			let left = align === "end" ? at.right - width : at.left;
			left = Math.min(Math.max(8, left), window.innerWidth - width - 8);
			const transformOrigin = menuOrigin(at, { top, left, width });
			if (top !== style.top || left !== style.left || transformOrigin !== style.transformOrigin) setStyle({ ...style, top, left, transformOrigin });
			return;
		}
		const height = el.offsetHeight;
		const gap = 4;
		const roomBelow = window.innerHeight - at.bottom - gap - 8;
		const roomAbove = at.top - gap - 8;
		const above = on ? height <= roomAbove || roomAbove > roomBelow : height > roomBelow && roomAbove > roomBelow;
		const top = above ? Math.max(8, at.top - gap - height) : at.bottom + gap;
		const maxHeight = above ? roomAbove : roomBelow;
		// The height is capped before the width is read. A list taller than
		// its room gets a scrollbar, and WebKit sizes a shrink-to-fit box to
		// its content first and adds the bar's width on the next layout — so
		// a width read before the cap is one the menu will not keep. Read it
		// with the bar in place, then pin it, so no later layout can move it.
		el.style.maxHeight = `${maxHeight}px`;
		const width = Math.max(el.offsetWidth, fit || on ? at.width : 0);
		let left = align === "end" ? at.right - width : at.left;
		left = Math.min(Math.max(8, left), window.innerWidth - width - 8);
		setStyle({ top, left, width, maxHeight, transformOrigin: menuOrigin(at, { top, left, width }) });
	});

	// Focus once the menu is placed: it opens hidden until it is measured,
	// and a hidden element cannot take focus. Without it, Escape reaches the
	// window instead of the menu and closes whatever pane it opened in.
	const placed = style.visibility !== "hidden";
	useEffect(() => {
		if (placed) root.current?.focus({ preventScroll: true });
	}, [placed]);

	/* The latest close, read when it is called. A new one comes with every render of whatever
	 * opened the menu; listening again for each, the old listeners' cleanup gave focus back to
	 * the anchor every time the list behind the menu moved, and the menu's keys stopped working. */
	const close = useRef(onClose);
	close.current = onClose;
	/* Focus goes back to the key as the menu starts to leave, not when it is gone: by then a
	 * press elsewhere may have put it somewhere the person chose. */
	const returned = useRef(false);
	useLayoutEffect(() => {
		if (!closing) {
			returned.current = false;
			return;
		}
		if (returned.current) return;
		returned.current = true;
		anchor.focus({ preventScroll: true });
	}, [closing, anchor]);
	useEffect(() => {
		const onClose = () => close.current();
		const away = (event: MouseEvent) => {
			const target = event.target as Node | null;
			if (root.current?.contains(target) || anchor.contains(target)) return;
			onClose();
		};
		const resize = () => onClose();
		document.addEventListener("mousedown", away, true);
		window.addEventListener("resize", resize);
		window.addEventListener("blur", resize);
		return () => {
			document.removeEventListener("mousedown", away, true);
			window.removeEventListener("resize", resize);
			window.removeEventListener("blur", resize);
			if (!returned.current) anchor.focus({ preventScroll: true });
		};
	}, [anchor]);

	useEffect(() => {
		root.current
			?.querySelector<HTMLElement>(`[data-index="${active}"]`)
			?.scrollIntoView({ block: "nearest" });
	}, [active]);

	const move = (from: number, step: 1 | -1) => {
		if (items.length === 0) return;
		let next = from;
		for (let tries = 0; tries < items.length; tries++) {
			next = (next + step + items.length) % items.length;
			if (!items[next]?.disabled) {
				setActive(next);
				return;
			}
		}
	};

	const choose = (index: number) => {
		const item = items[index];
		if (!item || item.disabled) return;
		onClose();
		item.onSelect();
	};

	const onKey = (event: KeyboardEvent) => {
		if (event.key === "Escape") {
			event.preventDefault();
			event.stopPropagation();
			onClose();
		} else if (event.key === "ArrowDown") {
			event.preventDefault();
			move(active, 1);
		} else if (event.key === "ArrowUp") {
			event.preventDefault();
			move(active, -1);
		} else if (event.key === "Home") {
			event.preventDefault();
			move(-1, 1);
		} else if (event.key === "End") {
			event.preventDefault();
			move(0, -1);
		} else if (event.key === "Enter" || event.key === " ") {
			event.preventDefault();
			choose(active);
		} else if (event.key === "Tab") {
			event.preventDefault();
			onClose();
		} else if (event.key.length === 1 && !event.ctrlKey && !event.metaKey && !event.altKey) {
			const letter = event.key.toLowerCase();
			const from = active;
			for (let step = 1; step <= items.length; step++) {
				const index = (from + step) % items.length;
				const item = items[index];
				if (item && !item.disabled && item.text.toLowerCase().startsWith(letter)) {
					setActive(index);
					return;
				}
			}
		}
	};

	let index = -1;
	return createPortal(
		<div
			ref={root}
			role="menu"
			tabIndex={-1}
			className="menu"
			data-on={on ? "" : undefined}
			data-closing={closing || undefined}
			style={style}
			onKeyDown={onKey}
			onMouseLeave={() => setActive(-1)}
		>
			{entries.map((entry, at) => {
				if (entry.kind === "rule") return <hr key={`rule-${at}`} className="menu-rule" />;
				if (entry.kind === "heading") {
					return (
						<div key={`heading-${at}`} className={entry.card || entry.detail !== undefined ? "menu-heading menu-card" : "menu-heading"} role="presentation">
							{entry.icon}
							{entry.card || entry.detail !== undefined ? (
								<span className="menu-card-text">
									<span className="menu-card-name">{entry.text}</span>
									{entry.detail !== undefined && <span className="menu-card-detail">{entry.detail}</span>}
								</span>
							) : (
								entry.text
							)}
						</div>
					);
				}
				index++;
				const here = index;
				return (
					<button
						key={entry.id}
						type="button"
						role="menuitem"
						data-index={here}
						data-active={active === here ? "true" : undefined}
						aria-disabled={entry.disabled ? "true" : undefined}
						tabIndex={-1}
						className="menu-item"
						style={entry.danger && active !== here ? { color: "var(--danger)" } : undefined}
						onMouseEnter={() => !entry.disabled && setActive(here)}
						onClick={() => choose(here)}
					>
						<span className="menu-item-check">{entry.checked && <CheckIcon />}</span>
						{entry.icon}
						<span className="menu-item-text">
							{entry.text}
							{entry.detail !== undefined && <span className="menu-item-detail">{entry.detail}</span>}
						</span>
						{entry.shortcut !== undefined && <span className="menu-shortcut">{entry.shortcut}</span>}
					</button>
				);
			})}
		</div>,
		document.body,
	);
}

export type Choice = { id: string; name: string; detail?: string; group?: string; /** Listed, and not to be chosen now; its detail says why. */ disabled?: boolean };

/**
 * A pull-down: a button naming the current choice, and the menu of the
 * others. `field` frames it like a text field for forms; otherwise it sits
 * flat in a band. A value the list has not named yet is still shown, so
 * the picker never claims the teammate is on something it is not.
 */
export function Picker({
	value,
	choices,
	placeholder,
	label,
	field = false,
	updown = false,
	disabled = false,
	onChange,
}: {
	value: string;
	choices: Choice[];
	placeholder: string;
	label: string;
	field?: boolean;
	/** A settings row's choice made in place: up-down chevrons, so it reads apart from a row's › that goes somewhere. */
	updown?: boolean;
	disabled?: boolean;
	onChange(id: string): void;
}) {
	const button = useRef<HTMLButtonElement>(null);
	const { open, shown, closing, setOpen } = useMenuOpen();
	const current = choices.find((one) => one.id === value);
	const text = current?.name ?? (value !== "" ? value : placeholder);

	const entries: MenuEntry[] = [];
	let group: string | undefined;
	for (const choice of choices) {
		if (choice.group !== undefined && choice.group !== group) {
			if (entries.length > 0) entries.push({ kind: "rule" });
			entries.push({ kind: "heading", text: choice.group });
			group = choice.group;
		}
		entries.push({
			kind: "item",
			id: choice.id,
			text: choice.name,
			...(choice.detail !== undefined ? { detail: choice.detail } : {}),
			...(choice.disabled === true ? { disabled: true } : {}),
			checked: choice.id === value,
			onSelect: () => onChange(choice.id),
		});
	}

	return (
		<>
			<button
				ref={button}
				type="button"
				className={`control picker ${field ? "picker-field" : ""}${updown ? " picker-updown" : ""}`}
				aria-label={label}
				aria-haspopup="menu"
				aria-expanded={open}
				disabled={disabled}
				// The tooltip names the choice while the menu is shut; open, it
				// would sit over the menu's first item and hide it.
				title={open ? undefined : (current?.name ?? text)}
				onClick={() => setOpen(!open)}
			>
				<span className="picker-label" style={current === undefined && value === "" ? { color: "var(--ink-3)" } : undefined}>
					{text}
				</span>
				{updown ? <UpDownIcon className="picker-chevron" /> : <ChevronDownIcon className="picker-chevron" />}
			</button>
			{shown && button.current && (
				<Menu anchor={button.current} entries={entries} highlightChecked closing={closing} onClose={() => setOpen(false)} />
			)}
		</>
	);
}

/** A button that opens a menu of actions. */
export function MenuButton({
	entries,
	align = "end",
	className,
	label,
	title,
	pressed,
	disabled = false,
	onOpenChange,
	fit = false,
	on,
	children,
}: {
	entries: MenuEntry[];
	align?: "start" | "end";
	/** The menu is as wide as the key at least (Menu's `fit`). */
	fit?: boolean;
	/** The split key this button is the caret of (Menu's `on`). */
	on?: RefObject<HTMLElement | null>;
	className: string;
	label: string;
	title?: string;
	/** The key is standing for one of its entries now, as a pressed chip does. */
	pressed?: boolean;
	disabled?: boolean;
	/** Told when the menu opens and closes, for entries that are only worth reading while they can be seen. */
	onOpenChange?: (open: boolean) => void;
	children: ReactNode;
}) {
	const button = useRef<HTMLButtonElement>(null);
	const { open, shown, closing, setOpen } = useMenuOpen();
	useEffect(() => {
		onOpenChange?.(open);
	}, [open, onOpenChange]);
	return (
		<>
			<button
				ref={button}
				type="button"
				className={className}
				aria-label={label}
				title={open ? undefined : (title ?? label)}
				aria-haspopup="menu"
				aria-expanded={open}
				aria-pressed={pressed}
				disabled={disabled}
				onClick={() => setOpen(!open)}
			>
				{children}
			</button>
			{shown && button.current && (
				<Menu anchor={button.current} on={on?.current ?? null} entries={entries} align={align} fit={fit} closing={closing} onClose={() => setOpen(false)} />
			)}
		</>
	);
}

/** Arrows walk a `role=tablist`; Tab already lands on each tab. */
export function onTablistKey(event: KeyboardEvent<HTMLElement>): void {
	if (event.key !== "ArrowRight" && event.key !== "ArrowLeft") return;
	const tabs = [...event.currentTarget.querySelectorAll<HTMLElement>("[role=tab]")];
	const from = tabs.indexOf(event.target as HTMLElement);
	if (from < 0) return;
	event.preventDefault();
	const next = tabs[(from + (event.key === "ArrowRight" ? 1 : -1) + tabs.length) % tabs.length];
	next?.focus();
	next?.click();
}
