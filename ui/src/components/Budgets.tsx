import { useEffect, useState } from "react";
import { useCommitOnLeave } from "../commitOnLeave";
import type { BudgetKind, CapabilityOptions, SpendingBudget, SpendingKind } from "../generated/contract";
import { budgetsPatch, limitText, limitsOf, type Limits } from "../budgets";
import { Refusal, refused, type Refused } from "../ui/Refusal";
import { parseCap, usd } from "../useFor";
import { wire } from "../wire";
import { Group } from "./settings/Group";
import { SettingsPage } from "./settings/Page";
import { Footnote, NumberField, OpenRow, Row, Value } from "./settings/Rows";

type Spending = CapabilityOptions["spending"];

const BUDGETS: Record<BudgetKind, string> = {
	chat: "Chat",
	voice: "Voice",
	images: "Images",
};

const LINES: Record<SpendingKind, string> = {
	teammates: "Teammates",
	callAssistant: "Call assistant",
	transcription: "Transcription",
	speech: "Speech",
};

/** What a budget's limits come to, as its row says them at the right. */
function capWords(budget: SpendingBudget): string {
	return limitText(budget);
}

/**
 * What paid use has cost, as three budgets: Chat, Voice and Images, in
 * Providers' Use and spending. Only a key billed per use counts; a
 * subscription or a model on this computer costs nothing here. Each row
 * says what was spent under its name and its limit at the right, and opens
 * its page, where the limits are set. A budget has no limit until one is
 * set, and 0 turns its paid use off.
 */
export function BudgetRows({ spending, onOpen }: { spending: Spending; onOpen(kind: BudgetKind): void }) {
	return (
		<>
			{spending.budgets.map((budget) => {
				const cap = capWords(budget);
				return (
					<OpenRow
						key={budget.kind}
						title={`${BUDGETS[budget.kind]} budget`}
						detail={
							<span className="set-mono">
								{usd(budget.spentDayUsd)} today · {usd(budget.spentMonthUsd)} this month
							</span>
						}
						tip={`${usd(budget.spentDayUsd)} today · ${usd(budget.spentMonthUsd)} this month`}
						value={cap}
						valueMono={cap !== "No limit" && cap !== "Off"}
						label={`${BUDGETS[budget.kind]} budget: ${cap}`}
						onOpen={() => onOpen(budget.kind)}
					/>
				);
			})}
		</>
	);
}

/** One budget's page: what it went on, and its two limits. */
export function BudgetPage({
	budget,
	spending,
	where,
	onBack,
	onChanged,
}: {
	budget: SpendingBudget;
	spending: Spending;
	where: string | undefined;
	onBack(): void;
	onChanged(): void;
}) {
	const [refusal, setRefusal] = useState<Refused | null>(null);
	// Answers whether the desk took the limit, so the box can put back the
	// one it still has. A limit committed as the page closes has no page to
	// say a refusal on; the budget's row reads the desk's limits, which only
	// a write that landed reloads, so it never shows the refused one.
	const write = (kind: BudgetKind, next: Limits): Promise<boolean> => {
		setRefusal(null);
		return wire
			.command("settings.update", { patch: { spending: budgetsPatch(spending, kind, next) } })
			.then(() => {
				onChanged();
				return true;
			})
			.catch((error: unknown) => {
				setRefusal(refused("Couldn't save the limit", error));
				return false;
			});
	};
	const name = BUDGETS[budget.kind];
	return (
		<SettingsPage title={`${name} budget`} back={{ label: "Providers", onBack }} meta={`${usd(budget.spentDayUsd)} today · ${capWords(budget)}`} scope={where}>
			<Group title="Spent">
				<Row title="Today">
					<Value mono>{usd(budget.spentDayUsd)}</Value>
				</Row>
				<Row title="This month">
					<Value mono>{usd(budget.spentMonthUsd)}</Value>
				</Row>
				{/* What it went on, by source, only when there is more than one: a single source is the total above. */}
				{budget.lines.length > 1 &&
					budget.lines.map((line) => (
						<Row key={line.kind} title={LINES[line.kind]}>
							<Value mono>{`${usd(line.dayUsd)} today · ${usd(line.monthUsd)} this month`}</Value>
						</Row>
					))}
				<Footnote>Counts per-use keys only</Footnote>
			</Group>
			<Group title="Limits">
				<Row title="Daily limit" detail="Dollars a day">
					<Cap label={`${name} daily limit`} value={limitsOf(budget).dayUsd} onCommit={(dayUsd) => write(budget.kind, { ...limitsOf(budget), dayUsd })} />
				</Row>
				<Row title="Monthly limit" detail="Dollars a month">
					<Cap label={`${name} monthly limit`} value={limitsOf(budget).monthUsd} onCommit={(monthUsd) => write(budget.kind, { ...limitsOf(budget), monthUsd })} />
				</Row>
				<Footnote>{spending.unavailable === undefined ? "Empty is no limit · 0 is off" : "Some spending unread · totals low"}</Footnote>
			</Group>
			{refusal !== null && <Refusal {...refusal} />}
		</SettingsPage>
	);
}

function shown(amount: number | null): string {
	return amount === null ? "" : amount.toFixed(2);
}

/**
 * A limit typed in, saved on Enter or when you leave it. Empty is no limit;
 * 0 turns paid use off. A limit the desk refused goes back to the one it
 * has, unless something else has been typed since: the budget's own value
 * did not move, so the effect that follows it never would.
 */
function Cap({ label, value, onCommit }: { label: string; value: number | null; onCommit(usd: number | null): Promise<boolean> }) {
	const [text, setText] = useState(shown(value));

	useEffect(() => {
		setText(shown(value));
	}, [value]);

	const commit = () => {
		const next = text.trim() === "" ? null : parseCap(text);
		if (next === null && text.trim() !== "") {
			setText(shown(value));
			return;
		}
		setText(shown(next));
		if (next === value) return;
		void onCommit(next).then((saved) => {
			if (!saved) setText((now) => (now === shown(next) ? shown(value) : now));
		});
	};
	useCommitOnLeave(commit);

	// Dollars are the row's line ("Dollars a day"): the box holds the amount, or a quiet None.
	return <NumberField decimal label={label} placeholder="None" value={text} width={6} onChange={setText} onCommit={commit} />;
}
