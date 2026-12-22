import { useRef, useState } from "react";
import { useAnswer } from "../answering";
import { LOCAL_DESK } from "../desks";
import { ALLOW_CHOICES, ALLOW_FOR, answeredWords, answerWork, type WorkAsk } from "../deskWork";
import type { DeskAnswer, DeskAsk } from "../generated/contract";
import { ChevronDownIcon } from "../icons";
import { MenuButton } from "../ui/Menu";
import { WorkConsent } from "./WorkConsent";
import { visibleWords } from "./deskWords";
import { computerWord } from "./settings/format";

/** What a waiting file tool is called on the card, before its path or its pattern. */
const FILE_WORDS: Record<string, string> = { read: "Read", ls: "List", grep: "Search for", glob: "Find", write: "Write", edit: "Edit" };

/** The most lines of a command or a change the card shows before Show all. */
const CLAMP_LINES = 8;

type Line = { mark: string; text: string; /** Where a search looks, after its pattern. */ within?: string };

/** Each line of `text` under one mark, the mark drawn on its first line only for a command. */
function lines(text: string, mark: string, each: boolean): Line[] {
	return text.split("\n").map((line, at) => ({ mark: each || at === 0 ? mark : "", text: line }));
}

/**
 * A path as the card says it. Anywhere on the desk a relative path starts
 * at the home folder, `~`; in the teammate's own folder it starts there,
 * and the card says that folder over the well.
 */
function place(path: string, walled: boolean): string {
	if (walled) return path === "" ? "." : path;
	return path === "" || path === "." ? "~" : path;
}

/**
 * Where the work would happen, the card's second fact: in the teammate's
 * own folder (its Whole machine off), or anywhere on the desk. The desk
 * is named as the Devices group names it in its own window ("this Mac"),
 * and by its name in a window on another computer. A desk from before
 * reach was said reached anywhere.
 */
function reachWords(reach: DeskAsk["reach"] | undefined, desk: string, here: boolean): string {
	if (reach === "workspace") return "In its own folder";
	const word = computerWord();
	return `Anywhere on ${here && word !== "this browser" ? word : desk}`;
}

/**
 * Everything Once lets run, as the teammate sent it: a command's
 * lines after its prompt; a read's or a listing's path; a search's
 * pattern and where it looks; a write's or an edit's path, then what it
 * takes out and what it puts in.
 */
function shownLines(ask: DeskAsk): Line[] {
	const file = FILE_WORDS[ask.action];
	if (file === undefined) return lines(ask.text, "$", false);
	const walled = ask.reach === "workspace";
	if (ask.pattern != null) return [{ mark: file, text: ask.pattern, within: place(ask.text, walled) }];
	const rows: Line[] = [{ mark: file, text: place(ask.text, walled) }];
	if (ask.removed != null) rows.push(...lines(ask.removed, "−", true));
	if (ask.added != null) rows.push(...lines(ask.added, "+", true));
	return rows;
}

/**
 * The well: at most eight lines, then how many more there are and Show
 * all, which opens the rest in place. Nothing is cut without saying so.
 */
function AskLines({ rows }: { rows: Line[] }) {
	const [all, setAll] = useState(false);
	const cut = !all && rows.length > CLAMP_LINES;
	const shown = cut ? rows.slice(0, CLAMP_LINES) : rows;
	const more = rows.length - shown.length;
	return (
		<>
			<div className="ask-command" data-rows="">
				{shown.map((row, at) => (
					// biome-ignore lint/suspicious/noArrayIndexKey: the lines of one fixed text, never reordered.
					<p key={at} className="ask-row" data-mark={row.mark === "−" ? "out" : row.mark === "+" ? "in" : undefined}>
						<span className="ask-prompt" aria-hidden={row.mark === "$" || undefined}>
							{row.mark}
						</span>
						<span className="selectable">{visibleWords(row.text)}</span>
						{row.within !== undefined && (
							<>
								<span className="ask-prompt">in</span>
								<span className="selectable">{visibleWords(row.within)}</span>
							</>
						)}
					</p>
				))}
			</div>
			{cut && (
				<p className="ask-more ask-more-lines">
					<span>{more === 1 ? "1 more line" : `${more} more lines`}</span>
					<button type="button" className="composer-ask-next" onClick={() => setAll(true)}>
						Show all
					</button>
				</p>
			)}
		</>
	);
}

