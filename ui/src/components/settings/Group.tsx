import type { ReactNode } from "react";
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
 * label's line says, a step quieter after it, a list's count, where the
 * group is kept when that differs from the page, or a fact (`aside`); at
 * its right it holds one small key for the whole group (`action`).
 * `removal` is a page's way out, its own last group, drawn the same on
 * every page.
 */
export function Group({
	title,
	count,
	where,
	aside,
	action,
	label,
	removal = false,
	children,
}: {
	/** The group's label; none for a sub-page's one list, whose title the page already says. */
	title?: string | undefined;
	/** How many the list holds, quiet after the label. */
	count?: number | string | undefined;
	/** Where this group is kept; said only when it is not where the page is. */
	where?: string | undefined;
	/** A fact after the label (a time checked). */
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
	return (
		<section className={removal ? "set-group set-removal" : "set-group"} aria-label={label ?? title}>
			{(title !== undefined || action !== undefined) && (
				<div className="set-group-head">
					<h3 className="set-group-label">
						{title !== undefined && <span className="set-group-title">{title}</span>}
						{count !== undefined && <span className="set-group-aside set-group-count">{count}</span>}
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
			<div className="set-rows">{children}</div>
		</section>
	);
}
