import type { ReactNode } from "react";
import { SectionRule } from "../thread/Spine";
import { usePageScope } from "./scope";

/**
 * Where a page's settings are kept: `computer` for what this window keeps on
 * this computer (the theme, the shortcuts), `desk` for what the active desk
 * keeps, by its short name. Undefined with only one desk in the window,
 * where saying so is noise.
 */
export type Scope = { computer: string; desk: string } | undefined;

/**
 * A settings group: its name in the instrument face on a hairline that runs
 * to the right edge, as the menu pane's sections are (`SectionRule`), and
 * its rows under it, hairlines between them. The rule's end holds one
 * thing: a list's count, where the group is kept when that differs from the
 * page, a fact (`aside`), or one group key (`action`).
 */
export function Group({
	title,
	count,
	where,
	aside,
	action,
	label,
	children,
}: {
	/** The group's label on its rule; none for a sub-page's one list, whose title the page already says. */
	title?: string | undefined;
	/** How many the list holds, in tabular mono. */
	count?: number | string | undefined;
	/** Where this group is kept; said only when it is not where the page is. */
	where?: string | undefined;
	/** A fact at the rule's end, in the rule's mono (a time checked). */
	aside?: ReactNode;
	/** One key for the whole group ("Make all available", "Link a phone"). */
	action?: ReactNode;
	/** The group's region name, when its title is not what a screen reader should hear. */
	label?: string | undefined;
	children?: ReactNode;
}) {
	const page = usePageScope();
	const differs = where !== undefined && where !== page;
	return (
		<section className="set-group" aria-label={label ?? title}>
			{title !== undefined && (
			<SectionRule
				level={3}
				className="set-rule"
				title={title}
				count={action === undefined ? count : undefined}
				aside={
					differs || aside !== undefined || action !== undefined ? (
						<>
							{differs && (
								<span className="set-rule-aside set-where" title={`Kept on ${where}`}>
									<span className="sr-only">, kept on </span>
									{where}
								</span>
							)}
							{aside !== undefined && aside !== null && <span className="set-rule-aside">{aside}</span>}
							{action !== undefined && count !== undefined && <span className="spine-rule-count">{count}</span>}
							{action}
						</>
					) : undefined
				}
			/>
			)}
			<div className="set-rows">{children}</div>
		</section>
	);
}
