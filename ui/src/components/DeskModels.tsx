import { useEffect, useRef, useState } from "react";
import type { CapabilityOptions, SpeechModel } from "../generated/contract";
import { openLink } from "../native";
import { Refusal } from "../ui/Refusal";
import { noteDeskModels } from "../voice/desk";
import { busy, installedChanged, languageHint, megabytes, modelKind, modelLine, progress, usedForCalls } from "../voice/deskModels";
import { wire } from "../wire";
import { Group } from "./settings/Group";
import { ConfirmRow, EmptyRow, Glyph, MoreKey, Row, TextKey } from "./settings/Rows";

/** How often a download under way is asked after. */
const POLL_MS = 500;

type ModelCommand = "voice.model_install" | "voice.model_cancel" | "voice.model_remove";

/** The desk's own speech models as the desk last said, and the way to act on one. */
export type DeskModelsState = {
	/** Null until the desk answers. */
	models: SpeechModel[] | null;
	refusal: string | null;
	act(cmd: ModelCommand, modelId: string): void;
};

/**
 * The desk's own speech models, asked once and then again while a download
 * is under way, until it settles. Voice holds this for both its row and the
 * page under it, so a download keeps being followed whichever is open.
 */
export function useDeskModels(onInstalledChanged: () => void): DeskModelsState {
	const [models, setModels] = useState<SpeechModel[] | null>(null);
	const [refusal, setRefusal] = useState<string | null>(null);
	const shown = useRef<SpeechModel[] | null>(null);
	const changed = useRef(onInstalledChanged);
	changed.current = onInstalledChanged;

	const take = (next: SpeechModel[]) => {
		noteDeskModels(next);
		if (shown.current !== null && installedChanged(shown.current, next)) changed.current();
		shown.current = next;
		setModels(next);
	};

	// biome-ignore lint/correctness/useExhaustiveDependencies: take reads only refs and setters.
	useEffect(() => {
		void wire
			.command("voice.models", {})
			.then(take)
			.catch((error: Error) => setRefusal(error.message));
	}, []);

	// biome-ignore lint/correctness/useExhaustiveDependencies: take reads only refs and setters.
	useEffect(() => {
		if (models === null || !busy(models)) return;
		const timer = setTimeout(() => {
			void wire
				.command("voice.models", {})
				.then(take)
				.catch(() => {});
		}, POLL_MS);
		return () => clearTimeout(timer);
	}, [models]);

	const act = (cmd: ModelCommand, modelId: string) => {
		setRefusal(null);
		wire
			.command(cmd, { modelId })
			.then(take)
			.catch((error: Error) => setRefusal(error.message));
	};

	return { models, refusal, act };
}

/**
 * The desk's own speech models, the page under Settings › Voice: what is
 * installed and what it takes, then what Hotline offers to download, each
 * with the job it does as a mono tag. Nothing is downloaded until the
 * person presses Download; the desk checks what arrives against the hash it
 * pins (voice.md, Hearing on the desk). A model's credit and licence, and
 * its removal, are in its row's "…".
 */
export function DeskModels({
	desk,
	options,
	voice,
}: {
	desk: DeskModelsState;
	/** What the jobs run on now, for each model's tag and whether calls use it; null from a desk too old to say. */
	options: CapabilityOptions | null;
	/** `settings.voice` as written, for whether calls run Turn by turn. */
	voice: unknown;
}) {
	const [removing, setRemoving] = useState<string | null>(null);
	const { models, refusal, act } = desk;
	if (models === null) return refusal === null ? null : <Refusal message={refusal} />;
	const language = typeof navigator === "undefined" ? "en" : navigator.language;
	const installed = models.filter((model) => model.state === "installed");
	const offered = models.filter((model) => model.state !== "installed");

	const installedLine = (model: SpeechModel) =>
		model.error ??
		[model.detail, options !== null && usedForCalls(model, options, voice) ? "Used for calls" : "", languageHint(model, models, language) ?? ""]
			.filter((part) => part !== "")
			.join(" · ");

	return (
		<>
			<Group title="Installed" count={installed.length}>
				{installed.length === 0 ? (
					<EmptyRow>Nothing installed yet</EmptyRow>
				) : (
					installed.map((model) =>
						removing === model.id ? (
							<ConfirmRow
								key={model.id}
								question={`Remove ${model.name}?`}
								detail={`Frees ${megabytes(model.diskBytes)}`}
								act="Remove"
								holdCancel={false}
								onCancel={() => setRemoving(null)}
								onAct={() => {
									setRemoving(null);
									act("voice.model_remove", model.id);
								}}
							/>
						) : (
							<Row
								key={model.id}
								glyph={<Glyph state={model.error === undefined ? "on" : "broken"} label={model.error === undefined ? "Installed" : "Broken"} />}
								title={model.name}
								tag={modelKind(model, options).toLowerCase()}
								detail={installedLine(model)}
								tone={model.error === undefined ? undefined : "danger"}
							>
								{model.diskBytes > 0 && <span className="set-value set-value-slotted" data-mono="">{megabytes(model.diskBytes)}</span>}
								<MoreKey
									label={`More for ${model.name}`}
									entries={[
										...(model.credit !== ""
											? [{ kind: "item" as const, id: "credits", text: "Licence ↗", detail: model.credit, onSelect: () => void openLink(model.licenceUrl) }]
											: []),
										{ kind: "item" as const, id: "remove", text: "Remove…", danger: true, onSelect: () => setRemoving(model.id) },
									]}
								/>
							</Row>
						),
					)
				)}
			</Group>
			{offered.length > 0 && (
				<Group title="Available" count={offered.length}>
					{offered.map((model) => {
						const moving = model.state === "downloading" || model.state === "unpacking";
						return (
							<Row
								key={model.id}
								glyph={moving ? <Glyph state="warn" label="Downloading" /> : undefined}
								title={model.name}
								tag={modelKind(model, options).toLowerCase()}
								detail={model.error ?? (moving ? modelLine(model) : model.detail)}
								tone={model.error === undefined ? undefined : "danger"}
							>
								{!moving && <span className="set-value set-value-slotted" data-mono="">{megabytes(model.downloadBytes)}</span>}
								{model.state === "available" && (
									<TextKey label={`Download ${model.name}, ${megabytes(model.downloadBytes)}`} onClick={() => act("voice.model_install", model.id)}>
										Download
									</TextKey>
								)}
								{moving && (
									<TextKey label={`Stop downloading ${model.name}`} onClick={() => act("voice.model_cancel", model.id)}>
										Cancel
									</TextKey>
								)}
								{model.state === "downloading" && (
									<span
										role="progressbar"
										aria-label={`Downloading ${model.name}`}
										aria-valuemin={0}
										aria-valuemax={100}
										aria-valuenow={Math.round(progress(model) * 100)}
										className="set-progress"
									>
										<span style={{ width: `${progress(model) * 100}%` }} />
									</span>
								)}
							</Row>
						);
					})}
				</Group>
			)}
			{refusal !== null && <Refusal message={refusal} />}
		</>
	);
}
