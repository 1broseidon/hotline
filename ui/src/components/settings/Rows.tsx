import { type ReactNode, useState } from "react";
import { ChevronRightIcon, ComputerIcon, DesksIcon, MobileIcon, MoreIcon, PlusIcon } from "../../icons";
import { MenuButton, type MenuEntry } from "../../ui/Menu";
import { Group } from "./Group";

/*
 * Settings' one row and its one family of controls (settings.css). Every
 * page draws with these, so every page has the same anatomy, in a group's
 * panel:
 *
 *   [lead: a mark] title · tag                      value / one control [›]
 *                  detail, one line, never wrapped
 *
 * One right edge: a value, a key, a switch and the chevron's stroke all end
 * on the panel's inner edge. A row holds at most one control at rest; what
 * else it can do is on its page, or behind a real "…" menu of those same
 * actions. Taking the thing away is the page's last group (RemoveFoot).
 */

/** A state, as the pane's marks draw it: on (the accent), off (a ring), warn (amber), broken (a red cross). */
export type GlyphState = "on" | "off" | "warn" | "broken";

const GLYPH_WORDS: Record<GlyphState, string> = { on: "On", off: "Off", warn: "Needs attention", broken: "Broken" };

/** A state glyph, in the lead column left of a row's words. */
export function Glyph({ state, label }: { state: GlyphState; label?: string | undefined }) {
	return <span className="set-glyph" data-state={state} role="img" aria-label={label ?? GLYPH_WORDS[state]} />;
}

/** What a device is, as its mark draws it. */
export type DeviceKind = "desktop" | "server" | "phone";

const DEVICE_GLYPHS = { desktop: ComputerIcon, server: DesksIcon, phone: MobileIcon };

/** A desktop, a server or a phone: its glyph on a small tile, its state a dot on the tile's corner. */
export function DeviceMark({ kind, state, label }: { kind: DeviceKind; state: GlyphState; label?: string | undefined }) {
	const Drawn = DEVICE_GLYPHS[kind];
	return (
		<span className="set-device">
			<Drawn />
			<span className="set-glyph" data-state={state} role="img" aria-label={label ?? GLYPH_WORDS[state]} />
		</span>
	);
}

/** A detail line's words for its tooltip, when they are words. */
function tipOf(detail: ReactNode): string | undefined {
	return typeof detail === "string" ? detail : undefined;
}

/** A row's words: the title (with a mono tag after it), and one line of detail under it that never wraps, unless it is `whole`. */
export function RowText({
	title,
	tag,
	detail,
	tip,
	tone,
	mono = false,
	whole = false,
	htmlFor,
	id,
}: {
	title: ReactNode;
	/** A word or two in mono after the title: a kind, a scope that differs. */
	tag?: ReactNode;
	detail?: ReactNode;
	/** The detail's whole words, when it is cut. Defaults to the detail itself. */
	tip?: string | undefined;
	/** The detail says what is wrong (danger) or waits on the person (warn). */
	tone?: "danger" | "warn" | undefined;
	/** The title is a name in the instrument face (a secret's, a skill's). */
	mono?: boolean | undefined;
	/** The detail says what a choice risks: it is read whole, on a second line where it would be cut. */
	whole?: boolean | undefined;
	/** The row labels this field. */
	htmlFor?: string | undefined;
	id?: string | undefined;
}) {
	const has = detail !== undefined && detail !== null && detail !== "" && detail !== false;
	const inner = (
		<>
			<span className="set-row-title" data-mono={mono || undefined} id={id}>
				<span className="set-row-name">{title}</span>
				{tag !== undefined && tag !== null && tag !== "" && <span className="set-tag">{tag}</span>}
			</span>
			{has && (
				<span className="set-row-detail" data-tone={tone} data-whole={whole || undefined} title={whole ? undefined : (tip ?? tipOf(detail))}>
					{detail}
				</span>
			)}
		</>
	);
	return htmlFor === undefined ? (
		<span className="set-row-text">{inner}</span>
	) : (
		<label className="set-row-text" htmlFor={htmlFor}>
			{inner}
		</label>
	);
}

type RowWords = {
	/** A state glyph in the gutter. */
	glyph?: ReactNode;
	title: ReactNode;
	tag?: ReactNode;
	detail?: ReactNode;
	tip?: string | undefined;
	tone?: "danger" | "warn" | undefined;
	mono?: boolean | undefined;
	/** The detail is read whole: it takes a second line where it would be cut. */
	whole?: boolean | undefined;
	/** A row that belongs to the one above it (a linked desk's messages): set in, on a tree line. */
	kid?: boolean | undefined;
	/** Off or gone: its words a step quieter. */
	dim?: boolean;
};

