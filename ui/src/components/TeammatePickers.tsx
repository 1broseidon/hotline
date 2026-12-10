import { type CSSProperties, type KeyboardEvent, type ReactNode, type Ref, useEffect, useId, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { type AgentRow, SETUP_DOCS } from "../agents";
import { GOALS } from "../goals";
import { CheckIcon, SparkleIcon } from "../icons";
import { openLink } from "../native";
import { Scroll } from "../ui/Scroll";
import { wire } from "../wire";
import { StripMark, StripMore } from "./AgentSwitcher";
import { InfoTip, NOT_INSTALLED, sheetKeys } from "./SheetParts";
import { WizardMark } from "./TeammateForm";

/*
 * The new teammate form's two choices (TeammateForm.tsx): what it runs on,
 * as the Agent page's strip of circles, and what it helps with, as chips
 * over the goal's own words.
 */

/**
 * Moves the choice along a row of radios with the arrows, as native radios
 * do: the next one is focused and chosen, round from either end.
 */
function onRadioKey(event: KeyboardEvent<HTMLElement>): void {
	const back = event.key === "ArrowLeft" || event.key === "ArrowUp";
	if (!back && event.key !== "ArrowRight" && event.key !== "ArrowDown") return;
	const radios = [...event.currentTarget.querySelectorAll<HTMLElement>("[role=radio]")];
	const from = radios.indexOf(event.target as HTMLElement);
	if (from < 0) return;
	event.preventDefault();
	const next = radios[(from + (back ? -1 : 1) + radios.length) % radios.length];
	next?.focus();
	next?.click();
}

/**
 * Runs on: a circle per agent, the one chosen filled and ringed, one that
 * needs something first dimmed (from the plus only), and a last circle that
 * opens the other agents. One tab stop; the arrows move the choice. Under
 * the row, the choice in words.
 */
export function RunsOnPicker({
	circles,
	chosen,
	line,
	lineTip,
	others,
	onChoose,
	onOthers,
	othersRef,
}: {
	circles: { row: AgentRow; dim: boolean }[];
	chosen: string | undefined;
	/** The choice in words ("Hotline Agent · GPT-5.5"). */
	line: ReactNode;
	lineTip?: string | undefined;
	/** There are agents past these: the last circle opens them. */
	others: boolean;
	onChoose(id: string): void;
	onOthers(): void;
	othersRef: Ref<HTMLButtonElement>;
}) {
	const label = useId();
	const stop = circles.some(({ row }) => row.id === chosen) ? chosen : circles[0]?.row.id;
	return (
		<div className="wz-runs">
			<p className="label" id={label}>
				Runs on
			</p>
			<div className="wz-circles" style={{ "--tabs": circles.length + (others ? 1 : 0) } as CSSProperties}>
				{circles.length > 0 && (
					<div className="wz-circle-group" role="radiogroup" aria-labelledby={label} onKeyDown={onRadioKey}>
						{circles.map(({ row, dim }) => {
							const on = row.id === chosen;
							return (
								// biome-ignore lint/a11y/useSemanticElements: a circle holding an agent's mark, as the Agent page's strip draws it; a native radio cannot hold the mark.
								<button
									key={row.id}
									type="button"
									role="radio"
									className="agent-tab wz-circle"
									aria-checked={on}
									aria-label={row.name}
									title={row.name}
									tabIndex={row.id === stop ? 0 : -1}
									data-dim={(dim && !on) || undefined}
									onClick={() => onChoose(row.id)}
								>
									<StripMark id={row.id} name={row.name} />
								</button>
							);
						})}
					</div>
				)}
				{others && (
					<button ref={othersRef} type="button" className="agent-tab wz-circle" aria-label="Other agents" aria-haspopup="dialog" title="Other agents" onClick={onOthers}>
						<StripMore />
					</button>
				)}
			</div>
			<p className="wz-runs-line" title={lineTip}>
				{line}
			</p>
		</div>
	);
}

/** Why an agent in the picker cannot be chosen here, for its (i); none when it can. */
function unpickable(row: AgentRow, first: boolean): string | null {
	const { state } = row;
	if (state.kind === "missing") return NOT_INSTALLED;
	if (state.kind === "checking") return "Still being checked.";
	if (state.kind === "failed" && state.key !== "sign-in") return `${state.words}.`;
	// From the plus one that wants a sign-in is chosen, its key beneath; the wizard's first teammate runs on one ready now.
	if (first && (state.kind === "sign-in" || state.kind === "failed" || state.kind === "no-account")) return "Sign in to it first.";
	return null;
}

/**
 * The agents past the first-class ones, to pick one from: the Other agents
 * sheet's scrim, card and grid (Welcome.tsx OthersSheet), each cell a key
 * whose press picks that agent and closes the sheet, the one chosen ticked.
 * One that cannot be chosen here is dimmed and not a key; its (i) says why.
 * Escape, a press on the scrim and Cancel close it with nothing picked.
 */
export function OtherAgentsPicker({
	rows,
	chosen,
	first,
	onPick,
	onClose,
}: {
	rows: AgentRow[];
	chosen: string | undefined;
	first: boolean;
	onPick(id: string): void;
	onClose(): void;
}) {
	const panel = useRef<HTMLDivElement>(null);
	const scroller = useRef<HTMLDivElement>(null);
	const [under, setUnder] = useState(false);
	useEffect(() => {
		panel.current?.focus({ preventScroll: true });
		const list = scroller.current;
		if (list === null) return;
		const look = () => setUnder(list.scrollTop + list.clientHeight < list.scrollHeight - 1);
		look();
		list.addEventListener("scroll", look, { passive: true });
		const watch = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(look);
		watch?.observe(list);
		return () => {
			list.removeEventListener("scroll", look);
			watch?.disconnect();
		};
	}, []);
	return createPortal(
		// biome-ignore lint/a11y/noStaticElementInteractions: a press on the scrim is the pointer's way out; the keyboard's is Escape or Cancel.
		<div className="wz-others-scrim" onMouseDown={(event) => event.target === event.currentTarget && onClose()}>
			<div
				ref={panel}
				tabIndex={-1}
				className="wz-others wz-picks"
				data-under={under || undefined}
				role="dialog"
				aria-modal
				aria-label="Other agents"
				onKeyDown={(event) => sheetKeys(event, onClose)}
			>
				<div className="wz-others-head">
					<h2 className="wz-others-title">Other agents</h2>
					<p className="wz-others-lead">Best effort · downloaded when used</p>
				</div>
				<Scroll className="wz-others-scroll" scrollerRef={scroller}>
					<div className="wz-others-body">
						<ul className="wz-others-grid">
							{rows.map((row) => {
								const why = unpickable(row, first);
								const on = row.id === chosen;
								if (why !== null)
									return (
										<li key={row.id} className="wz-other" data-missing="">
											<WizardMark row={row} />
											<span className="wz-other-name" title={row.name}>
												{row.name}
											</span>
											<InfoTip name={row.name} about={why} />
										</li>
									);
								return (
									<li key={row.id} className="wz-pick-cell">
										<button type="button" className="wz-other wz-pick" aria-current={on || undefined} onClick={() => onPick(row.id)}>
											<WizardMark row={row} />
											<span className="wz-other-name" title={row.name}>
												{row.name}
											</span>
											{on && <CheckIcon className="wz-pick-check" />}
										</button>
									</li>
								);
							})}
						</ul>
					</div>
				</Scroll>
				<div className="wz-others-foot">
					<button type="button" className="control btn-quiet wz-others-docs" onClick={() => void openLink(SETUP_DOCS).catch(() => {})}>
						Setup docs<span className="set-key-out">↗</span>
					</button>
					<button type="button" className="control btn-quiet wz-picks-cancel" onClick={onClose}>
						Cancel
					</button>
				</div>
			</div>
		</div>,
		document.body,
	);
}

/** The chip for a goal of the person's own words. */
const CUSTOM = "Custom";

/** What Helps with stands at: a preset's label or Custom, and the person's own words, kept while another chip is chosen. */
export type Helps = { chip: string; custom: string };

/** The goal a teammate is made with. */
export function goalOf(helps: Helps): string {
	return helps.chip === CUSTOM ? helps.custom : (GOALS.find((one) => one.label === helps.chip)?.goal ?? "");
}

/** A desk's reason short enough to say after ours on the one line. */
const SHORT_REASON = 48;

/**
 * Helps with: a chip per preset goal and Custom, one chosen, over the
 * chosen goal's words. A preset's words are quiet text; Custom puts the
 * same words in a box to edit, in the same place and size (the place is
 * held for the longest preset, so a switch never moves what is under it).
 * Custom stays chosen once picked, whatever is typed. Refine, at the box's
 * foot, has the agent the form runs on rewrite the words; Undo puts the
 * person's back until they type again. A refine that fails says so on the
 * same foot, the words untouched.
 */
export function HelpsWith({
	helps,
	backendId,
	refineOff,
	disabled,
	onChange,
}: {
	helps: Helps;
	/** The agent Refine asks. */
	backendId: string | null;
	/** Why Refine cannot run now, for its tooltip; null when it can. */
	refineOff: string | null;
	disabled: boolean;
	onChange(helps: Helps): void;
}) {
	const label = useId();
	const [refining, setRefining] = useState(false);
	const [before, setBefore] = useState<string | null>(null);
	const [failed, setFailed] = useState<string | null>(null);
	const live = useRef(true);
	const latest = useRef(helps);
	latest.current = helps;
	useEffect(
		() => () => {
			live.current = false;
		},
		[],
	);
	const custom = helps.chip === CUSTOM;
	const pick = (chip: string) => {
		if (chip === helps.chip) return;
		// Custom starts from the words on show, so there is something to edit.
		const words = helps.custom.trim() === "" && chip === CUSTOM ? goalOf(helps) : helps.custom;
		onChange({ chip, custom: words });
	};
	const refine = async () => {
		if (backendId === null || refining || helps.custom.trim() === "") return;
		const was = helps.custom;
		setRefining(true);
		setFailed(null);
		try {
			const { text } = await wire.command("goal.refine", { backendId, text: was });
			if (!live.current) return;
			onChange({ ...latest.current, custom: text });
			setBefore(was);
		} catch (error) {
			if (!live.current) return;
			const said = (error instanceof Error ? error.message : String(error)).trim().replace(/\.$/, "");
			setFailed(said);
		} finally {
			if (live.current) setRefining(false);
		}
	};
	const refineKey = refineOff ?? (helps.custom.trim() === "" ? "Write a goal first" : undefined);
	return (
		<div className="wz-helps">
			<p className="label" id={label}>
				Helps with
			</p>
			<div className="wz-chips" role="radiogroup" aria-labelledby={label} onKeyDown={onRadioKey}>
				{[...GOALS.map((one) => one.label), CUSTOM].map((chip) => (
					// biome-ignore lint/a11y/useSemanticElements: a chip, drawn as the window's other chips are; a native radio cannot be one.
					<button
						key={chip}
						type="button"
						role="radio"
						className="wz-chip"
						aria-checked={chip === helps.chip}
						tabIndex={chip === helps.chip ? 0 : -1}
						disabled={disabled}
						onClick={() => pick(chip)}
					>
						{chip}
					</button>
				))}
			</div>
			<div className="wz-goal" data-custom={custom || undefined}>
				{GOALS.map((one) => (
					<p key={one.label} className="wz-goal-words" data-shown={(!custom && one.label === helps.chip) || undefined} aria-hidden={custom || one.label !== helps.chip}>
						{one.goal}
					</p>
				))}
				{custom && (
					<div className="wz-goal-box" data-busy={refining || undefined}>
						<textarea
							className="field wz-goal-field"
							aria-labelledby={label}
							placeholder="What it helps with"
							maxLength={2000}
							value={helps.custom}
							readOnly={refining}
							aria-busy={refining}
							disabled={disabled}
							onChange={(event) => {
								setBefore(null);
								setFailed(null);
								onChange({ ...helps, custom: event.target.value });
							}}
						/>
						<div className="wz-goal-foot">
							{failed !== null ? (
								<span className="wz-goal-said" role="status" title={failed}>
									Couldn't refine{failed.length <= SHORT_REASON ? ` · ${failed}` : ""}
								</span>
							) : (
								<span className="wz-goal-said" role="status" />
							)}
							{before !== null && !refining && (
								<button
									type="button"
									className="wz-goal-key"
									onClick={() => {
										onChange({ ...helps, custom: before });
										setBefore(null);
									}}
								>
									Undo
								</button>
							)}
							<button
								type="button"
								className="wz-goal-key wz-refine"
								disabled={disabled || refining || refineKey !== undefined}
								title={refineKey}
								onClick={() => void refine()}
							>
								<SparkleIcon />
								<span className="wz-refine-word">{refining ? "Refining" : "Refine"}</span>
							</button>
						</div>
					</div>
				)}
			</div>
		</div>
	);
}
