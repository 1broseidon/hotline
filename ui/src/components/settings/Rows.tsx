import type { ReactNode } from "react";
import { ChevronRightIcon, PlusIcon } from "../../icons";
import { openLink } from "../../native";

/*
 * The flat settings page's rows, one idiom per pattern, so every page draws
 * the same thing the same way (owner 2026-12-04: "get rid of the old card
 * system in favor of modern app UI"). They stand in a `FlatGroup` (Group.tsx)
 * on a `FlatPage` (Page.tsx); the look is the `.settings-flat` block in
 * index.css.
 */

/** RowText: a row's title over its quiet second line; a label for the field it names when `htmlFor` is given. */
export function RowText({
	title,
	detail,
	htmlFor,
	danger = false,
	mono = false,
}: {
	title: ReactNode;
	detail?: ReactNode;
	htmlFor?: string;
	/** The second line says what is wrong. */
	danger?: boolean;
	/** The title is a name in the instrument face (a secret's, a variable's). */
	mono?: boolean;
}) {
	const inner = (
		<>
			<span className={mono ? "group-row-title font-mono text-sm" : "group-row-title"}>{title}</span>
			{detail !== undefined && detail !== null && detail !== "" && (
				<span className={danger ? "group-row-detail text-danger" : "group-row-detail"}>{detail}</span>
			)}
		</>
	);
	return htmlFor === undefined ? (
		<span className="group-row-text">{inner}</span>
	) : (
		<label className="group-row-text" htmlFor={htmlFor}>
			{inner}
		</label>
	);
}

/** OpenRow: a row that opens what it names (a page, a teammate): title, quiet line, quiet value, chevron; the whole row is the key. */
export function OpenRow({
	title,
	detail,
	value,
	icon,
	danger = false,
	label,
	tip,
	disabled = false,
	onOpen,
}: {
	title: ReactNode;
	detail?: ReactNode;
	/** Said quietly before the chevron (a count, a state). */
	value?: ReactNode;
	/** Before the title: a face, a dot. */
	icon?: ReactNode;
	danger?: boolean;
	/** The key's name for a screen reader, when the title alone does not say it. */
	label?: string;
	tip?: string;
	disabled?: boolean;
	onOpen(): void;
}) {
	return (
		<button type="button" className="group-row flat-open" aria-label={label} title={tip} disabled={disabled} onClick={onOpen}>
			{icon}
			<RowText title={title} detail={detail} danger={danger} />
			{value !== undefined && value !== null && value !== "" && <span className="flat-value">{value}</span>}
			<ChevronRightIcon className="flat-chevron" />
		</button>
	);
}

/** ListRow: one thing in a list (a desk, a secret, a source): its title and quiet line, its own keys and switch at the right. */
export function ListRow({
	title,
	detail,
	danger = false,
	mono = false,
	icon,
	children,
}: {
	title: ReactNode;
	detail?: ReactNode;
	danger?: boolean;
	mono?: boolean;
	/** Before the title: a state dot, a face. */
	icon?: ReactNode;
	/** The row's keys (`RowKey`), a switch, a value. */
	children?: ReactNode;
}) {
	return (
		<div className="group-row flat-list-row">
			{icon}
			<RowText title={title} detail={detail} danger={danger} mono={mono} />
			{children !== undefined && <span className="flat-keys">{children}</span>}
		</div>
	);
}

/** RowKey: a quiet text key at a row's right end; `danger` for one that takes something away. */
export function RowKey({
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
	label?: string;
	tip?: string;
	expanded?: boolean;
	type?: "button" | "submit";
}) {
	return (
		<button
			type={type}
			className={danger ? "flat-key flat-key-danger" : "flat-key"}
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

/** AddRow: the one way to add to a list, a quiet "+ Add …" row at the end of its group. */
export function AddRow({ label, disabled = false, onAdd }: { label: string; disabled?: boolean; onAdd(): void }) {
	return (
		<button type="button" className="group-row flat-add" disabled={disabled} onClick={onAdd}>
			<PlusIcon />
			{label}
		</button>
	);
}

/**
 * DocsKey: the one quiet way from a page to the docs page that explains it
 * (owner 2026-12-04: anything more than a few words belongs in the docs).
 * `path` is the docs-site slug, as `setup/computer` or `server/link/#link`.
 */
export function DocsKey({ path }: { path: string }) {
	return (
		<p className="group-hint">
			<button type="button" className="link-quiet" onClick={() => void openLink(`https://hotline.dev/docs/${path}`).catch(() => {})}>
				Docs ↗
			</button>
		</p>
	);
}

/** EmptyRow: what a list says while it is empty, being read, or could not be read. */
export function EmptyRow({ children }: { children: ReactNode }) {
	return <p className="group-row flat-empty">{children}</p>;
}

/** FieldRow: a form's row, its label in the left column and a real, quiet field filling the rest. */
export function FieldRow({ label, htmlFor, top = false, children }: { label: string; htmlFor?: string; top?: boolean; children: ReactNode }) {
	return (
		<div className={top ? "group-row flat-field-row items-start" : "group-row flat-field-row"}>
			{htmlFor === undefined ? (
				<span className="flat-field-label">{label}</span>
			) : (
				<label className="flat-field-label" htmlFor={htmlFor}>
					{label}
				</label>
			)}
			<div className="flat-field-control">{children}</div>
		</div>
	);
}

/** FormFoot: a form's last row, a quiet note on the left and its keys (Cancel, then the one that does it) on the right. */
export function FormFoot({ note, children }: { note?: ReactNode; children: ReactNode }) {
	return (
		<div className="group-row flat-form-foot">
			<span className="flat-form-note">{note}</span>
			{children}
		</div>
	);
}

/** Confirm: a step that takes something away, asked again in place: the key that keeps it, then the one that does it, in danger ink. */
export function Confirm({
	keep = "Keep",
	act,
	busy = false,
	holdKeep = false,
	onKeep,
	onAct,
}: {
	keep?: string;
	act: string;
	busy?: boolean;
	/** The keep key waits too while the act is under way. */
	holdKeep?: boolean;
	onKeep(): void;
	onAct(): void;
}) {
	return (
		<span className="flat-keys">
			<RowKey disabled={holdKeep && busy} onClick={onKeep}>
				{keep}
			</RowKey>
			<button type="button" className="control btn btn-sm text-danger" disabled={busy} onClick={onAct}>
				{act}
			</button>
		</span>
	);
}