/** A row: its words, and its one control or value at the right. */
export function Row({ glyph, title, tag, detail, tip, tone, mono, whole, kid = false, dim = false, htmlFor, children }: RowWords & { htmlFor?: string | undefined; children?: ReactNode }) {
	return (
		<div className="set-row" data-kid={kid || undefined} data-dim={dim || undefined}>
			{glyph}
			<RowText title={title} tag={tag} detail={detail} tip={tip} tone={tone} mono={mono} whole={whole} htmlFor={htmlFor} />
			{children !== undefined && children !== null && children !== false && <span className="set-end">{children}</span>}
		</div>
	);
}

/** A quiet value at a row's right, ending on the words' edge; numbers, ids, sizes and times in mono. */
export function Value({ children, mono = false, tone }: { children: ReactNode; mono?: boolean; tone?: "quiet" | "warn" | "danger" | undefined }) {
	return (
		<span className="set-value" data-mono={mono || undefined} data-tone={tone}>
			{children}
		</span>
	);
}

/**
 * A row that goes somewhere (a page under this one, a teammate): its words,
 * a quiet value, and ›; the whole row is the key. `external` draws ↗ for
 * a page outside Hotline.
 */
export function OpenRow({
	glyph,
	title,
	tag,
	detail,
	tip,
	tone,
	mono,
	dim = false,
	value,
	valueMono = false,
	external = false,
	label,
	disabled = false,
	onOpen,
}: RowWords & {
	value?: ReactNode;
	valueMono?: boolean;
	external?: boolean;
	/** The key's name for a screen reader, when the title alone does not say it. */
	label?: string | undefined;
	disabled?: boolean;
	onOpen(): void;
}) {
	return (
		<button type="button" className="set-row set-open" data-dim={dim || undefined} aria-label={label} disabled={disabled} onClick={onOpen}>
			{glyph}
			<RowText title={title} tag={tag} detail={detail} tip={tip} tone={tone} mono={mono} />
			<span className="set-end">
				{value !== undefined && value !== null && value !== "" && (
					<span className="set-value set-value-slotted" data-mono={valueMono || undefined}>
						{value}
					</span>
				)}
				{external ? (
					<span className="set-slot set-slot-text" aria-hidden="true">
						↗
					</span>
				) : (
					<ChevronRightIcon className="set-slot" />
				)}
			</span>
		</button>
	);
}

/** A switch, drawn as the window's, its knob white in both states. */
export function Switch({
	checked,
	label,
	disabled = false,
	pending = false,
	tip,
	onChange,
}: {
	checked: boolean;
	label: string;
	disabled?: boolean;
	/**
	 * On here, and not live yet: what it turns on waits on something else (the
	 * other desk's side). Drawn on, on a neutral track: the accent is for ok.
	 */
	pending?: boolean;
	tip?: string | undefined;
	onChange(on: boolean): void;
}) {
	return (
		<input
			type="checkbox"
			role="switch"
			className="switch set-switch"
			aria-label={label}
			aria-checked={checked}
			aria-description={pending && checked ? "Not live yet" : undefined}
			data-pending={(pending && checked) || undefined}
			title={tip}
			checked={checked}
			disabled={disabled}
			onChange={(event) => onChange(event.target.checked)}
		/>
	);
}

/** A row that is one switch: the whole row turns it. */
export function SwitchRow({
	glyph,
	title,
	tag,
	detail,
	tip,
	tone,
	mono,
	kid,
	dim = false,
	checked,
	label,
	disabled = false,
	pending = false,
	switchTip,
	onChange,
}: RowWords & {
	checked: boolean;
	/** The switch's name, when the title alone does not say it. */
	label?: string | undefined;
	disabled?: boolean;
	/** On, and not live yet ([`Switch`]'s `pending`). */
	pending?: boolean;
	switchTip?: string | undefined;
	onChange(on: boolean): void;
}) {
	return (
		// biome-ignore lint/a11y/noLabelWithoutControl: the switch inside it (Switch) is its control.
		<label className="set-row set-choice" data-kid={kid || undefined} data-dim={dim || undefined} data-disabled={disabled || undefined}>
			{glyph}
			<RowText title={title} tag={tag} detail={detail} tip={tip} tone={tone} mono={mono} />
			<span className="set-end">
				<Switch checked={checked} label={label ?? (typeof title === "string" ? title : "")} disabled={disabled} pending={pending} tip={switchTip} onChange={onChange} />
			</span>
		</label>
	);
}

