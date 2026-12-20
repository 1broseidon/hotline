import { Children, isValidElement, type ReactNode } from "react";
import { Footnote } from "./Rows";
import { usePageScope } from "./scope";

/**
 * Where a page's settings are kept: `computer` for what this window keeps on
 * this computer (the theme, the shortcuts), `desk` for what the active desk
 * keeps, by its short name. Undefined with only one desk in the window,
 * where saying so is noise.
 */
export type Scope = { computer: string; desk: string } | undefined;

/**
 * A settings group: its label over a panel of rows (settings.css). The
 * label's line says, a step quieter after it, where the group is kept when
 * that differs from the page, or a fact (`aside`, "2 ready"); never a
 * count, which the rows are. At its right it holds the group's keys
 * (`action`: "Add desk", "Add server"). Plain notes that close the group
 * (`Footnote` without a tone, last among its children) stand under the
 * panel, not in it. `removal` is a page's way out, its own last group,
 * drawn the same on every page.
 */
export function Group({
	title,
	where,
	aside,
	action,
	label,
	removal = false,
	children,
}: {
	/** The group's label; none for a sub-page's one list, whose title the page already says. */
	title?: string | undefined;
	/** Where this group is kept; said only when it is not where the page is. */
	where?: string | undefined;
	/** A fact after the label (a time checked, "2 ready"). */
	aside?: ReactNode;
	/** One key for the whole group ("Add desk", "Add phone"). */
	action?: ReactNode;
	/** The group's region name, when its title is not what a screen reader should hear. */
	label?: string | undefined;
	/** The page's way out: one red verb on the rows' right edge. */
	removal?: boolean;
	children?: ReactNode;
}) {
	const page = usePageScope();
	const differs = where !== undefined && where !== page;
	const fact = aside !== undefined && aside !== null && aside !== false;
	const all = Children.toArray(children);
	let cut = all.length;
	while (cut > 0) {
		const last = all[cut - 1];
		if (!isValidElement<{ tone?: unknown }>(last) || last.type !== Footnote || last.props.tone !== undefined) break;
		cut--;
	}
	return (
		<section className={removal ? "set-group set-removal" : "set-group"} aria-label={label ?? title}>
			{(title !== undefined || action !== undefined) && (
				<div className="set-group-head">
					<h3 className="set-group-label">
						{title !== undefined && <span className="set-group-title">{title}</span>}
						{differs && (
							<span className="set-group-aside set-where" title={`Kept on ${where}`}>
								<span className="sr-only">, kept on </span>
								{where}
							</span>
						)}
						{fact && <span className="set-group-aside">{aside}</span>}
					</h3>
					{action}
				</div>
			)}
			<div className="set-rows">{all.slice(0, cut)}</div>
			{cut < all.length && <div className="set-group-foot">{all.slice(cut)}</div>}
		</section>
	);
}
