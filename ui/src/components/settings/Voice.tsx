import { useEffect, useState } from "react";
import type { CapabilityOptions } from "../../generated/contract";
import { useModelsRevision, useRawSetting } from "../../room";
import { installedSummary } from "../../voice/deskModels";
import { wire } from "../../wire";
import { DeskModels, useDeskModels } from "../DeskModels";
import { CallSettings } from "../UseFor";
import type { Scope } from "./Group";
import { FlatPage } from "./Page";
import { OpenRow } from "./Rows";

/**
 * Voice: how calls run, then the desk's own speech models on a page under
 * it, since those are what Transcription and Speech run on when they run
 * on the desk. Providers keeps the accounts a call may also run on.
 *
 * The pane is this section's own rather than Settings', because it has a
 * page under it and the band has to say which one you are on, as
 * Providers, Tools and Skills do.
 */
export function VoiceSection({ onBack, scope }: { onBack?: (() => void) | undefined; scope?: Scope }) {
	const [open, setOpen] = useState(false);
	/* What each job can run on. Null until it arrives, and for good on a desk too old to say. */
	const [capabilities, setCapabilities] = useState<CapabilityOptions | null>(null);
	const modelsRevision = useModelsRevision();
	const voice = useRawSetting("voice");

	const reloadCapabilities = () =>
		wire
			.command("capabilities.options", {})
			.then(setCapabilities)
			.catch(() => setCapabilities(null));

	// A connection or a model coming or going, or a call setting written, changes what it shows.
	// biome-ignore lint/correctness/useExhaustiveDependencies: voice and modelsRevision are what change the answer; reloadCapabilities reads only a setter.
	useEffect(() => {
		void reloadCapabilities();
	}, [modelsRevision, JSON.stringify(voice)]);

	// A model installed or removed changes what can hear and speak.
	const desk = useDeskModels(() => void reloadCapabilities());

	// The desk's own models are the desk's (`voice.models` on the active desk).
	if (open) {
		return (
			<FlatPage title="Voice models" onBack={() => setOpen(false)}>
				<DeskModels desk={desk} options={capabilities} voice={voice} where={scope?.desk} />
			</FlatPage>
		);
	}

	return (
		<FlatPage title="Voice" onBack={onBack}>
			{capabilities !== null && <CallSettings options={capabilities} voice={voice} onChanged={() => void reloadCapabilities()} />}
			{/* One row under the calls, no heading of its own; its page says where the models are kept. */}
			<div className="flat-rows">
				<OpenRow title="Voice models" value={desk.models !== null ? installedSummary(desk.models) : undefined} onOpen={() => setOpen(true)} />
			</div>
		</FlatPage>
	);
}
