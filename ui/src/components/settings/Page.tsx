import type { ReactNode } from "react";
import { BackKey, Band } from "../../ui/Band";
import { Scroll } from "../../ui/Scroll";

/**
 * FlatPage: a settings page or a page under one (a provider, a server, a
 * skill): its band with the back key when there is one and the 22px title
 * with air over it, then the flat column its groups stand in, no cards.
 */
export function FlatPage({ title, onBack, children }: { title: string; onBack?: (() => void) | undefined; children: ReactNode }) {
	return (
		<div className="pane">
			<Band>
				{onBack !== undefined && <BackKey onBack={onBack} />}
				<h2 className="pane-title settings-flat-title min-w-0 flex-1 truncate pl-1 font-semibold">{title}</h2>
			</Band>
			<Scroll>
				<div className="pane-column settings-flat flex flex-col">{children}</div>
			</Scroll>
		</div>
	);
}
