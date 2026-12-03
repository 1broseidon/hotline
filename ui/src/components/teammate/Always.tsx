import { type Ref, useState } from "react";
import type { AccessGrowth, AlwaysGrant, AlwaysTold, BackendChoice } from "../../generated/contract";
import { wire } from "../../wire";
import { FoldRow, NESTED, RowText } from "./rows";

/**
 * The person's Always, as a teammate's settings show it (the desk's rule is
 * `session/consent.rs`): each sender's yes to hand it work without a card,
 * on the footings it was given for, which Hotline names by agent, and for
 * Hotline Agent by Whole machine. A receiver that stands elsewhere has it
 * paused, and the next request asks once; only Revoke takes it away.
 */

/** What a footing is called where the person chose it: the agent, or Whole machine. */
export function footingName(footing: string, backends: readonly BackendChoice[] | undefined): string {
	if (footing === "hotline") return "Hotline Agent";
	if (footing === "hotline+machine") return "Whole machine";
	return backends?.find((backend) => backend.id === footing)?.name ?? footing;
}

/** Names in a sentence: "A", "A and B", "A, B and C". */
export function namesSaid(names: readonly string[]): string {
	if (names.length < 2) return names[0] ?? "";
	return `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
}

/** The sender ids whose Always is paused where the receiver stands now. */
export function pausedSenders(always: readonly AlwaysGrant[] | undefined): string[] {
	return (always ?? []).filter((grant) => !grant.inForce).map((grant) => grant.from);
}

/**
 * The line where a teammate is moved somewhere some senders' Always does
 * not cover: who will ask once before handing it work there. Null when
 * every Always covers it, or there is none.
 */
export function asksOnceLine(senders: readonly string[], where: string, receiver: string): string | null {
	if (senders.length === 0) return null;
	return `${where}, ${namesSaid(senders)} will ask once before handing ${receiver} work.`;
}

const GREW: Record<AccessGrowth, string> = {
	workspace: "this workspace",
	folder: "this folder",
	computer: "its computer",
	secret: "this login",
	mcpServer: "this tool server",
};

/** The line under a change that grew what a teammate reaches while senders hand it work unasked. */
export function toldLine(told: AlwaysTold, nameOf: (id: string) => string, receiver: string): string {
	const senders = told.senders.map(nameOf);
	const hand = senders.length === 1 ? "hands" : "hand";
	return `${namesSaid(senders)} ${hand} ${receiver} work without asking. That now includes ${GREW[told.grew]}.`;
}

/**
 * One quiet line under a change, with the way to the Always it is about:
 * helper text with its key at the right content edge, as the menu's pages
 * draw one (index.css, `.group-hint:has(> .control)`). Without a way there
 * the line stands alone.
 */
export function ToldHint({ line, onShow }: { line: string; onShow?: (() => void) | undefined }) {
	if (onShow === undefined) return <p className="group-hint">{line}</p>;
	return (
		<div className="group-hint">
			<span>{line}</span>
			<button type="button" className="control btn-quiet btn-sm" onClick={onShow}>
				Collaboration
			</button>
		</div>
	);
}

/**
 * Permissions › Collaboration: each sender's Always to hand this teammate
 * work without asking, the footings it covers, and whether it is paused
 * where the teammate stands now. Revoke takes one away on all of them.
 */
export function CollaborationRows({
	personaId,
	always,
	currentFooting,
	nameOf,
	backends,
	open,
	onToggle,
	foldRef,
	disabled,
	onRefusal,
}: {
	personaId: string;
	always: readonly AlwaysGrant[];
	currentFooting: string;
	nameOf(id: string): string;
	backends: readonly BackendChoice[] | undefined;
	open: boolean;
	onToggle(): void;
	/** The fold's row, for the line under a change to bring into sight. */
	foldRef?: Ref<HTMLButtonElement> | undefined;
	disabled: boolean;
	onRefusal(text: string | null): void;
}) {
	const [revoking, setRevoking] = useState<string | null>(null);

	if (always.length === 0) {
		return (
			<div className="group-row">
				<RowText title="Collaboration" value="None" />
			</div>
		);
	}

	const revoke = (from: string) => {
		onRefusal(null);
		setRevoking(from);
		void wire
			.command("collaboration.revoke", { from, to: personaId })
			.catch((error: Error) => onRefusal(error.message))
			.finally(() => setRevoking(null));
	};

	return (
		<>
			<FoldRow ref={foldRef} title="Collaboration" value={always.map((grant) => nameOf(grant.from)).join(", ")} open={open} onToggle={onToggle} />
			{open &&
				always.map((grant) => {
					const covered = grant.footings.map((footing) => footingName(footing, backends)).join(", ");
					const value = grant.inForce ? `On ${covered}` : `On ${covered} · paused on ${footingName(currentFooting, backends)}`;
					// Two lines, the sender and what its Always covers, so a long list of agents is not cut to a fact's half row.
					return (
						<div className={NESTED} key={grant.from}>
							<span className="group-row-text">
								<span className="group-row-title">
									{nameOf(grant.from)}
									<span className="sr-only"> · </span>
								</span>
								<span className="group-row-detail">{value}</span>
							</span>
							<button
								type="button"
								className="control btn-quiet btn-sm"
								disabled={disabled || revoking !== null}
								onClick={() => revoke(grant.from)}
							>
								Revoke
							</button>
						</div>
					);
				})}
		</>
	);
}

/** Where a teammate stands, as the desk keys an Always: its agent, and for Hotline Agent whether Whole machine is on. */
export function footingOf(persona: { backendId: string; reach?: string | undefined }): string {
	if (persona.backendId !== "hotline") return persona.backendId;
	return persona.reach === "machine" ? "hotline+machine" : "hotline";
}
