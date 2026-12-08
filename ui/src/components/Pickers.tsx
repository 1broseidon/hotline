import { type ReactNode, useEffect } from "react";
import { plainModel } from "../accounts";
import type { ConfigChoice, SessionConfig } from "../generated/contract";
import { landsOn } from "../effortLanding";
import { lastKnown, rememberKnown } from "../lastKnown";
import { useRoomRead } from "../roomReads";
import { useRawSetting, useRoomSettings } from "../room";
import { Picker } from "../ui/Menu";
import { modelWords, type Fast, type ModelChoices, type Speed } from "./ModelPicker";
import { wire, type RosterEntry } from "../wire";

/** Hotline Agent's stored backend id. Any other id is an ACP harness. */
const HOTLINE_AGENT = "hotline";

/**
 * The open teammate's model and effort, for the menu's Model row and its
 * page. They name what a turn would run on whether or not a session is up,
 * and offer the same choices: a harness teammate at rest has what its agent
 * last offered on this desk, filled in by the core, with its own choices
 * current, so nothing goes missing because the agent is not running. Each
 * model carries its own levels, so a switch shows the new model's levels at
 * once, at the effort the core lands it on. Only an agent that has never
 * reported here, and whose models the desk has not read out of band, is
 * sparse: the page names the harness. Mode is not here: it is the
 * teammate's own and lives on its Settings page.
 *
 * A refusal from the core is handed up, not shown: the conversation says it
 * under its band.
 */
