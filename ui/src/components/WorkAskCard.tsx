import { useAnswer } from "../answering";
import { answerWork, type WorkAsk } from "../deskWork";
import type { DeskAnswer } from "../generated/contract";
import { visibleWords } from "./deskWords";

/** What a waiting file action is called on the card, before its path. */
const FILE_WORDS: Record<string, string> = { read: "Read", ls: "List", search: "Search", edit: "Edit", preview: "Preview" };

/**
 * A teammate on another desk asking to work on one of the person's desks:
 * that desk's own card, raised by the teammate's first ask and answered by
 * the person. It names the teammate and its desk as the asked desk knows
 * them, and shows the first command or file as it was sent. Deny refuses
 * what waits. Allow once runs the one thing shown. Always allow lets this
 * teammate work there with no card until it is removed in Settings.
 */
export function WorkAskCard({ ask: { on, ask, key }, desk }: { ask: WorkAsk; desk: string }) {
	const { answering, failure, answer } = useAnswer(key, false);
	const send = (choice: DeskAnswer) => answer(() => answerWork(on, ask.id, choice));
	const file = FILE_WORDS[ask.action];
	return (
		<div className="ask-card" data-kind="desk-ask">
			<p className="ask-head">
				<span className="ask-headline">
					<b>{visibleWords(ask.name)}</b> on {visibleWords(ask.deskName)} wants to work on <b>{desk}</b>
				</span>
			</p>
			<p className="ask-command">
				<span className="ask-prompt" aria-hidden="true">
					{file === undefined ? "$" : file}
				</span>
				<span className="selectable">{visibleWords(ask.text || ".")}</span>
			</p>
			{ask.more > 0 && <p className="ask-more">{ask.more === 1 ? "1 more is waiting" : `${ask.more} more are waiting`}</p>}
			<div className="card-actions">
				<button type="button" disabled={answering} className="control btn" onClick={() => send("deny")}>
					Deny
				</button>
				<button type="button" disabled={answering} className="control btn" onClick={() => send("once")}>
					Allow once
				</button>
				<button type="button" disabled={answering} className="control btn" onClick={() => send("always")}>
					Always allow
				</button>
			</div>
			{failure !== null && (
				<p role="alert" className="mt-2 text-sm text-danger">
					{failure}
				</p>
			)}
		</div>
	);
}
