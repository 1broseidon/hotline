import { useAnswer } from "../answering";
import { answerComms } from "../deskLinks";
import type { LinkAsk } from "../room";

/**
 * A linked desk's ask to turn this desk's side of "Allow cross-desk
 * communications" on: the desk's own notice, answered by the person, never a
 * teammate's turn. It names the asking desk as this desk names it and
 * nothing that desk wrote. Allow turns this side on; Deny keeps it off, and
 * that desk is not asked again for a day.
 */
export function LinkAskCard({ ask, desk }: { ask: LinkAsk; desk?: string | undefined }) {
	const { answering, failure, answer } = useAnswer(ask.key, false);
	const send = (allow: boolean) => answer(() => answerComms(ask.deskId, ask.from, ask.fromKey, allow, ask.wire));
	return (
		<div className="ask-card" data-kind="link-ask">
			<p className="ask-head">
				<span className="ask-headline">
					<b>{ask.name}</b> wants cross-desk communications
					{desk !== undefined && <span className="rail-desk">{desk}</span>}
				</span>
			</p>
			<p className="ask-why">Teammates can message across desks</p>
			<div className="card-actions">
				<button type="button" disabled={answering} className="control btn" onClick={() => send(true)}>
					Allow
				</button>
				<button type="button" disabled={answering} className="control btn" onClick={() => send(false)}>
					Deny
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
