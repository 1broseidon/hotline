import type { ReactNode } from "react";
import { ArrowLeftIcon } from "../../icons";
import { openLink } from "../../native";
import { BackKey, Band } from "../../ui/Band";
import { Scroll } from "../../ui/Scroll";
import { PageScope } from "./scope";

/*
 * A settings page (settings.css): the band the window drags by, then one
 * column with the page's head and its groups. The head is the menu pane's
 * (item.png): a "← Parent" line over a sub-page's title, the title, and a
 * mono line of live state under it. At the title's right, on its baseline,
 * where the page's settings are kept, said once for the page, and one quiet
 * way to the docs.
 */


/** A sub-page's way back: the parent's name after an arrow, over the title. */
export type Back = { label: string; onBack(): void };

export function SettingsPage({
	title,
	meta,
	actions,
	scope,
	docs,
	back,
	onBack,
	children,
}: {
	title: string;
	/** Live state in five words or fewer, in the instrument face; nothing when the page has none to say. */
	meta?: ReactNode;
	actions?: ReactNode;
	/** Where the page's settings are kept (a desk's short name, or this Mac); undefined with one desk in the window. */
	scope?: string | undefined;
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
							<h2 className="set-title selectable">{title}</h2>
							{actions && <span className="set-end">{actions}</span>}
							{(scope !== undefined || docs !== undefined) && (
								<span className="set-head-aside">
									{scope !== undefined && (
										<span className="set-scope" title={`Kept on ${scope}`}>
											<span className="sr-only">Kept on </span>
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

/** The page's one way to the docs page that explains it: anything over a few words lives there. */
function DocsLink({ path }: { path: string }) {
	return (
		<button type="button" className="set-docs" title="Open the docs" onClick={() => void openLink(`https://hotline.dev/docs/${path}`).catch(() => {})}>
			Docs ↗
		</button>
	);
}
