import { type ReactNode, useState } from "react";
import { ArrowLeftIcon, PencilIcon } from "../../icons";
import { openLink } from "../../native";
import { BackKey, Band } from "../../ui/Band";
import { Scroll } from "../../ui/Scroll";
import { PageScope } from "./scope";

/*
 * A settings page (settings.css): the band the window drags by, then one
 * column with the page's head and its groups. The head: a small "← Parent"
 * over a sub-page's title, the title (renamed in place where the thing can
 * be renamed), and one quiet line of live state under it. At the title's
 * right, the page's one action, where its settings are kept, said once for
 * the page, and one quiet way to the docs.
 */


/** A sub-page's way back: the parent's name after an arrow, over the title. */
export type Back = { label: string; onBack(): void };

/** A title that is renamed in place: what the field is called, how long a name may be, and the save. */
export type Rename = {
	/** The field's name for a screen reader ("Space name"). */
	label: string;
	maxLength: number;
	/** Saved empty, the thing goes by its own name again; otherwise an empty name is not saved. */
	empty?: boolean;
	busy?: boolean;
	onRename(name: string): void;
};

export function SettingsPage({
	title,
	rename,
	meta,
	actions,
	scope,
	inSpace = false,
	docs,
	back,
	onBack,
	children,
}: {
	title: string;
	/** The title is a name the person can change: pressed, it is a field. */
	rename?: Rename | undefined;
	/** Live state in five words or fewer; nothing when the page has none to say. */
	meta?: ReactNode;
	actions?: ReactNode;
	/** Where the page's settings are kept (a desk's short name, or this Mac); undefined with one desk in the window. */
	scope?: string | undefined;
	/** The scope is a Space's name: what is set here is kept in it, for every desk. */
	inSpace?: boolean;
	/** The docs-site slug that explains this page ("setup/tools/#web-search"). */
	docs?: string | undefined;
	/** A sub-page's way back to the page it is under. */
	back?: Back | undefined;
	/** The window's way back out of settings, when it has one (a key in the band). */
	onBack?: (() => void) | undefined;
	children: ReactNode;
}) {
	const shown = meta !== undefined && meta !== null && meta !== "" && meta !== false;
	return (
		<div className="pane set-pane">
			<Band>{onBack !== undefined && <BackKey onBack={onBack} />}</Band>
			<Scroll>
				<div className="set-column">
					<header className="set-head">
						{back !== undefined && (
							<button type="button" className="set-back" onClick={back.onBack}>
								<ArrowLeftIcon />
								{back.label}
							</button>
						)}
						<div className="set-title-row">
							{rename === undefined ? <h2 className="set-title selectable">{title}</h2> : <EditableTitle key={title} title={title} rename={rename} />}
							{actions && <span className="set-end">{actions}</span>}
							{(scope !== undefined || docs !== undefined) && (
								<span className="set-head-aside">
									{scope !== undefined && (
										<span className="set-scope" title={`Kept ${inSpace ? "in" : "on"} ${scope}`}>
											<span className="sr-only">Kept {inSpace ? "in" : "on"} </span>
											{scope}
										</span>
									)}
									{docs !== undefined && <DocsLink path={docs} />}
								</span>
							)}
						</div>
						{shown && <p className="set-meta">{meta}</p>}
					</header>
					<PageScope.Provider value={scope}>{children}</PageScope.Provider>
				</div>
			</Scroll>
		</div>
	);
}

/**
 * The title as a key: pressed (or Enter on it), it becomes a field of the
 * same size. Enter or leaving it saves a changed name, Esc keeps the old.
 */
function EditableTitle({ title, rename }: { title: string; rename: Rename }) {
	const [editing, setEditing] = useState(false);
	const [name, setName] = useState(title);
	const save = () => {
		setEditing(false);
		const next = name.trim();
		if (next === title.trim() || (next === "" && !rename.empty)) {
			setName(title);
			return;
		}
		rename.onRename(next);
	};
	if (editing)
		return (
			<h2 className="set-title">
				<input
					className="set-title-field"
					aria-label={rename.label}
					maxLength={rename.maxLength}
					autoComplete="off"
					spellCheck={false}
					// biome-ignore lint/a11y/noAutofocus: the field opens on a press of the title, which wants a name typed next.
					autoFocus
					value={name}
					onFocus={(event) => event.currentTarget.select()}
					onChange={(event) => setName(event.target.value)}
					onBlur={save}
					onKeyDown={(event) => {
						if (event.key === "Enter") event.currentTarget.blur();
						if (event.key === "Escape") {
							event.stopPropagation();
							setName(title);
							setEditing(false);
						}
					}}
				/>
			</h2>
		);
	return (
		<h2 className="set-title">
			<button type="button" className="set-title-edit" aria-label={`Rename ${title}`} title="Rename" disabled={rename.busy} onClick={() => setEditing(true)}>
				<span>{title}</span>
				<PencilIcon />
			</button>
		</h2>
	);
}

/** The page's one way to the docs page that explains it: anything over a few words lives there. */
function DocsLink({ path }: { path: string }) {
	return (
		<button type="button" className="set-docs" title="Open the docs" onClick={() => void openLink(`https://hotline.dev/docs/${path}`).catch(() => {})}>
			Docs ↗
		</button>
	);
}