/** A quiet text key: one plain verb, ending on the words' edge. `danger` takes something away: quiet at rest, red under the pointer. */
export function TextKey({
	children,
	onClick,
	disabled = false,
	danger = false,
	label,
	tip,
	expanded,
	type = "button",
}: {
	children: ReactNode;
	onClick?: () => void;
	disabled?: boolean;
	danger?: boolean;
	label?: string | undefined;
	tip?: string | undefined;
	expanded?: boolean | undefined;
	type?: "button" | "submit";
}) {
	return (
		<button
			type={type}
			className={danger ? "set-key set-key-danger" : "set-key"}
			aria-label={label}
			aria-expanded={expanded}
			title={tip}
			disabled={disabled}
			onClick={onClick}
		>
			{children}
		</button>
	);
}

/** The page's one primary button, at the column's right edge. Disabled, it greys rather than dims the accent. */
export function PrimaryButton({
	children,
	onClick,
	disabled = false,
	type = "button",
	label,
}: {
	children: ReactNode;
	onClick?: () => void;
	disabled?: boolean;
	type?: "button" | "submit";
	label?: string | undefined;
}) {
	return (
		<button type={type} className="control btn-primary set-primary" aria-label={label} disabled={disabled} onClick={onClick}>
			{children}
		</button>
	);
}

/** The danger button: the one that does a taking-away, after it was asked in place. */
export function DangerButton({ children, onClick, disabled = false }: { children: ReactNode; onClick(): void; disabled?: boolean }) {
	return (
		<button type="button" className="control set-danger" disabled={disabled} onClick={onClick}>
			{children}
		</button>
	);
}

/**
 * A row's "…": a real menu of what else the row can do, the same actions
 * its page or its old keys offered, so the row keeps one control at rest.
 */
export function MoreKey({ label, entries }: { label: string; entries: MenuEntry[] }) {
	return (
		<MenuButton entries={entries} className="set-more" label={label} title="More">
			<MoreIcon />
		</MenuButton>
	);
}

/**
 * Taking something away, asked in place: the row becomes the question,
 * then Cancel and the danger button. Cancel can wait while it is under way.
 */
export function ConfirmRow({
	question,
	detail,
	act,
	busy = false,
	holdCancel = true,
	onCancel,
	onAct,
}: {
	question: string;
	detail?: ReactNode;
	act: string;
	busy?: boolean;
	holdCancel?: boolean;
	onCancel(): void;
	onAct(): void;
}) {
	return (
		<div className="set-row set-confirm" data-confirm="">
			<RowText title={question} detail={detail} />
			<span className="set-end">
				<button type="button" className="set-key set-key-inline" disabled={holdCancel && busy} onClick={onCancel}>
					Cancel
				</button>
				<DangerButton disabled={busy} onClick={onAct}>
					{act}
				</DangerButton>
			</span>
		</div>
	);
}

/** The one way to add to a list: + in the gutter, the words on the text edge, at the list's end. */
export function AddRow({ label, disabled = false, onAdd }: { label: string; disabled?: boolean; onAdd(): void }) {
	return (
		<button type="button" className="set-row set-add" disabled={disabled} onClick={onAdd}>
			<PlusIcon className="set-add-mark" />
			<span className="set-row-text">
				<span className="set-add-words">{label}</span>
			</span>
		</button>
	);
}

/** What a list says while it is empty, being read, or could not be read. */
export function EmptyRow({ children }: { children: ReactNode }) {
	return <p className="set-row set-empty">{children}</p>;
}

/** A group's closing words: a few, no period. */
export function Footnote({ children, tone }: { children: ReactNode; tone?: "danger" | "accent" | undefined }) {
	return (
		<p className="set-foot" data-tone={tone} role={tone === undefined ? undefined : "status"}>
			{children}
		</p>
	);
}

/**
 * A number in its row: a real field in a hairline box, mono and tabular,
 * as wide as what is typed in it, and its unit (two words at most) after it.
 */