export function useModelChoices({
	entry,
	models,
	onSaid,
	onAddAccount,
}: {
	entry: RosterEntry;
	models: ConfigChoice[];
	onSaid(said: string | null): void;
	/** Settings › Providers, where accounts are added. */
	onAddAccount?: (() => void) | undefined;
}): { choices: ModelChoices; extra: ReactNode } {
	const { persona, session } = entry;
	const personaId = persona.id;
	const { defaultModelId, lastModelId } = useRoomSettings();

	const hotline = persona.backendId === HOTLINE_AGENT;
	const modelChoices = session.models.length > 0 ? session.models : hotline ? models : [];
	// The strip names the model a turn would run on, whether or not a
	// session is up. For Hotline Agent that is the driver's own rule: the
	// teammate's choice when the list still has it, else the room default,
	// else the last model used, else the first choice — newest only on a
	// desk that has never run a model. For a harness it is the session's,
	// which at rest the core fills with the teammate's choice or its agent's
	// default; before the agent has ever reported here, the harness's own
	// name stands where the model will.
	const currentModel =
		session.currentModelId ??
		(hotline ? hotlineModel(persona.modelId, defaultModelId, lastModelId, modelChoices) : (persona.modelId ?? ""));
	// Every agent the teammate could run on, for the picker's Agents (task-287).
	const backends = useRoomRead("backends.list", "", true);
	const harnessName = backends?.find((one) => one.id === persona.backendId)?.name ?? null;
	const idleEfforts = useRoomRead("models.efforts", currentModel, hotline && currentModel !== "");
	const resting = session.configs.length === 0 && hotline;
	const configs: SessionConfig[] =
		session.configs.length > 0
			? session.configs
			: [
					...(resting && idleEfforts !== undefined && idleEfforts.choices.length > 0
						? [
								{
									id: "effort",
									name: "Effort",
									category: "effort" as const,
									// The stored effort, else the one the session will run at.
									currentId: persona.effortId ?? idleEfforts.defaultId ?? "",
									options: idleEfforts.choices,
								},
							]
						: []),
					...(resting ? restingSpeed(modelChoices.find((choice) => choice.id === currentModel)?.speeds, persona.configChoices?.["fast"]) : []),
				];
	// A model switch lands on an effort the core chooses, the teammate's or
	// the desk's last for the model, else the nearest level not above the
	// current one, set after the model: the answer says which.
	const setModel = async (modelId: string): Promise<string | null> => {
		onSaid(null);
		try {
			const info = await wire.command("session.set_model", { personaId, modelId });
			return info.configs.find((config) => config.category === "effort")?.currentId ?? null;
		} catch (error) {
			onSaid((error as Error).message);
			throw error;
		}
	};
	// A refusal is handed up and thrown on, as for the model, so the control
	// that drew the choice puts the old one back at once.
	const setConfig = async (configId: string, value: string) => {
		onSaid(null);
		try {
			await wire.command("session.set_config", { personaId, configId, value });
		} catch (error) {
			onSaid((error as Error).message);
			throw error;
		}
	};
	// What a switch will land on, by the core's rules, shown dimmed until
	// its answer says.
	const deskEfforts = useRawSetting("effortByModel");
	const predict = (modelId: string): string | undefined => {
		const key = `${persona.backendId}/${modelId}`;
		const model = agents.find((agent) => agent.id === persona.backendId)?.choices.find((choice) => choice.id === modelId);
		const desk = typeof deskEfforts === "object" && deskEfforts !== null ? (deskEfforts as Record<string, unknown>)[key] : undefined;
		return landsOn({
			levels: (model?.efforts ?? []).map((level) => level.id),
			default: model?.defaultEffort ?? undefined,
			teammate: persona.effortByModel?.[key],
			desk: typeof desk === "string" ? desk : undefined,
			current: effort?.currentId ?? undefined,
			currentLevels: (effort?.options ?? []).map((level) => level.id),
		});
	};

	const setBackend = async (backendId: string, modelId: string | undefined) => {
		onSaid(null);
		await wire
			.command("session.set_backend", { personaId, backendId, ...(modelId !== undefined ? { modelId } : {}) })
			.catch((error: Error) => onSaid(error.message));
	};
	const agents = (backends ?? []).map((backend) => ({
		id: backend.id,
		name: backend.name,
		...(backend.unavailable !== undefined && backend.unavailable !== null ? { unavailable: backend.unavailable } : {}),
		...(backend.signIn === true ? { signIn: true } : {}),
		// The live session's list, else the one the agent last reported here.
		choices: backend.id === persona.backendId && session.models.length > 0 ? session.models : (backend.models ?? []),
	}));
	// Before the agents are read, the teammate's own still lists what its
	// session offers, live or as its agent last offered it.
	if (!hotline && !agents.some((agent) => agent.id === persona.backendId)) {
		agents.push({ id: persona.backendId, name: harnessName ?? persona.backendId, choices: session.models });
	}

	// The model's pretty name, from any list the window holds, and the effort
	// a live session runs at. What a live session names is remembered, so a
	// resting teammate's strip still says it: never a model id, never a
	// model without the effort it last ran at.
	const listed = [...session.models, ...(agents.find((agent) => agent.id === persona.backendId)?.choices ?? []), ...models];
	const namedHere = listed.find((choice) => choice.id === currentModel || plainModel(choice.id) === plainModel(currentModel))?.name;
	const liveEffort = session.configs.find((config) => config.category === "effort");
	const liveEffortName = liveEffort?.options.find((option) => option.id === liveEffort.currentId)?.name ?? null;
	const live = session.currentModelId !== undefined;
	useEffect(() => {
		if (live && currentModel !== "" && namedHere !== undefined) {
			rememberKnown(personaId, { modelId: currentModel, name: namedHere, effort: liveEffortName });
		}
	}, [live, personaId, currentModel, namedHere, liveEffortName]);
	const known = lastKnown(personaId, currentModel);

	// Model, account, effort and agent in one pull-down: Hotline Agent's
	// accounts, then the other agents. It is always there, being the
	// teammate's menu as well: before the agents are read it has the model
	// alone, and a Hotline Agent teammate with no account left can still
	// move to an installed agent or add an account.
	const effort = configs.find((config) => config.category === "effort");
	// A harness that has never reported its levels here offers none to
	// change: the strip names the one it last ran at, a single level, so
	// nothing opens for it.
	const shownEffort =
		effort !== undefined
			? { value: effort.currentId ?? "", choices: effort.options }
			: known?.effort != null
				? { value: known.effort, choices: [{ id: known.effort, name: known.effort }] }
				: null;
	// Fast mode is the menu's toggle, not a picker of its own.
	const fastConfig = configs.find((config) => config.category === "fast");
	// Claude Code, Codex and Hotline Agent say on and off; Cursor says true and false.
	const fastOn = fastConfig?.options.find((option) => option.id === "on" || option.id === "true")?.id ?? "on";
	const fastOff = fastConfig?.options.find((option) => option.id === "off" || option.id === "false")?.id ?? "off";
	const hint = fastHint(persona.backendId, currentModel);
	// One rule for every agent, at rest and running: more than one speed
	// beyond Standard (Fast and Ultrafast) is a choice of speeds in the
	// switch's place; Fast alone is the switch; none is no row.
	const faster = fastConfig?.options.filter((option) => option.id !== fastOff) ?? [];
	const speed: Speed | null =
		fastConfig !== undefined && faster.length > 1
			? { value: fastConfig.currentId ?? fastOff, standard: fastOff, choices: fastConfig.options, hint }
			: null;
	const fast: Fast | null =
		fastConfig === undefined || speed !== null
			? null
			: {
					on: fastConfig.currentId === fastOn,
					hint,
					...(fastConfig.note !== undefined ? { note: fastConfig.note } : {}),
				};
	// So is the context the model may hold, where the agent offers a choice (Cursor's 300K or 1M).
	const contextConfig = configs.find((config) => config.category === "context");
	const others = configs.filter((config) => config.category === undefined || config.category === null);
	const choices: ModelChoices = {
		choices: hotline ? modelChoices : models,
		modelId: currentModel,
		backendId: persona.backendId,
		agents,
		onAgent: setBackend,
		...(!hotline && currentModel === "" && harnessName !== null ? { fallbackName: harnessName } : {}),
		...(known !== null ? { knownName: known.name } : {}),
		effort: shownEffort,
		plan: session.planUsage,
		onModel: setModel,
		onEffort: (value) => setConfig(effort?.id ?? "effort", value),
		fast,
		onFast: (on) => setConfig(fastConfig?.id ?? "fast", on ? fastOn : fastOff),
		speed,
		onSpeed: (value) => setConfig(fastConfig?.id ?? "fast", value),
		context: contextConfig === undefined ? null : { value: contextConfig.currentId ?? "", choices: contextConfig.options },
		onContext: (value) => setConfig(contextConfig?.id ?? "context", value),
		landsOn: predict,
		onAddAccount,
	};
	// The agent's other choices, each a picker of its own under the models.
	const extra =
		others.length === 0 ? null : (
			<div className="model-page-extra">
				{others.map((config) => (
					<div key={config.id} className="model-page-row">
						<span className="model-page-check" />
						<span className="model-page-name">{config.name}</span>
						<Picker value={config.currentId ?? ""} choices={config.options} placeholder={config.name} label={config.name} onChange={(value) => void setConfig(config.id, value).catch(() => {})} />
					</div>
				))}
			</div>
		);
	return { choices, extra };
}

