import { useEffect, useState } from "react";
import type { CapabilityOptions } from "../../generated/contract";
import { useActiveDesk } from "../../desks";
import { deskTagName, useLinkNames } from "../../deskLinks";
import { useModelsRevision, useRawSetting } from "../../room";
import { type CALL_WORDS, callFront, callKind } from "../../useFor";
import { installedSummary, megabytes, modelKind } from "../../voice/deskModels";
import { wire } from "../../wire";
import { DeskModels, useDeskModels } from "../DeskModels";
import { CallSettings, ListenForPage } from "../UseFor";
import { count } from "./format";
import { Group, type Scope } from "./Group";
import { SettingsPage } from "./Page";
import { OpenRow } from "./Rows";

/** What a call runs as, in two words, for the page's state line. */
const KIND_WORDS = { live: "Realtime calls", "turn-by-turn": "Turn by turn", off: "Calls off" } as const satisfies Record<keyof typeof CALL_WORDS, string>;

/**
 * Voice: how calls run, then the desk's own speech models, each a row that
 * opens the page where models are downloaded and removed, since those are
 * what Transcription and Speech run on when they run on the desk. Providers
 * keeps the accounts a call may also run on.
 */
export function VoiceSection({ onBack, scope }: { onBack?: (() => void) | undefined; scope?: Scope }) {
	const [open, setOpen] = useState<"models" | "words" | null>(null);
	/* What each job can run on. Null until it arrives, and for good on a desk too old to say. */
	const [answer, setAnswer] = useState<CapabilityOptions | null>(null);
	const modelsRevision = useModelsRevision();
	const voice = useRawSetting("voice");
	const here = useActiveDesk();
	const names = useLinkNames();

	const reloadCapabilities = () =>
		wire
			.command("capabilities.options", {})
			.then(setAnswer)
			.catch(() => setAnswer(null));

	// A connection or a model coming or going, or a call setting written, changes what it shows.
	// biome-ignore lint/correctness/useExhaustiveDependencies: voice and modelsRevision are what change the answer; reloadCapabilities reads only a setter.
	useEffect(() => {
		void reloadCapabilities();
	}, [modelsRevision, JSON.stringify(voice)]);

	// A model installed or removed changes what can hear and speak.
	const desk = useDeskModels(() => void reloadCapabilities());
	// The desk names its own machine "this Mac" whichever window asks; a
	// desk on a server is not this Mac, so it goes by its short name here.
	const capabilities: CapabilityOptions | null =
		answer === null || here?.kind !== "remote" ? answer : { ...answer, deviceName: deskTagName(here, names) };

	const where = scope?.desk;
	// The desk's own models are the desk's (`voice.models` on the active desk).
	if (open === "models") {
		return (
			<SettingsPage
				title="Voice models"
				back={{ label: "Voice", onBack: () => setOpen(null) }}
				meta={desk.models === null ? undefined : installedSummary(desk.models)}
				scope={where}
			>
				<DeskModels desk={desk} options={capabilities} voice={voice} />
			</SettingsPage>
		);
	}
	if (open === "words") {
		return <ListenForPage voice={voice} back={{ label: "Voice", onBack: () => setOpen(null) }} where={where} onChanged={() => void reloadCapabilities()} />;
	}

	const kind = capabilities === null ? null : callKind(callFront(voice, capabilities.live ?? []));
	const installed = (desk.models ?? []).filter((model) => model.state === "installed");
	return (
		<SettingsPage
			title="Voice"
			meta={kind === null ? undefined : `${KIND_WORDS[kind]}${desk.models !== null ? ` · ${count(installed.length, "voice model")}` : ""}`}
			scope={where}
			docs="use/voice/#set-up-calls"
			onBack={onBack}
		>
			{capabilities !== null && <CallSettings options={capabilities} voice={voice} onChanged={() => void reloadCapabilities()} onWords={() => setOpen("words")} />}
			<Group title="Voice models" count={desk.models === null ? undefined : installed.length}>
				{installed.map((model) => (
					<OpenRow
						key={model.id}
						title={model.name}
						tag={modelKind(model, capabilities).toLowerCase()}
						detail={model.detail}
						value={model.diskBytes > 0 ? megabytes(model.diskBytes) : undefined}
						valueMono
						onOpen={() => setOpen("models")}
					/>
				))}
				<OpenRow
					title={installed.length === 0 ? "Download a model" : "All models"}
					detail={desk.models === null ? undefined : "Free to download"}
					value={desk.models === null ? undefined : count(desk.models.length, "model")}
					onOpen={() => setOpen("models")}
				/>
			</Group>
		</SettingsPage>
	);
}