export function NumberField({
	id,
	value,
	placeholder,
	unit,
	prefix,
	label,
	min,
	max,
	decimal = false,
	width,
	onChange,
	onCommit,
}: {
	id?: string | undefined;
	value: string;
	placeholder?: string | undefined;
	unit?: string | undefined;
	/** A sign before the box ("$"). */
	prefix?: string | undefined;
	label?: string | undefined;
	min?: number | undefined;
	max?: number | undefined;
	/** Money: typed as text, so "12.50" stays as typed. */
	decimal?: boolean;
	/** The box's width in characters, when the value's own is not the right one. */
	width?: number | undefined;
	onChange(raw: string): void;
	/** Left, or Enter pressed. */
	onCommit?: (() => void) | undefined;
}) {
	const shown = value === "" ? (placeholder ?? "") : value;
	return (
		<span className="set-number">
			{prefix !== undefined && <span className="set-number-unit">{prefix}</span>}
			<input
				id={id}
				type={decimal ? "text" : "number"}
				inputMode={decimal ? "decimal" : "numeric"}
				className="set-number-box"
				style={{ width: `calc(${Math.max(width ?? 4, shown.length)}ch + 16px)` }}
				aria-label={label}
				min={min}
				max={max}
				step={decimal ? undefined : 1}
				placeholder={placeholder}
				value={value}
				onChange={(event) => onChange(event.target.value)}
				onBlur={onCommit}
				onKeyDown={(event) => {
					if (event.key === "Enter") event.currentTarget.blur();
				}}
			/>
			{unit !== undefined && <span className="set-number-unit">{unit}</span>}
		</span>
	);
}

/** Keys as a keycap: mono in a hairline box. Unset reads Off in the same cap. */
export function Keycap({ children, off = false }: { children: ReactNode; off?: boolean }) {
	return (
		<kbd className="set-keycap" data-off={off || undefined}>
			{children}
		</kbd>
	);
}

/**
 * A form's row on a sub-page, in the rows' own grammar: its label as a row
 * title at the left, its control on the right edges; a long field under its
 * label across the column.
 */
export function FormRow({
	label,
	htmlFor,
	wide = false,
	children,
}: {
	label: string;
	htmlFor?: string | undefined;
	/** A long field (a URL, a value, a list): it takes the column's width under its label. */
	wide?: boolean;
	/** Kept for callers; a wide row's label is always over its field. */
	top?: boolean;
	children: ReactNode;
}) {
	return (
		<div className="set-row set-form-row" data-wide={wide || undefined}>
			{htmlFor === undefined ? (
				<span className="set-form-label">{label}</span>
			) : (
				<label className="set-form-label" htmlFor={htmlFor}>
					{label}
				</label>
			)}
			<div className="set-form-control">{children}</div>
		</div>
	);
}

/** A form's foot: a few words on the left, its keys (Cancel, then the one primary) at the right. */
export function FormFoot({ note, children }: { note?: ReactNode; children: ReactNode }) {
	return (
		<div className="set-form-foot">
			<span className="set-form-note">{note}</span>
			{children}
		</div>
	);
}

/**
 * The way out at a page's foot (remove a server, sign out of an account):
 * its own last group, a few words on what it does and one red verb on the
 * rows' right edge. Pressed, it becomes the question in place, then Cancel
 * and the danger button.
 */
export function RemoveFoot({
	label,
	question,
	detail,
	note,
	busy = false,
	onRemove,
}: {
	label: string;
	question: string;
	detail?: ReactNode;
	note?: ReactNode;
	busy?: boolean;
	onRemove(): void;
}) {
	const [asking, setAsking] = useState(false);
	return (
		<Group removal label={label}>
			{asking ? (
				<ConfirmRow question={question} detail={detail} act={label} busy={busy} onCancel={() => setAsking(false)} onAct={onRemove} />
			) : (
				<div className="set-row">
					<span className="set-row-text">{note !== undefined && <span className="set-row-detail" data-whole="">{note}</span>}</span>
					<span className="set-end">
						<TextKey danger disabled={busy} onClick={() => setAsking(true)}>
							{label}
						</TextKey>
					</span>
				</div>
			)}
		</Group>
	);
}

/**
 * A row that opens its page and also has one control of its own (a search
 * provider's switch, an inbound source's): the control, then › in the slot.
 * Pressing anywhere on the row but the control opens the page.
 */
export function SplitRow({
	glyph,
	title,
	tag,
	detail,
	tip,
	tone,
	mono,
	dim = false,
	label,
	onOpen,
	children,
}: RowWords & { label?: string | undefined; onOpen(): void; children?: ReactNode }) {
	return (
		<div className="set-row set-split" data-dim={dim || undefined}>
			<button type="button" className="set-split-open" aria-label={label ?? (typeof title === "string" ? title : undefined)} onClick={onOpen} />
			{glyph}
			<RowText title={title} tag={tag} detail={detail} tip={tip} tone={tone} mono={mono} />
			<span className="set-end">
				{children}
				<ChevronRightIcon className="set-slot" />
			</span>
		</div>
	);
}
