import { modelWords, ModelPage } from "../src/components/ModelPicker";
import { useModelChoices } from "../src/components/Pickers";
import type { ConfigChoice } from "../src/generated/contract";
import type { RosterEntry } from "../src/wire";

/**
 * A teammate's model as the menu shows it, for the tests: the Model row's
 * line (`.model-line`, what the row says runs the teammate) and the Model
 * page it opens, from the one hook both read.
 */
export function ModelOf({ entry, models, onSaid = () => {} }: { entry: RosterEntry; models: ConfigChoice[]; onSaid?: (said: string | null) => void }) {
	const { choices, extra } = useModelChoices({ entry, models, onSaid });
	return (
		<>
			<p className="model-line">{modelWords(choices).line}</p>
			<ModelPage {...choices} extra={extra} onBack={() => {}} onAgents={() => {}} />
		</>
	);
}
