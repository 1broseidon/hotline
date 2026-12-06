import { type CSSProperties, Fragment, type ReactNode, useEffect, useState } from "react";
import type { ChoiceAccount, ConfigChoice, CredentialKind, PlanUsage } from "../generated/contract";
import { planAccount } from "../plan";
import { ArrowLeftIcon, ChevronRightIcon, CheckIcon, FastIcon, PlusIcon, SwapIcon } from "../icons";
import { Band } from "../ui/Band";
import { harnessMark, Mark, modelMark, providerMark } from "../ui/Mark";
import { Scroll } from "../ui/Scroll";
import { accountName, plainModel } from "../accounts";

/**
 * One row of the Change agent list: an account of Hotline Agent and the
 * models it serves, or another agent (`agent`, its backend id) and its models.
 */
type AccountRow = {
	key: string;
	name: string;
	detail: string;
	mark: string | null;
	choices: ConfigChoice[];
	agent?: string;
	/** Why an agent cannot be picked: it is not installed or not signed in. */
	unavailable?: string;
	/** The agent wants its own sign-in first: its row is a Sign in key. */
	signIn?: boolean;
};

/**
 * Another agent a teammate can run on: a harness, with the models it last
 * reported, and `signIn` when it last asked to be signed in first (new on
 * this desk, or its sign-in expired).
 */
export type AgentChoice = { id: string; name: string; unavailable?: string; signIn?: boolean; choices: ConfigChoice[] };

/** The row that gathers the registry's other ready agents, each a choice. */
const MORE_AGENTS = "__more__";

/** The agents people know by name: each stands on its own row, ready or not. */
const MAJOR_AGENTS = ["antigravity-acp", "claude-acp", "codex-acp", "cursor", "grok-build"];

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
				mark: providerMark(provider) ?? modelMark(choice.id, choice.name),
				choices: [],
			};
			at.set(key, row);
			rows.push(row);
		}
		row.choices.push(choice);
	}
	return rows;
}

/** The part of the Change agent list a row stands in: API or Agents. */
function sectionOf(row: AccountRow): "api" | "agents" {
	return row.agent === undefined ? "api" : "agents";
}

/** Which row a model id is under: the one listing it, else the first serving its plain id. */
function rowOf(rows: AccountRow[], modelId: string): AccountRow | undefined {
	return rows.find((row) => row.choices.some((choice) => choice.id === modelId)) ?? rows.find((row) => row.choices.some((choice) => plainModel(choice.id) === modelId));
}

/** A model's mark on an account's page: its maker's, or the harness's for a harness's own names ("Opus 5.5", "Default"). */
function markOfChoice(row: AccountRow, choice: ConfigChoice): string | null {
	return modelMark(choice.id, choice.name) ?? (row.agent === undefined ? null : harnessMark(row.agent === MORE_AGENTS ? choice.id : row.agent));
}

/**
 * Whether an account's models carry marks that tell them apart. One mark on
 * every row (Claude Code's sixteen models) says what the page's head says
 * and pushes the names off the text edge, so it is left out.
 */
function marksDiffer(row: AccountRow): boolean {
	return new Set(row.choices.map((choice) => markOfChoice(row, choice))).size > 1;
}

/**
 * What Change agent shows of where it leads: the marks of up to three other
 * agents that are ready here, each maker once (owner, 2026-12-01: icons, not
 * a list of names that cut the key's own words short). The desk does not
 * say which were used last, so they are the first ready ones in the list's order.
 */
function changeMarks(others: AccountRow[]): string[] {
	const marks: string[] = [];
	for (const row of others) {
		if (row.agent === undefined || row.agent === MORE_AGENTS || row.unavailable !== undefined || row.mark === null) continue;
		if (!marks.includes(row.mark)) marks.push(row.mark);
	}
	return marks.slice(0, 3);
}

