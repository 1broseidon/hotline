import { createContext, type ReactNode, useContext } from "react";
import { createPortal } from "react-dom";
import type { PaneKind } from "../../threadKinds";
import { Avatar } from "../../ui/Avatar";
import { Band } from "../../ui/Band";
import type { RosterEntry } from "../../wire";
import { FloatBack, NamePill, PillRow } from "../NamePill";
import { FollowWindow } from "../FollowWindow";
import { Markdown } from "../Markdown";
import { Clamped, type FactRows, Facts, SectionRule, SpineHead } from "./Spine";

/*
 * The frame every thread's pane is drawn in (docs/design/thread-panes.html),
 * on the pane's one skeleton (./Spine.tsx): a head that says what the thread
 * is and how it stands, the task or request it was handed, its work as it
 * happens, and what came of it. Each kind's pane is these parts in its own
 * order; none of them knows the kind.
 */

/**
 * Where a thread stands when it is open in the conversation's place (owner's
 * answer 3, 2026-11-29): the count key for its band's right, and the menu's
 * place for its verbs (End thread, Loop in…, Stop), under the menu's tree
 * while the menu is open. With the menu closed the verbs stay in the band.
 */
export const ThreadPlace = createContext<{ menuKey: ReactNode; verbs: HTMLElement | null; onPill?: (() => void) | undefined }>({ menuKey: null, verbs: null });

/** Whose thread is on screen, as `ThreadPage` says it: the face in the band's pill. */
export const ThreadNamed = createContext<{ entry: RosterEntry } | null>(null);

/** A thread's standing as the pill says it under its title, from the word the pane gives its state. */
const STANDING: Record<string, string> = { live: "Open", closed: "Ended", earlier: "Earlier" };
export const standingOf = (state: string): string => STANDING[state] ?? `${state[0]?.toUpperCase() ?? ""}${state.slice(1)}`;

/**
 * A thread's band in the conversation's place, floating as the
 * conversation's is: a round back key to the conversation at the left, the
 * pill with the teammate's face, the thread's title and its kind and standing
 * under it, and at the right its verbs (`children`, wherever the menu keeps
 * them) and the count key. The kind's word stays the band's heading for a
 * reader, unseen, since the pill says it.
 */
export function ThreadBand({
	title,
	kind,
	state,
	standing,
	onBack,
	children,
}: {
	/** What the thread is called: its task, a call's title, who a pair is with. */
	title: string;
	kind: PaneKind;
	state: string;
	/** Where it stands, said under its title; else the state's own word. */
	standing?: string | undefined;
	onBack(): void;
	children?: ReactNode;
}) {
	const place = useContext(ThreadPlace);
	const named = useContext(ThreadNamed);
	const said = standing ?? standingOf(state);
	return (
		<Band floating>
			<PillRow
				left={
					<>
						<FloatBack onBack={onBack} />
						<BandKind kind={kind} state={state} unseen />
					</>
				}
				pill={
						<NamePill
							entry={named?.entry}
							title={title}
							line={{ text: `${kind.word} · ${said}`, tone: said === "Needs you" ? "needs" : said === "Failed" ? "danger" : undefined }}
							hint={place.onPill === undefined ? "Thread" : "Teammate settings"}
							onPress={place.onPill ?? onBack}
						/>
				}
				right={
					<>
						{place.verbs === null ? children : createPortal(children, place.verbs)}
						{place.menuKey}
					</>
				}
			/>
		</Band>
	);
}

/**
 * The band's heading on a page: the kind's word alone, starting on the text
 * edge; on a thread, for a reader only (`unseen`), since the pill says it
 * under the thread's title. The state is kept for a reader in the heading's
 * name.
 */
export function BandKind({ kind, state, unseen = false }: { kind: PaneKind; state: string; unseen?: boolean }) {
	return (
		<h2 className={unseen ? "band-kind sr-only" : "band-kind min-w-0 flex-1 truncate pl-1 font-mono text-sm font-medium text-ink"} aria-label={`${kind.word}, ${state}`}>
			{kind.word}
		</h2>
	);
}

/** Who handed a thread its task, as its card names them. */
export type From = { personaId: string; name: string; hash?: string | undefined };

/**
 * Under the band, on every thread's pane: the state line (`StateLine`), then
 * at most three facts as rows of a label and its value; on an inbox item, its
 * title on the text edge over them (a thread's is its band's pill). Spacing,
 * not a hairline, closes the head.
 */
export function PaneHead({ title, line, facts = [] }: { title?: string; line: ReactNode; facts?: FactRows }) {
	return (
		<>
			<SpineHead title={title} state={line} />
			<Facts rows={facts} />
		</>
	);
}

/**
 * What the thread was handed, and by whom: a subagent's task, a handoff's
 * request, an item's message, the inbox message a work thread was picked up
 * from, which `onOpen` opens in the pane. Its words at reading size on a
 * rule, real bullets where it has a list; six lines of it, with Show all
 * only when there is more (`Clamped`).
 */
export function TaskCard({
	eyebrow,
	from,
	text,
	aside,
	onOpen,
}: {
	eyebrow: string;
	from?: From | undefined;
	text: string;
	/** Said at the rule's end in place of the face: an item's who and what. */
	aside?: ReactNode;
	/** Opens what the words came from, by "Open ›" at the rule's end: a work thread's message. */
	onOpen?: (() => void) | undefined;
}) {
	return (
		<section className="pane-task" aria-label={eyebrow}>
			<SectionRule
				title={eyebrow}
				aside={
					<>
						{aside ??
							(from !== undefined && (
								<span className="pane-task-from">
									<Avatar id={from.personaId} name={from.name} size={16} hash={from.hash} />
									{from.name}
								</span>
							))}
						{onOpen !== undefined && (
							<button type="button" className="pane-task-open" title="Open the message" onClick={onOpen}>
								Open ›
							</button>
						)}
					</>
				}
			/>
			<Clamped className="spine-said" watch={text}>
				<Markdown text={text} />
			</Clamped>
		</section>
	);
}

/**
 * The thread's work as it happens, steps and words in one stream: it follows
 * the newest until the person scrolls up, and Latest takes them back down.
 */
export function LiveStream({
	following,
	count,
	content,
	live,
	children,
}: {
	/** What the stream is of: a new one starts at its newest. */
	following: string | undefined;
	count: number;
	/** Changes when what is shown changes, including words growing in place. */
	content: unknown;
	/** The work is still going. */
	live: boolean;
	children: ReactNode;
}) {
	return (
		<FollowWindow following={following} count={count} content={content} frame="pane-stream" back="Latest" live={live}>
			{children}
		</FollowWindow>
	);
}

/** What came of the work, closing the stream: a section ("Result", how long at the rule's end), and the words on a rule. */
export function ResultCard({ eyebrow, aside, text }: { eyebrow: string; aside?: string | undefined; text: string }) {
	return (
		<section className="pane-result" aria-label={eyebrow}>
			<SectionRule title={eyebrow} count={aside} />
			<div className="spine-said selectable">
				<Markdown text={text} />
			</div>
		</section>
	);
}
