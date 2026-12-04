import type { ReactNode } from "react";
import { SectionRule } from "../thread/Spine";

/**
 * Where a page's settings are kept, to say at the end of each group's rule:
 * `computer` for what this window keeps on this computer (the theme, the
 * shortcuts), `desk` for what the active desk keeps, by its short name.
 * Undefined with only one desk in the window, where saying so is noise.
 */
export type Scope = { computer: string; desk: string } | undefined;

/**
 * A flat settings page's group: its name on a hairline that runs to the
 * right edge, as the menu pane's sections are (`SectionRule`), and its rows
 * on the page under it, no card. `where`, when given, ends the rule quietly.
 */
export function FlatGroup({ title, where, children }: { title: string; where?: string | undefined; children: ReactNode }) {
	return (
		<section className="flat-group">
			<SectionRule
				level={3}
				className="flat-rule"
				title={title}
				aside={
					where === undefined ? undefined : (
						<span className="flat-where" title={`Kept on ${where}`}>
							<span className="sr-only">, kept on </span>
							{where}
						</span>
					)
				}
			/>
			<div className="flat-rows">{children}</div>
		</section>
	);
}
