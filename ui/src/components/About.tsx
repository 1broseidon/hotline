import { dataDirectory, openLink, revealPath } from "../native";
import { HotlineMark } from "../ui/HotlineMark";
import { ComputerWord } from "./settings/format";
import { Group } from "./settings/Group";
import { SettingsPage } from "./settings/Page";
import type { Scope } from "./settings/Group";
import { OpenRow, Row, TextKey } from "./settings/Rows";
import { UpdatesSection } from "./UpdatesSection";

/** What Hotline is, in one line: a team of assistants, never a coding tool. */
const WHAT = "A local-first room for your team of assistants.";

/**
 * What the desk's own hearing is made of, credited as their licences ask
 * (voice.md, Hearing on the desk): the project by name, what it does here
 * and whose it is, and its licence, which the row opens. The models are
 * downloaded, not shipped, but they run here.
 */
const CREDITS = [
	{
		name: "NVIDIA Parakeet",
		role: "Speech models · TDT 0.6B v3 and 110M, quantized by sherpa-onnx",
		licence: "CC BY 4.0",
		url: "https://creativecommons.org/licenses/by/4.0/",
	},
	{ name: "OpenAI Whisper", role: "Speech model · large-v3-turbo, quantized by sherpa-onnx", licence: "MIT", url: "https://github.com/openai/whisper/blob/main/LICENSE" },
	{ name: "Moonshine Base", role: "Speech model · Useful Sensors, quantized by sherpa-onnx", licence: "MIT", url: "https://github.com/usefulsensors/moonshine/blob/main/LICENSE" },
	{ name: "sherpa-onnx", role: "Speech engine · k2-fsa", licence: "Apache 2.0", url: "https://github.com/k2-fsa/sherpa-onnx/blob/master/LICENSE" },
	{ name: "ONNX Runtime", role: "Model runtime · Microsoft", licence: "MIT", url: "https://github.com/microsoft/onnxruntime/blob/main/LICENSE" },
	{ name: "Symphonia", role: "AAC decoding", licence: "MPL 2.0", url: "https://github.com/pdeljanov/Symphonia/blob/master/LICENSE" },
	{
		name: "Gradium Phonon 31M",
		role: "Voice model · English and its voices, built on Kyutai's Pocket TTS and Mimi",
		licence: "Apache 2.0",
		url: "https://huggingface.co/gradium/phonon-31m-en/blob/main/LICENSE",
	},
	{ name: "ptts", role: "Voice engine · Gradium", licence: "MIT or Apache 2.0", url: "https://github.com/gradium-ai/xn-ptts" },
];

/** A path in the home folder as "~/…", as Skills writes its folder. */
function homeShort(path: string): string {
	return path.replace(/^\/(?:Users|home)\/[^/]+(?=\/|$)/, "~");
}

/**
 * Who this window is, its updates, and where it keeps the room. The
 * version, its updates and the data directory are this computer's,
 * whichever desk the rail has chosen; a browser tab has no data directory.
 * The version is said once, on the updates' own row.
 */
export function AboutSection({ scope, onBack }: { scope?: Scope; onBack?: (() => void) | undefined } = {}) {
	const dir = dataDirectory();
	return (
		<SettingsPage title="About" scope={scope?.computer} onBack={onBack}>
			<div className="set-block set-about">
				<HotlineMark className="set-about-mark" width={40} plain />
				<div className="min-w-0">
					<p className="set-about-name">Hotline</p>
					<p className="set-about-what">{WHAT}</p>
				</div>
			</div>
			<UpdatesSection embedded scope={scope} />
			{dir !== "" && (
				<Group title={ComputerWord()}>
					<Row title="Data folder" detail={<span className="set-mono selectable">{homeShort(dir)}</span>} tip={dir}>
						<TextKey tip="Show in Finder" onClick={() => void revealPath(dir)}>
							Reveal
						</TextKey>
					</Row>
				</Group>
			)}
			<Group title="Links">
				<OpenRow external title="Hotline on GitHub" detail="Source, releases, issues" onOpen={() => void openLink("https://github.com/1broseidon/hotline")} />
			</Group>
			<Group title="Credits">
				{CREDITS.map((credit) => (
					<OpenRow
						key={credit.name}
						external
						title={credit.name}
						detail={credit.role}
						value={credit.licence}
						valueMono
						label={`${credit.name} licence, ${credit.licence}`}
						onOpen={() => void openLink(credit.url)}
					/>
				))}
			</Group>
		</SettingsPage>
	);
}
