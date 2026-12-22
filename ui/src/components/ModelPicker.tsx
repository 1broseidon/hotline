import { type CSSProperties, type ReactNode, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { ChoiceAccount, ConfigChoice, CredentialKind, PlanUsage } from "../generated/contract";
import { HOTLINE } from "../agents";
import { planAccount } from "../plan";
import { ArrowLeftIcon, ChevronRightIcon, CheckIcon, FastIcon, PlusIcon } from "../icons";
import { Band } from "../ui/Band";
import { harnessMark, Mark, modelMark, providerMark } from "../ui/Mark";
import { Scroll } from "../ui/Scroll";
import { SegmentPill } from "../ui/Segmented";
import { accountName, plainModel } from "../accounts";

/** One account of Hotline Agent and the models it serves, or a harness's own list. */
type AccountRow = {
	key: string;
	name: string;
	detail: string;
	choices: ConfigChoice[];
};

/**
 * Another agent a teammate can run on: a harness, with the models it last
 * reported, and `signIn` when it last asked to be signed in first (new on
 * this desk, or its sign-in expired).
 */
type AgentChoice = { id: string; name: string; unavailable?: string; signIn?: boolean; choices: ConfigChoice[] };

/**
 * How many models the page lists on one scroll. An agent with this many or
 * fewer shows them all: a second screen for a handful more is a press
 * nobody wants (owner, 2026-12-01). Only a list longer than this, as an
 * aggregator's is, keeps its first ten and puts the rest under More models.
 */
const ALL_MODELS = 30;
const SHOWN_MODELS = 10;

type Effort = { value: string; choices: ConfigChoice[] };

/**
 * Fast mode, where the model offers it: whether it is on, a few words on
 * what it costs, and why the agent cannot turn it on now, when it says.
 */
export type Fast = { on: boolean; hint: string; note?: string | undefined };

/**
 * Fast mode as a choice of speeds, where the model offers more than one
 * besides Standard (Hotline Agent on ChatGPT: Standard, Fast, Ultrafast):
 * the speed in use, the id that is Standard, and what the faster ones cost.
 */
export type Speed = { value: string; standard: string; choices: ConfigChoice[]; hint: string };

/** How long a choice the desk has answered waits for the teammate's row to say it. */
const HELD_MS = 4000;

const KIND: Record<CredentialKind, string> = { oauth: "subscription", api_key: "API key", local: "this Mac" };

/**
 * The accounts the choices come from, in the order the desk lists them. A
 * provider with one account is its name; with two or more each is
 * "Provider · Name". Choices with no account (an agent's own list) are one
 * row named for their group.
 */
export function accountRows(choices: ConfigChoice[]): AccountRow[] {
	const rows: AccountRow[] = [];
	const at = new Map<string, AccountRow>();
	for (const choice of choices) {
		const account: ChoiceAccount | undefined = choice.account ?? undefined;
		const key = account?.id ?? `group:${choice.group ?? ""}`;
		let row = at.get(key);
		if (row === undefined) {
			const provider = choice.group ?? "Models";
			row = {
				key,
				name: account === undefined ? provider : accountName(provider, account.label, account.shared),
				detail: account === undefined ? "" : KIND[account.kind],
				choices: [],
			};
			at.set(key, row);
			rows.push(row);
		}
		row.choices.push(choice);
	}
	return rows;
}

/** Which row a model id is under: the one listing it, else the first serving its plain id. */
function rowOf(rows: AccountRow[], modelId: string): AccountRow | undefined {
	return rows.find((row) => row.choices.some((choice) => choice.id === modelId)) ?? rows.find((row) => row.choices.some((choice) => plainModel(choice.id) === modelId));
}

/** A model's mark on the page: its maker's, or the harness's for a harness's own names ("Opus 5.5", "Default"). */
function markOfChoice(backendId: string, choice: ConfigChoice): string | null {
	return modelMark(choice.id, choice.name) ?? (backendId === HOTLINE ? providerMark(choice.group ?? "") : harnessMark(backendId));
}

/**
 * Whether a list's models carry marks that tell them apart. One mark on
 * every row (Claude Code's sixteen models) says what the page's title says
 * and pushes the names off the text edge, so it is left out.
 */
function marksDiffer(backendId: string, choices: ConfigChoice[]): boolean {
	return new Set(choices.map((choice) => markOfChoice(backendId, choice))).size > 1;
}

/**
 * The models with the one in use among the first few: past SHOWN_MODELS
 * the rest wait under More models.
 */
function shownModels(models: ConfigChoice[], inUse: string | null): ConfigChoice[] {
	if (models.length <= ALL_MODELS) return models;
	const shown = models.slice(0, SHOWN_MODELS);
	const current = models.find((choice) => choice.id === inUse);
	if (current !== undefined && !shown.includes(current)) shown[SHOWN_MODELS - 1] = current;
	return shown;
}

/** The pill's word for a level whose name is long: the desk names levels alike for every agent. */
const PILL_SHORT: Record<string, string> = { "Extra high": "Xhigh" };
/** A tab's word for a level, narrower still. */
const TAB_SHORT: Record<string, string> = { ...PILL_SHORT, Medium: "Med", Minimal: "Min" };

/** A level as its tab says it: Auto for the agent's own choice, Med for Medium. */
export function tabLabel(level: ConfigChoice, backendId: string): { label: string; title?: string } {
	if (isAuto(level)) return { label: "Auto", title: backendId === "claude-acp" ? "Claude decides" : "The agent decides" };
	const label = TAB_SHORT[level.name] ?? level.name;
	return label === level.name ? { label } : { label, title: level.name };
}

/** The level that leaves the effort to the agent: Claude Code's "Default". */
function isAuto(level: ConfigChoice): boolean {
	const id = level.id.toLowerCase();
	return id === "default" || id === "auto";
}

/** What the agent page is handed: the teammate's model, account, effort and agent, and what changes each. */
export type ModelChoices = {
	/** The account's plan, named on the page's state line; its usage is on the menu's main view. */
	plan?: PlanUsage | undefined;
	/** What the page says before a harness has named its model: the harness. */
	fallbackName?: string | undefined;
	/** The name the window last knew this model by, for one no list names now. */
	knownName?: string | undefined;
	/** Hotline Agent's models, each with its account. */
	choices: ConfigChoice[];
	modelId: string;
	/** The agent the teammate runs on now: Hotline Agent, or a harness's id. */
	backendId?: string;
	/** Every agent on the desk, the one in use with its models. */
	agents?: AgentChoice[];
	/** The current model's efforts and the one in use; none when it has no levels. */
	effort: Effort | null;
	/** Fast mode, when the model in use offers it. */
	fast?: Fast | null;
	/** Turns fast mode on or off. */
	onFast?: ((on: boolean) => Promise<void> | void) | undefined;
	/** Fast mode as a choice of speeds, in place of the toggle, when the model offers several. */
	speed?: Speed | null;
	onSpeed?: ((value: string) => Promise<void> | void) | undefined;
	/** The context the model may hold, when the agent offers a choice of it. */
	context?: Effort | null;
	onContext?: ((value: string) => Promise<void> | void) | undefined;
	/** Switches the model; answers with the effort the switch landed on, when it says. */
	onModel(modelId: string): Promise<string | null | undefined | void> | void;
	onEffort(value: string): Promise<void> | void;
	/** The effort a switch to this model is likely to land on, shown until the desk answers. */
	landsOn?: ((modelId: string) => string | undefined) | undefined;
	/** Settings › Providers, where accounts are added. */
	onAddAccount?: (() => void) | undefined;
};

/**
 * What runs the teammate, in words: the model's name, the effort as the
 * line says it (Auto for the agent's own choice, Xhigh for Extra high), and
 * Fast while a faster speed is on.
 */
export function modelWords({ choices, modelId, backendId = HOTLINE, agents = [], effort, fast = null, speed = null, knownName, fallbackName }: ModelChoices): {
	model: string;
	effort: string | null;
	fast: string | null;
	line: string;
} {
	const onHotline = backendId === HOTLINE;
	const row = onHotline ? rowOf(accountRows(choices), modelId) : undefined;
	const listed = onHotline ? (row?.choices ?? []) : (agents.find((agent) => agent.id === backendId)?.choices ?? []);
	const current = listed.find((choice) => choice.id === modelId || plainModel(choice.id) === modelId);
	// A model on an account that is gone still has its name from another account serving it.
	const sameModel = choices.find((choice) => plainModel(choice.id) === plainModel(modelId));
	const model = current?.name ?? sameModel?.name ?? knownName ?? (modelId.split("/").slice(1).join("/") || modelId || fallbackName || "Model");
	const level = effort?.choices.find((choice) => choice.id === effort.value);
	const effortName = level === undefined ? null : isAuto(level) ? "Auto" : (PILL_SHORT[level.name] ?? level.name);
	const fastName = fast?.on === true ? "Fast" : speed !== null && speed.value !== speed.standard ? (speed.choices.find((one) => one.id === speed.value)?.name ?? null) : null;
	return {
		model,
		effort: effortName,
		fast: fastName,
		line: [model, effortName, fastName].filter((part) => part !== null).join(" · "),
	};
}

/** Where the page stands: its main list, or the rest of one list's models. */
type Level = { kind: "main" } | { kind: "more"; key: string };

/**
 * A ready agent the page is looking at, not the one in use: its models,
 * none ticked, a press moving the teammate there on the model pressed.
 */
type Looked = {
	backendId: string;
	name: string;
	/** Hotline Agent's, each with its account; a harness's own list. */
	models: ConfigChoice[];
	/** The model a switch to it is on its way to: its tick beats. */
	beating: string | null;
	onPick(modelId: string): void;
};

/**
 * What the page shows under its head: the agent in use, with its effort and
 * models; a ready agent looked at, with its models; or neither, for an
 * agent that needs something first (the head says what) or the other agents
 * (`after`).
 */
export type Shown = { kind: "in-use" } | ({ kind: "pick" } & Looked) | { kind: "none" };

/**
 * The menu's one Agent page (owner's pick, 2026-12-09): the Agent row opens
 * on it, and Back is the menu. Its head (the strip of agents and the name of
 * the one looked at) stands over the rest. The agent in use has a quiet
 * line saying so and on what account; then the effort as a slider, fast
 * mode, speed and context where the model offers them, its permissions,
 * and its models, one
 * press each, Hotline Agent's under each account with a way to add one.
 * Choosing keeps the page: a model switch shows the new model's levels at
 * once, dimmed with its check beating until the desk answers with the
 * effort it landed on. A ready agent looked at lists its models the same
 * way, none ticked: one press moves the teammate there.
 */
export function ModelPage({
	choices,
	modelId,
	backendId = HOTLINE,
	agents = [],
	effort,
	fast = null,
	speed = null,
	context = null,
	onModel,
	onEffort,
	onFast,
	onSpeed,
	onContext,
	landsOn,
	onAddAccount,
	fallbackName,
	knownName,
	plan,
	extra,
	notice,
	permissions,
	head,
	shown = { kind: "in-use" },
	after,
	onBack,
}: ModelChoices & {
	/** The agent's other choices, each a picker of its own, at the page's foot. */
	extra?: ReactNode;
	/** One quiet line about the agent just chosen, under the state line. */
	notice?: ReactNode;
	/** What the teammate may do on the agent in use, under the effort. */
	permissions?: ReactNode;
	/** At the page's top: the strip of agents and the name of the one looked at. */
	head?: ReactNode;
	shown?: Shown;
	/** After the models, or in their place: the other agents. */
	after?: ReactNode;
	/** Back to the menu. */
	onBack(): void;
}) {
	const [level, setLevel] = useState<Level>({ kind: "main" });
	// A model switch on its way: the model, whether the desk has answered,
	// and the effort it answered with. An effort chosen, the same way.
	const [switching, setSwitching] = useState<{ id: string; answered: boolean; effort: string | null } | null>(null);
	const [chosen, setChosen] = useState<{ value: string; answered: boolean } | null>(null);
	// Fast mode flipped, and a context or speed chosen, until the teammate's row says it.
	const [flipped, setFlipped] = useState<{ on: boolean; answered: boolean } | null>(null);
	const [sized, setSized] = useState<{ value: string; answered: boolean } | null>(null);
	const [paced, setPaced] = useState<{ value: string; answered: boolean } | null>(null);
	const onHotline = backendId === HOTLINE;
	const agentName = onHotline ? "Hotline Agent" : (agents.find((agent) => agent.id === backendId)?.name ?? fallbackName ?? "Agent");
	// Hotline Agent's models stand under each account; a harness's are one list.
	const accounts = accountRows(choices);
	const currentAccount = onHotline ? rowOf(accounts, modelId) : undefined;
	const harnessList = onHotline ? [] : (agents.find((agent) => agent.id === backendId)?.choices ?? []);
	const allModels = onHotline ? choices : harnessList;
	const current = allModels.find((choice) => choice.id === modelId) ?? allModels.find((choice) => plainModel(choice.id) === modelId);
	const sameModel = choices.find((choice) => plainModel(choice.id) === plainModel(modelId));
	const modelName = current?.name ?? sameModel?.name ?? knownName ?? (modelId.split("/").slice(1).join("/") || modelId || fallbackName || "Model");
	// A harness that lists none has the model in use, once named.
	const inUseGroups: AccountRow[] = onHotline
		? accounts
		: [{ key: "agent", name: "Model", detail: "", choices: harnessList.length > 0 ? harnessList : modelId !== "" ? [{ id: modelId, name: modelName }] : [] }];
	const inUse = current?.id ?? (harnessList.length === 0 && !onHotline && modelId !== "" ? modelId : null);
	// The state line: in use, on what. A harness's plan names its account
	// ("Max subscription"); Hotline Agent's account is the model's.
	const held = currentAccount?.detail ?? "";
	const on = onHotline ? held.charAt(0).toUpperCase() + held.slice(1) : planAccount(plan);
	const stateLine = on === "" ? "In use" : `In use · ${on}`;

	// A switch is done once the teammate's row says the new model; an effort
	// once it says the level. An answer the row never catches up with lets
	// go after a while, so the page never sticks on a guess.
	useEffect(() => {
		if (switching === null) return;
		if (switching.answered && switching.id === inUse) {
			setSwitching(null);
			return;
		}
		if (!switching.answered) return;
		const late = setTimeout(() => setSwitching(null), HELD_MS);
		return () => clearTimeout(late);
	}, [switching, inUse]);
	useSettles(chosen, setChosen, effort?.value);
	useSettles(sized, setSized, context?.value);
	useSettles(paced, setPaced, speed?.value);
	useEffect(() => {
		if (flipped === null) return;
		if (flipped.on === fast?.on) {
			setFlipped(null);
			return;
		}
		if (!flipped.answered) return;
		const late = setTimeout(() => setFlipped(null), HELD_MS);
		return () => clearTimeout(late);
	}, [flipped, fast?.on]);

	// The toggle, while the model in use, or the one being switched to, is not known to lack fast mode.
	const toward = switching === null ? undefined : allModels.find((choice) => choice.id === switching.id);
	const fastShown = fast !== null && onFast !== undefined && toward?.fast !== false ? { ...fast, on: flipped?.on ?? fast.on } : null;
	const flip = () => {
		if (fastShown === null) return;
		const on = !fastShown.on;
		setFlipped({ on, answered: false });
		void Promise.resolve(onFast?.(on)).then(
			() => setFlipped((was) => (was?.on === on ? { on, answered: true } : was)),
			() => setFlipped((was) => (was?.on === on ? null : was)),
		);
	};
	// The context row, while no model switch is on its way: a new model brings its own sizes.
	const contextShown = context !== null && onContext !== undefined && context.choices.length > 1 && switching === null ? { value: sized?.value ?? context.value, choices: context.choices } : null;
	const speedShown = speed !== null && onSpeed !== undefined && toward?.fast !== false ? { ...speed, value: paced?.value ?? speed.value } : null;
	const send = (
		value: string,
		shownValue: string | undefined,
		set: (next: (was: { value: string; answered: boolean } | null) => { value: string; answered: boolean } | null) => void,
		call: ((value: string) => Promise<void> | void) | undefined,
	) => {
		if (value === shownValue) return;
		set(() => ({ value, answered: false }));
		void Promise.resolve(call?.(value)).then(
			() => set((was) => (was?.value === value ? { value, answered: true } : was)),
			() => set((was) => (was?.value === value ? null : was)),
		);
	};

	const switchTo = (id: string) => {
		if (id === (switching?.id ?? inUse)) return;
		setChosen(null);
		setSwitching({ id, answered: false, effort: null });
		const settle = (landed: string | null) => setSwitching((was) => (was?.id === id ? { id, answered: true, effort: landed } : was));
		void Promise.resolve(onModel(id)).then(
			(landed) => settle(typeof landed === "string" ? landed : null),
			() => setSwitching((was) => (was?.id === id ? null : was)),
		);
	};
	// The levels: the model in use's, or the one being switched to as its
	// catalogue lists them, at the effort the desk answered, else the one it
	// is likely to land on, else the model's default. A model whose levels
	// only its session says keeps the old ones, dimmed, until the teammate's
	// row has the new ones.
	const target = switching === null ? undefined : allModels.find((choice) => choice.id === switching.id)?.efforts;
	const levels = target ?? effort?.choices ?? [];
	const levelValue =
		switching !== null && target !== undefined
			? (switching.effort ?? landsOn?.(switching.id) ?? allModels.find((choice) => choice.id === switching.id)?.defaultEffort ?? undefined)
			: (chosen?.value ?? effort?.value);
	const levelsBusy = switching !== null && (!switching.answered || target === undefined);
	const chooseLevel = (value: string) => {
		if (levelsBusy || value === levelValue) return;
		setChosen({ value, answered: false });
		void Promise.resolve(onEffort(value)).then(
			() => setChosen((was) => (was?.value === value ? { value, answered: true } : was)),
			() => setChosen((was) => (was?.value === value ? null : was)),
		);
	};

	// A ready agent looked at lists its own models, none ticked but the one
	// a switch to it is on its way to, which beats.
	const looked = shown.kind === "pick" ? shown : null;
	const listBackend = looked?.backendId ?? backendId;
	const listName = looked?.name ?? agentName;
	const groups: AccountRow[] =
		looked === null ? inUseGroups : looked.backendId === HOTLINE ? accountRows(looked.models) : [{ key: "agent", name: "Model", detail: "", choices: looked.models }];
	const checked = looked === null ? (switching?.id ?? inUse) : looked.beating;
	const beating = looked === null ? (switching !== null && !switching.answered ? switching.id : null) : looked.beating;
	const press = (id: string) => {
		if (looked === null) switchTo(id);
		else if (id !== looked.beating) looked.onPick(id);
	};
	const modelRow = (choice: ConfigChoice, marked: boolean) => (
		// biome-ignore lint/a11y/useSemanticElements: one row of a list of choices, its check drawn as the menus draw it; a native radio cannot hold the row.
		<button
			key={choice.id}
			type="button"
			role="radio"
			aria-checked={choice.id === checked}
			aria-busy={choice.id === beating ? "true" : undefined}
			className="model-page-row"
			data-model=""
			data-on={choice.id === checked || undefined}
			onClick={() => press(choice.id)}
		>
			<span className={`model-page-check${choice.id === beating ? " beat" : ""}`}>{choice.id === checked && <CheckIcon />}</span>
			{marked && <Mark id={markOfChoice(listBackend, choice)} />}
			<span className="model-page-name">{choice.name}</span>
		</button>
	);
	const models = shown.kind !== "none";
	// One list is headed Model where the effort ends; several are each headed by their account.
	const oneList = groups.length <= 1;
	const openGroup = level.kind === "more" ? groups.find((group) => group.key === level.key) : undefined;

	const title = openGroup !== undefined ? (oneList ? listName : openGroup.name) : "Agent";
	const up = () => {
		if (level.kind === "main") onBack();
		else setLevel({ kind: "main" });
	};
	return (
		<section
			className="menu-page model-page"
			aria-label={title}
			onKeyDown={(event) => {
				// Escape steps up a level of the page before the menu hears it.
				if (event.key !== "Escape" || level.kind === "main") return;
				event.preventDefault();
				event.stopPropagation();
				up();
			}}
		>
			<Band>
				{/* Back is the menu from the page, and the page from its More models. */}
				<button type="button" className="control menu-back" title="Back" aria-label={level.kind === "main" ? "Back to the menu" : "Back"} onClick={up}>
					<ArrowLeftIcon />
					<span className="menu-back-title">{title}</span>
				</button>
			</Band>
			{/* How hard it thinks stays put; only the models scroll (owner, 2026-12-01). Hidden under More models, not gone: a sign-in under way in the head goes on. */}
			<div className="model-page-body model-page-fixed" hidden={level.kind !== "main"}>
				{head}
				{shown.kind === "in-use" && (
					<>
						<p className="state-line">{stateLine}</p>
						{notice}
						{levels.length > 1 && <EffortSlider levels={levels} value={levelValue} busy={levelsBusy} backendId={backendId} onChoose={chooseLevel} />}
						{fastShown !== null && (
							<button type="button" role="switch" aria-checked={fastShown.on} className="model-page-row model-fast" data-on={fastShown.on || undefined} title={fastShown.note} onClick={flip}>
								<FastIcon className="model-page-check" />
								<span className="menu-row-words">
									<span className="model-page-name">Fast</span>
									<span className="menu-row-under">{fastShown.note !== undefined && !fastShown.on ? "Unavailable" : fastShown.hint}</span>
								</span>
								<span aria-hidden="true" className="switch" data-on={fastShown.on ? "true" : undefined} />
							</button>
						)}
						{speedShown !== null && (
							<Sizes label="Speed" hint={speedShown.hint} value={speedShown.value} choices={speedShown.choices} onChoose={(value) => send(value, speedShown.value, setPaced, onSpeed)} />
						)}
						{contextShown !== null && (
							<Sizes label="Context" value={contextShown.value} choices={contextShown.choices} onChoose={(value) => send(value, contextShown.value, setSized, onContext)} />
						)}
						{permissions}
					</>
				)}
				{models && oneList && <h3 className="menu-label">Model</h3>}
			</div>
			<Scroll className="menu-scroll">
				<div className="model-page-body">
					{level.kind === "main" && models && (
						<>
							{groups.map((group) => {
								const shownHere = shownModels(group.choices, checked);
								const more = group.choices.length - shownHere.length;
								const marked = marksDiffer(listBackend, group.choices);
								return (
									<div key={group.key} className="model-group">
										{!oneList && <h3 className="menu-label">{group.name}</h3>}
										<div role="radiogroup" aria-label={oneList ? `${listName} models` : group.name}>
											{shownHere.map((choice) => modelRow(choice, marked))}
										</div>
										{more > 0 && (
											<button type="button" className="model-page-row model-more" onClick={() => setLevel({ kind: "more", key: group.key })}>
												<span className="model-page-check" />
												<span className="model-page-name">More models</span>
												<ChevronRightIcon className="model-page-chevron" />
											</button>
										)}
									</div>
								);
							})}
							{listBackend === HOTLINE && onAddAccount !== undefined && (
								<button type="button" className="model-page-row model-add" onClick={onAddAccount}>
									<PlusIcon className="model-page-check" />
									<span className="model-page-name">Add an account</span>
								</button>
							)}
							{shown.kind === "in-use" && extra}
						</>
					)}
					{openGroup !== undefined && (
						<div role="radiogroup" aria-label={oneList ? `${listName} models` : openGroup.name}>
							{openGroup.choices.filter((choice) => !shownModels(openGroup.choices, checked).includes(choice)).map((choice) => modelRow(choice, marksDiffer(listBackend, openGroup.choices)))}
						</div>
					)}
					{after !== undefined && (
						<div className="model-page-after" hidden={level.kind !== "main"}>
							{after}
						</div>
					)}
				</div>
			</Scroll>
		</section>
	);
}

/** A choice sent to the desk settles once the teammate's row says it, or lets go after a while. */
function useSettles(
	held: { value: string; answered: boolean } | null,
	set: (next: null) => void,
	shown: string | undefined,
) {
	useEffect(() => {
		if (held === null) return;
		if (held.value === shown) {
			set(null);
			return;
		}
		if (!held.answered) return;
		const late = setTimeout(() => set(null), HELD_MS);
		return () => clearTimeout(late);
	}, [held, shown, set]);
}

/**
 * The effort as a slider over the model's levels (owner, 2026-11-29: "Effort
 * is a slider, not tabs"), each level named under its stop, the one in use
 * in the ink's full weight. The arrows step it on the keyboard. Dimmed while
 * a model switch waits on the desk's answer.
 *
 * The knob stands over the middle of its level's name (owner, 2026-12-21:
 * "Center each stop over its label"). The names share the width with equal
 * gaps, so all of them fit, and since they are not equally wide their
 * middles are not an equal step apart, as the range's own stops are. So the
 * middles are measured, the track runs from the first to the last, and the
 * knob is drawn moved from the range's stop to the name's middle, on a whole
 * pixel. Measured again as the pane's width or the font changes.
 */
function EffortSlider({ levels, value, busy, backendId, onChoose }: { levels: ConfigChoice[]; value: string | undefined; busy: boolean; backendId: string; onChoose(value: string): void }) {
	const at = Math.max(0, levels.findIndex((level) => level.id === value));
	// Whole names where four fit; the tab's short ones where there are more.
	const named = (level: ConfigChoice) => (levels.length > 4 ? tabLabel(level, backendId).label : isAuto(level) ? "Auto" : (PILL_SHORT[level.name] ?? level.name));
	const names = levels.map(named);
	const last = levels.length - 1;
	const stops = useRef<HTMLDivElement>(null);
	/** Each name's middle, from the row's left edge, and the row's width. */
	const [laid, setLaid] = useState<{ middles: number[]; width: number } | null>(null);
	// biome-ignore lint/correctness/useExhaustiveDependencies: other names are other buttons to measure.
	useLayoutEffect(() => {
		const row = stops.current;
		if (row === null || typeof ResizeObserver === "undefined") return;
		const measure = () => {
			const { left, width } = row.getBoundingClientRect();
			const middles = [...row.children].map((name) => {
				const box = name.getBoundingClientRect();
				return Math.round(box.left + box.width / 2 - left);
			});
			setLaid((was) => (was?.width === width && String(was.middles) === String(middles) ? was : { middles, width }));
		};
		measure();
		const watch = new ResizeObserver(measure);
		for (const watched of [row, ...row.children]) watch.observe(watched);
		return () => watch.disconnect();
	}, [names.join("\n")]);
	const first = laid?.middles[0] ?? 0;
	const end = laid?.middles[last] ?? 0;
	const middle = laid?.middles[at] ?? 0;
	const travel = end - first;
	const track: Record<string, string> =
		laid === null || travel <= 0
			? { "--at": `${(at / last) * 100}%` }
			: {
					"--lead": `${first}px`,
					"--tail": `${laid.width - end}px`,
					// The track reaches half a knob, 8px, past the first and last middles.
					"--at": `${middle - first + 8}px`,
					"--shift": `${middle - first - (at / last) * travel}px`,
				};
	return (
		<div className="effort-slider" data-busy={busy || undefined}>
			<h3 className="menu-label">Effort</h3>
			<input
				type="range"
				className="effort-range menu-slider"
				aria-label="Effort"
				aria-valuetext={levels[at]?.name}
				min={0}
				max={last}
				step={1}
				value={at}
				disabled={busy}
				style={track as CSSProperties}
				onChange={(event) => {
					const level = levels[Number(event.target.value)];
					if (level !== undefined) onChoose(level.id);
				}}
			/>
			<div ref={stops} className="effort-stops" aria-hidden="true">
				{levels.map((level, index) => (
					<button key={level.id} type="button" tabIndex={-1} data-on={index === at || undefined} data-name={names[index]} title={tabLabel(level, backendId).title} disabled={busy} onClick={() => onChoose(level.id)}>
						{names[index]}
					</button>
				))}
			</div>
		</div>
	);
}

/** A row of sizes the model offers (speed, context), the one in use pressed. */
function Sizes({ label, hint, value, choices, onChoose }: { label: string; hint?: string; value: string; choices: ConfigChoice[]; onChoose(value: string): void }) {
	return (
		<fieldset className="model-page-row model-sizes" aria-label={label} title={hint}>
			<span className="model-page-check">{label === "Speed" && <FastIcon />}</span>
			<span className="model-page-name">{label}</span>
			<span className="segmented">
				<SegmentPill />
				{choices.map((one) => (
					// biome-ignore lint/a11y/useSemanticElements: a segment of the row's sizes, drawn as the window's segmented controls are.
					<button key={one.id} type="button" role="radio" aria-checked={one.id === value} className="segment" onClick={() => onChoose(one.id)}>
						{one.name}
					</button>
				))}
			</span>
		</fieldset>
	);
}