/**
 * Hotline Agent's Fast row at rest: the speeds the desk says the model
 * runs at, the row its session would offer, at the speed the teammate kept
 * when the model still has it, else Standard, as its session would start.
 * None for a model with no speed beyond Standard.
 */
function restingSpeed(speeds: ConfigChoice[] | undefined, kept: string | undefined): SessionConfig[] {
	const standard = speeds?.[0];
	if (speeds === undefined || standard === undefined || speeds.length < 2) return [];
	const currentId = kept !== undefined && speeds.some((speed) => speed.id === kept) ? kept : standard.id;
	return [{ id: "fast", name: "Fast", category: "fast", currentId, options: speeds }];
}

/**
 * What fast mode costs, in the menu's few words: Claude Code bills it to
 * extra usage only, never the plan; Codex, and Hotline Agent on a ChatGPT
 * sign-in, spend the plan faster.
 */
function fastHint(backendId: string, modelId: string): string {
	if (backendId === "claude-acp") return "Extra usage only";
	if (backendId === "codex-acp") return "Uses more of plan";
	if (backendId === HOTLINE_AGENT && plainModel(modelId).startsWith("openai-codex/")) return "Uses more of plan";
	return "Costs more";
}

function hotlineModel(
	chosen: string | undefined,
	defaultModelId: string | null,
	lastModelId: string | null,
	choices: ConfigChoice[],
): string {
	if (chosen !== undefined && choices.some((one) => one.id === chosen)) return chosen;
	if (defaultModelId !== null && choices.some((one) => one.id === defaultModelId)) return defaultModelId;
	if (lastModelId !== null && choices.some((one) => one.id === lastModelId)) return lastModelId;
	return choices[0]?.id ?? "";
}

const unsaid = () => {};

/**
 * What runs a teammate, in the menu's Model row's words ("Opus 5.5 · High"),
 * for beside its name while the pointer is over it in the rail or on the
 * conversation's pill (owner, 2026-12-01). Mounted only for that while, so a
 * rail at rest reads nothing for it.
 */
export function ModelWords(props: { entry: RosterEntry; models: ConfigChoice[]; /** Standing alone, not after a name: no dot before it. */ bare?: boolean }) {
	// A row drawn from an older or partial roster has no session to read: it says nothing.
	const session = (props.entry as { session?: { models?: unknown; configs?: unknown } }).session;
	if (!Array.isArray(session?.models) || !Array.isArray(session.configs)) return null;
	return <SaidModel {...props} />;
}

function SaidModel({ entry, models, bare = false }: { entry: RosterEntry; models: ConfigChoice[]; bare?: boolean }) {
	const line = modelWords({ ...useModelChoices({ entry, models, onSaid: unsaid }).choices, fallbackName: "" }).line;
	// An agent that has not named its model yet says nothing rather than a placeholder.
	if (line === "" || line === "Model") return null;
	return <span className="hover-model">{bare ? line : ` · ${line}`}</span>;
}

