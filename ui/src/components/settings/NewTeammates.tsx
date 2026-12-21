import { type ReactNode, useEffect, useState } from "react";
import type { BackendChoice, ConfigChoice } from "../../generated/contract";
import { useModelsRevision } from "../../room";
import { Picker } from "../../ui/Menu";
import { wire } from "../../wire";
import { BackendPicker } from "../BackendPicker";
import { Group } from "./Group";
import { type Back, SettingsPage } from "./Page";
import { EmptyRow, OpenRow, Row } from "./Rows";

/**
 * The agent and model a new teammate starts with. Which a desk can offer
 * depends on what is installed and signed in there, so each desk keeps its
 * own (`defaultBackendId`, `defaultModelId`), on its Providers page.
 */
export type NewTeammates = {
	backendId: string;
	modelId: string | null;
	onBackend(id: string): void;
	onModel(id: string | null): void;
};

/** The active desk's agents, null until it answers, and its models, read again whenever the room says they changed. */
export function useAgentChoices(): { backends: BackendChoice[] | null; models: ConfigChoice[] } {
	const [backends, setBackends] = useState<BackendChoice[] | null>(null);
	const [models, setModels] = useState<ConfigChoice[]>([]);
	const modelsRevision = useModelsRevision();
	useEffect(() => {
		void wire
			.command("backends.list", {})
			.then(setBackends)
			.catch(() => setBackends([]));
	}, []);
	// biome-ignore lint/correctness/useExhaustiveDependencies: modelsRevision is the room saying the list changed.
	useEffect(() => {
		let current = true;
		void wire
			.command("models.list", {})
			.then((next) => current && setModels(next))
			.catch(() => current && setModels([]));
		return () => {
			current = false;
		};
	}, [modelsRevision]);
	return { backends, models };
}

/** The agent's name as its row says it. */
function agentName(backends: readonly BackendChoice[] | null, id: string): string {
	return backends?.find((one) => one.id === id)?.name ?? "Hotline Agent";
}

/** New teammates: the agent, a page of its own (a list with what each needs), and the model while the agent is Hotline's. */
export function NewTeammatesGroup({ teammates, backends, models, onAgent }: { teammates: NewTeammates; backends: BackendChoice[] | null; models: ConfigChoice[]; onAgent(): void }) {
	const name = agentName(backends, teammates.backendId);
	return (
		<Group title="New teammates">
			<OpenRow title="Agent" value={name} label={`Agent: ${name}`} onOpen={onAgent} />
			{(teammates.backendId === "hotline" || teammates.backendId === "") && (
				<Row title="Model">
					<Picker
						updown
						value={teammates.modelId ?? ""}
						choices={[{ id: "", name: "Last used" }, ...models]}
						placeholder="Last used"
						label="Default model"
						onChange={(id) => teammates.onModel(id === "" ? null : id)}
					/>
				</Row>
			)}
		</Group>
	);
}

/** The agent a new teammate starts with, chosen from every agent the desk knows. */
export function AgentPage({ teammates, backends, back, scope, children }: { teammates: NewTeammates; backends: BackendChoice[] | null; back: Back; scope?: string | undefined; children?: ReactNode }) {
	return (
		<SettingsPage title="Agent" back={back} meta={agentName(backends, teammates.backendId)} scope={scope}>
			{backends !== null && backends.length > 0 ? (
				<BackendPicker backends={backends} selected={teammates.backendId} name="setting-backend" label="Agent for new teammates" onSelect={teammates.onBackend} />
			) : (
				<Group title="Built in">
					<EmptyRow>Reading agents…</EmptyRow>
				</Group>
			)}
			{children}
		</SettingsPage>
	);
}