/**
 * The agent's models with the one in use among the first few: past
 * SHOWN_MODELS the rest wait under More models.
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


/** What the Model page is handed: the teammate's model, account, effort and agent, and what changes each. */
export type ModelChoices = {
	/** The account's plan, for the plan's name beside the agent. */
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
	/** The other agents it could run on (task-287), the one in use with its models. */
	agents?: AgentChoice[];
	/** Moves the teammate to another agent, with a model when one is named. */
	onAgent?: ((backendId: string, modelId: string | undefined) => Promise<void> | void) | undefined;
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
 * Model row says it (Auto for the agent's own choice, Xhigh for Extra high),
 * and Fast while a faster speed is on. The menu's Model row says it once
 * ("Opus 5.5 · High"); the page says it in full.
 */
export function modelWords({ choices, modelId, backendId = "hotline", agents = [], effort, fast = null, speed = null, knownName, fallbackName }: ModelChoices): { model: string; effort: string | null; fast: string | null; line: string } {
	const onHotline = backendId === "hotline";
	const row = onHotline ? rowOf(accountRows(choices), modelId) : undefined;
	const listed = onHotline ? (row?.choices ?? []) : (agents.find((agent) => agent.id === backendId)?.choices ?? []);
	const current = listed.find((choice) => choice.id === modelId || plainModel(choice.id) === modelId);
	// A model on an account that is gone still has its name from another account serving it.
	const sameModel = choices.find((choice) => plainModel(choice.id) === plainModel(modelId));
	const model = current?.name ?? sameModel?.name ?? knownName ?? (modelId.split("/").slice(1).join("/") || modelId || fallbackName || "Model");
	const level = effort?.choices.find((choice) => choice.id === effort.value);
	const effortName = level === undefined ? null : isAuto(level) ? "Auto" : (PILL_SHORT[level.name] ?? level.name);
	const fastName = fast?.on === true ? "Fast" : speed !== null && speed.value !== speed.standard ? (speed.choices.find((one) => one.id === speed.value)?.name ?? null) : null;
	return { model, effort: effortName, fast: fastName, line: [model, effortName, fastName].filter((part) => part !== null).join(" · ") };
}

/** Where the page stands: its main list, the rest of the models, the other agents, or one account's models. */
type Level = { kind: "main" } | { kind: "more" } | { kind: "agents" } | { kind: "account"; key: string };

/**
 * The Model page of the conversation's menu (owner's answer 5, 2026-11-29):
 * the teammate's model, account and effort, as the band's pill once held
 * them (task-285), at the pane's width with a screen's header and Back. The
 * head is the agent and its account; the effort is a slider, and the model
 * and effort stay together on the one page; then fast mode, speed and
 * context where the model offers them, and the agent's models, one click
 * each. More models and Change agent open a level of the page, with Back to
 * it: Change agent lists every other account and agent, and an account opens
 * its models. Choosing keeps the page open: a model switch shows the new
 * model's levels at once, dimmed with its check beating until the desk
 * answers with the effort it landed on.
 */
export function ModelPage({
	choices,
	modelId,
	backendId = "hotline",
	agents = [],
	effort,
	fast = null,
	speed = null,
	context = null,
	onModel,
	onAgent,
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
	onBack,
}: ModelChoices & {
	/** The agent's other choices, each a picker of its own, at the page's foot. */
	extra?: ReactNode;
	/** One quiet line about the agent just chosen, under its head, where the switch lands. */
	notice?: ReactNode;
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
	const onHotline = backendId === "hotline";
	const accounts = accountRows(choices);
	// The agents people know by name stand on their own, ready or not, in
	// alphabetical order; the registry's many others that are ready share one
	// row, and those not ready are left out. The agent in use always stands
	// on its own.
	const harnesses = (onAgent === undefined ? [] : agents).filter((agent) => agent.id !== "hotline");
	const known = (agent: AgentChoice) => agent.id === backendId || MAJOR_AGENTS.includes(agent.id);
	const others = harnesses.filter((agent) => !known(agent) && agent.unavailable === undefined);
	const agentRows: AccountRow[] = harnesses
		.filter(known)
		.sort((a, b) => a.name.localeCompare(b.name))
		.map((agent) => ({
			key: `agent:${agent.id}`,
			name: agent.name,
			detail: agent.unavailable !== undefined ? "Not ready" : "",
			mark: harnessMark(agent.id),
			// Until it is signed in its list may be stale or empty: the row is the way in.
			choices: agent.signIn === true ? [] : agent.choices,
			agent: agent.id,
			...(agent.unavailable !== undefined ? { unavailable: agent.unavailable } : {}),
			...(agent.signIn === true && agent.unavailable === undefined ? { signIn: true } : {}),
		}));
	if (others.length > 0) {
		agentRows.push({
			key: "agent:more",
			name: "Other agents",
			detail: String(others.length),
			mark: null,
			choices: others.map((agent) => ({ id: agent.id, name: agent.name })),
			agent: MORE_AGENTS,
		});
	}
	const currentRow = onHotline ? rowOf(accounts, modelId) : agentRows.find((row) => row.agent === backendId);
	// Everything but what the teammate runs on: Hotline Agent's accounts
	// (API, straight to a provider), then the other agents.
	const elsewhere = [...accounts, ...agentRows].filter((row) => row !== currentRow);
	const current = currentRow?.choices.find((choice) => choice.id === modelId || plainModel(choice.id) === modelId);
	const sameModel = choices.find((choice) => plainModel(choice.id) === plainModel(modelId));
	const modelName = current?.name ?? sameModel?.name ?? knownName ?? (modelId.split("/").slice(1).join("/") || modelId || fallbackName || "Model");
	// This agent's models; one that lists none has the model in use, once named.
	const listed = currentRow?.choices ?? [];
	const models: ConfigChoice[] = listed.length > 0 ? listed : modelId !== "" ? [{ id: modelId, name: modelName }] : [];
	const inUse = current?.id ?? (listed.length === 0 && modelId !== "" ? modelId : null);
	// The head is the agent and its account. Hotline Agent is the account it
	// runs on; a harness is itself, on a subscription when it reports a plan,
	// named when the plan says its name ("Max subscription").
	const head = onHotline
		? { mark: currentRow?.mark ?? modelMark(modelId, modelName), name: currentRow?.name ?? "Hotline Agent", kind: currentRow?.detail ?? "" }
		: {
				mark: harnessMark(backendId),
				name: agents.find((agent) => agent.id === backendId)?.name ?? fallbackName ?? "Agent",
				kind: planAccount(plan),
			};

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
	const toward = switching === null ? undefined : models.find((choice) => choice.id === switching.id);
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
	const target = switching === null ? undefined : models.find((choice) => choice.id === switching.id)?.efforts;
	const levels = target ?? effort?.choices ?? [];
	const levelValue =
		switching !== null && target !== undefined
			? (switching.effort ?? landsOn?.(switching.id) ?? models.find((choice) => choice.id === switching.id)?.defaultEffort ?? undefined)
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

	// A model under the agent in use is a model change; under another agent,
	// a move to that agent (Hotline Agent's accounts included). A move leaves
	// the page on its main level, where the new agent's models now are.
	const pick = (row: AccountRow, id: string) => {
		setLevel({ kind: "main" });
		if (row.agent === MORE_AGENTS) {
			void Promise.resolve(onAgent?.(id, undefined)).catch(() => {});
			return;
		}
		const agent = row.agent ?? "hotline";
		// An agent with no list yet is picked by its row, and runs its own model.
		if (agent === backendId && id === "") return;
		if (agent === backendId) switchTo(id);
		else void Promise.resolve(onAgent?.(agent, id === "" ? undefined : id)).catch(() => {});
	};
	const opens = (row: AccountRow) => row.unavailable === undefined && row.choices.length > 0;
	const shown = shownModels(models, switching?.id ?? inUse);
	const more = models.filter((choice) => !shown.includes(choice));
	const checked = switching?.id ?? inUse;
	const beating = switching !== null && !switching.answered ? switching.id : null;
	const openRow = level.kind === "account" ? elsewhere.find((row) => row.key === level.key) : undefined;
	const changes = elsewhere.length > 0 || onAddAccount !== undefined;
	const firstAgent = elsewhere.findIndex((row) => sectionOf(row) === "agents");

	const modelRow = (choice: ConfigChoice, mark?: string | null) => (
		// biome-ignore lint/a11y/useSemanticElements: one row of a list of choices, its check drawn as the menus draw it; a native radio cannot hold the row.
		<button
			key={choice.id}
			type="button"
			role="radio"
			aria-checked={choice.id === checked}
			aria-busy={choice.id === beating ? "true" : undefined}
			className="model-page-row"
			onClick={() => switchTo(choice.id)}
		>
			<span className={`model-page-check${choice.id === beating ? " beat" : ""}`}>{choice.id === checked && <CheckIcon />}</span>
			{mark !== undefined && <Mark id={mark} />}
			<span className="model-page-name">{choice.name}</span>
		</button>
	);

	const title = level.kind === "main" ? "Model" : level.kind === "more" ? head.name : level.kind === "agents" ? "Change agent" : (openRow?.name ?? "Change agent");
	const up = () => {
		if (level.kind === "main") onBack();
		else setLevel(level.kind === "account" ? { kind: "agents" } : { kind: "main" });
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
				<button type="button" className="control menu-back" title="Back" aria-label={level.kind === "main" ? "Back to the menu" : "Back"} onClick={up}>
					<ArrowLeftIcon />
					<span className="menu-back-title">{title}</span>
				</button>
			</Band>
			{/* What runs the teammate and how hard it thinks stay put; only the models under the
			    "Model" label scroll (owner, 2026-12-01). */}
			{level.kind === "main" && (
				<div className="model-page-body model-page-fixed">
					<div className="model-head">
						<Mark id={head.mark} size={14} />
						<span className="model-head-name">{head.name}</span>
						{head.kind !== "" && <span className="model-head-kind">{head.kind}</span>}
					</div>
					{notice}
					{levels.length > 1 && <EffortSlider levels={levels} value={levelValue} busy={levelsBusy} backendId={backendId} onChoose={chooseLevel} />}
					{fastShown !== null && (
						<button type="button" role="switch" aria-checked={fastShown.on} className="model-page-row model-fast" title={fastShown.note} onClick={flip}>
							<FastIcon className="model-page-check" />
							<span className="model-page-name">Fast</span>
							<span className="model-page-hint">{fastShown.note !== undefined && !fastShown.on ? "Unavailable" : fastShown.hint}</span>
							<span aria-hidden="true" className="switch" data-on={fastShown.on ? "true" : undefined} />
						</button>
					)}
					{speedShown !== null && (
						<Sizes label="Speed" hint={speedShown.hint} value={speedShown.value} choices={speedShown.choices} onChoose={(value) => send(value, speedShown.value, setPaced, onSpeed)} />
					)}
					{contextShown !== null && (
						<Sizes label="Context" value={contextShown.value} choices={contextShown.choices} onChoose={(value) => send(value, contextShown.value, setSized, onContext)} />
					)}
					<h3 className="menu-label">Model</h3>
				</div>
			)}
			<Scroll className="menu-scroll">
				<div className="model-page-body">
					{level.kind === "main" && (
						<>
							<div role="radiogroup" aria-label={`${head.name} models`}>
								{shown.map((choice) => modelRow(choice))}
							</div>
							{more.length > 0 && (
								<button type="button" className="model-page-row model-more" onClick={() => setLevel({ kind: "more" })}>
									<span className="model-page-check" />
									<span className="model-page-name">More models</span>
									<ChevronRightIcon className="model-page-chevron" />
								</button>
							)}
							{extra}
						</>
					)}
					{level.kind === "more" && (
						<div role="radiogroup" aria-label={`${head.name} models`}>
							{more.map((choice) => modelRow(choice))}
						</div>
					)}
					{level.kind === "agents" && (
						<>
							{elsewhere.map((row, at) => (
								<Fragment key={row.key}>
									{(at === 0 || at === firstAgent) && <h3 className="menu-label">{sectionOf(row) === "api" ? "API" : "Agents"}</h3>}
									<button
										type="button"
										className="model-page-row model-account"
										aria-disabled={row.unavailable !== undefined ? "true" : undefined}
										title={row.unavailable ?? (row.signIn === true ? "Opens its sign-in" : undefined)}
										onClick={() => {
											if (row.unavailable !== undefined) return;
											if (row.choices.length === 0) pick(row, "");
											else setLevel({ kind: "account", key: row.key });
										}}
									>
										<Mark id={row.mark} />
										<span className="model-page-name">{row.name}</span>
										{row.signIn === true ? <span className="model-page-signin">Sign in</span> : row.detail !== "" && <span className="model-page-hint">{row.detail}</span>}
										{opens(row) && <ChevronRightIcon className="model-page-chevron" />}
									</button>
								</Fragment>
							))}
							{onAddAccount !== undefined && (
								<>
									{elsewhere.length > 0 && <hr className="menu-rule" />}
									<button type="button" className="model-page-row model-add" onClick={onAddAccount}>
										<PlusIcon className="model-page-check" />
										<span className="model-page-name">Add an account…</span>
									</button>
								</>
							)}
						</>
					)}
					{level.kind === "account" && openRow !== undefined && (
						<div role="radiogroup" aria-label={openRow.name}>
							{openRow.choices.map((choice) => (
								// biome-ignore lint/a11y/useSemanticElements: one row of a list of choices, its check drawn as the menus draw it; a native radio cannot hold the row.
								<button key={choice.id} type="button" role="radio" aria-checked={choice.id === modelId} className="model-page-row" onClick={() => pick(openRow, choice.id)}>
									<span className="model-page-check">{choice.id === modelId && <CheckIcon />}</span>
									{marksDiffer(openRow) && <Mark id={markOfChoice(openRow, choice)} />}
									<span className="model-page-name">{choice.name}</span>
								</button>
							))}
						</div>
					)}
				</div>
			</Scroll>
			{/* Change agent stands pinned at the page's foot, where the menu's Model row was pressed
			    (owner, 2026-12-01): the way on is under the pointer, and the models fill the room above it. */}
			{level.kind === "main" && changes && (
				<div className="menu-foot model-foot">
					<button type="button" className="model-page-row model-change" onClick={() => setLevel({ kind: "agents" })}>
						<SwapIcon className="model-page-check" />
						<span className="model-page-name">Change agent</span>
						{changeMarks(elsewhere).length > 0 && (
							<span className="model-change-marks" aria-hidden="true">
								{changeMarks(elsewhere).map((mark) => (
									<Mark key={mark} id={mark} size={14} />
								))}
							</span>
						)}
						<ChevronRightIcon className="model-page-chevron" />
					</button>
				</div>
			)}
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
 */
function EffortSlider({ levels, value, busy, backendId, onChoose }: { levels: ConfigChoice[]; value: string | undefined; busy: boolean; backendId: string; onChoose(value: string): void }) {
	const at = Math.max(0, levels.findIndex((level) => level.id === value));
	// Whole names where four fit; the tab's short ones where there are more.
	const named = (level: ConfigChoice) => (levels.length > 4 ? tabLabel(level, backendId).label : isAuto(level) ? "Auto" : (PILL_SHORT[level.name] ?? level.name));
	return (
		<div className="effort-slider" data-busy={busy || undefined}>
			<h3 className="menu-label">Effort</h3>
			<input
				type="range"
				className="effort-range menu-slider"
				aria-label="Effort"
				aria-valuetext={levels[at]?.name}
				min={0}
				max={levels.length - 1}
				step={1}
				value={at}
				disabled={busy}
				style={{ "--at": `${(at / (levels.length - 1)) * 100}%` } as CSSProperties}
				onChange={(event) => {
					const level = levels[Number(event.target.value)];
					if (level !== undefined) onChoose(level.id);
				}}
			/>
			<div className="effort-stops" aria-hidden="true">
				{levels.map((level, index) => (
					<button key={level.id} type="button" tabIndex={-1} data-on={index === at || undefined} title={tabLabel(level, backendId).title} disabled={busy} onClick={() => onChoose(level.id)}>
						{named(level)}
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
