import { useEffect, useRef } from "react";
import type { DeskWorkScope } from "../generated/contract";
import { visibleWords } from "./deskWords";
import { RowText } from "./settings/Rows";

export const OWNER_NOTICE = "An unlocked owner can change Never allow and read commands on every desk. A desktop can approve its own requests. If you lose a device, remove it, check settings and activity on every desk and replace exposed keys. Removal takes effect as each desk learns of it. It cannot undo earlier actions.";

/** Always covers future teammates too, even on a card asking only for its own folder. */
export function WorkConsent({ desk, scope, card = false, cancel, confirm }: {
	desk: string;
	scope: DeskWorkScope;
	card?: boolean;
	cancel(): void;
	confirm(): void;
}) {
	const safe = useRef<HTMLButtonElement>(null);
	useEffect(() => { safe.current?.focus(); }, []);
	const name = visibleWords(desk);
	const title = `Always allow on ${name}?`;
	const detail = !card ? `Current and future teammates in ${visibleWords(scope.space)} can work here without asking. Whole machine access includes ${visibleWords(scope.account)}’s files and secrets${scope.server ? ", including Hotline’s server keys" : ""}.` : `Every teammate on the other desks in ${visibleWords(scope.space)}, now and later, can work on ${name} without asking. Each stays in its own folder unless it has Whole machine. With Whole machine it can run commands as ${visibleWords(scope.account)} and reach everything that account can, including saved secrets.${scope.server ? " That includes Hotline’s own keys on this server." : ""}`;
	return (
		<div className={card ? "ask-confirm" : "set-row set-confirm"} data-confirm="" data-stack={card ? undefined : ""}>
			{card ? <><strong>{title}</strong><p className="ask-why">{detail}</p></> : <RowText title={title} detail={detail} whole />}
			<span className={card ? "card-actions" : "set-end"}>
				<button type="button" ref={safe} className={card ? "control btn" : "set-key set-key-inline"} onClick={cancel}>Cancel</button>
				<button type="button" className={card ? "control btn" : "set-key set-key-inline"} onClick={confirm}>Always allow</button>
			</span>
		</div>
	);
}