/**
 * A teammate on another desk asking to work on one of the person's desks:
 * that desk's own card, raised by the teammate's first ask and answered by
 * the person. It names the teammate and its desk as the asked desk knows
 * them, says in a quiet second line whether the work stays in the
 * teammate's own folder or may reach anywhere on the desk, and shows what
 * would run as it was sent. Allow for lets this teammate alone work there
 * with no card for a time, 15 minutes unless its menu says otherwise, or
 * runs the one thing shown with Once. Always is the desk's own setting,
 * changed to Always allow: from then on any teammate in the Space works
 * there with no card. Deny refuses what waits. Every window and phone of the person's shows the same card, and
 * the first answer wins: on the others the card says, for a moment, who
 * answered it and how, with no keys.
 */
export function WorkAskCard({ ask: { on, ask, key, answered }, desk }: { ask: WorkAsk; desk: string }) {
	const { answering, failure, answer } = useAnswer(key, answered !== undefined);
	const send = (choice: DeskAnswer) => answer(() => answerWork(on, ask.id, choice));
	const here = on === LOCAL_DESK;
	const [confirming, setConfirming] = useState<string | null>(null);
	const allowKey = useRef<HTMLSpanElement>(null);
	if (!desk.trim()) return <p className="ask-why" role="status">This desk is no longer available.</p>;
	return (
		<div className="ask-card" data-kind="desk-ask">
			<p className="ask-head">
				<span className="ask-headline">
					<b>{visibleWords(ask.name)}</b> on {visibleWords(ask.deskName)} wants to work on <b>{visibleWords(desk)}</b>
				</span>
				<span className="ask-reach">{reachWords(ask.reach, visibleWords(desk), here)}</span>
				{ask.reach === "machine" && ask.scope && <span className="ask-reach">Runs as {visibleWords(ask.scope.account)} on {visibleWords(desk)}.</span>}
			</p>
			{/* Its own folder is already said above; its long path says nothing more. */}
			{ask.directory != null && ask.reach !== "workspace" && (
				<p className="ask-in">
					in <span className="selectable">{visibleWords(ask.directory)}</span>
				</p>
			)}
			{ask.overwrite != null && <p className="ask-why">{ask.overwrite ? "Replaces the file if it exists." : "Creates a new file only."}</p>}
			{ask.replaceAll != null && <p className="ask-why">{ask.replaceAll ? "Replaces every match." : "Requires exactly one match."}</p>}
			<AskLines rows={shownLines(ask)} />
			{ask.more > 0 && answered === undefined && <p className="ask-more">{ask.more === 1 ? "1 more is waiting" : `${ask.more} more are waiting`}</p>}
			{answered !== undefined ? (
				<p className="ask-why" role="status">{visibleWords(answeredWords(answered))}</p>
			) : confirming === key && ask.scope ? (
				<WorkConsent card desk={desk} scope={ask.scope} cancel={() => setConfirming(null)} confirm={() => {
					setConfirming(null);
					send("always");
				}} />
			) : (
				<div className="card-actions">
					<span ref={allowKey} className="split-key">
						<button type="button" disabled={answering} className="control btn-primary" onClick={() => send(ALLOW_FOR)}>
							Allow for 15m
						</button>
						<MenuButton
							className="control btn-primary"
							on={allowKey}
							label="Allow for how long"
							align="start"
							disabled={answering}
							entries={ALLOW_CHOICES.map((one) => ({ kind: "item", id: one.answer, text: one.name, onSelect: () => send(one.answer) }))}
						>
							<ChevronDownIcon />
						</MenuButton>
					</span>
					{ask.scope && <button type="button" disabled={answering} className="control btn" onClick={() => setConfirming(key)}>
						Always
					</button>}
					<button type="button" disabled={answering} className="control btn" onClick={() => send("deny")}>
						Deny
					</button>
				</div>
			)}
			{failure !== null && (
				<p role="alert" className="mt-2 text-sm text-danger">
					{failure}
				</p>
			)}
		</div>
	);
}
