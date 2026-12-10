import { type ReactNode, useEffect, useRef, useState } from "react";
import { type Agent, type AgentRow, agentPage, FIRST_CLASS, HOTLINE, modelFor, SETUP_DOCS } from "../agents";
import type { ConfigChoice, FolderGrant, PersonaDraft, Provider } from "../generated/contract";
import { CheckIcon, ChevronRightIcon } from "../icons";
import { openLink } from "../native";
import { suggestName } from "../names";
import { useRoomSettings } from "../room";
import { refreshRoomRead } from "../roomReads";
import { Avatar } from "../ui/Avatar";
import { harnessMark } from "../ui/Mark";
import { Picker } from "../ui/Menu";
import { Refusal } from "../ui/Refusal";
import { wire } from "../wire";
import { AgentMark, NeedKey, SignInRow, useDeskAgents } from "./AgentSwitcher";
import { FacePreview, newFaceSeed } from "./FacePreview";
import { PathField } from "./PathField";
import { hotlineModel } from "./Pickers";
import { Row, RowText, SwitchRow } from "./settings/Rows";
import { signInServices } from "./ServicePicker";
import { BACKGROUND_ABOUT, COMPUTER_ABOUT, FolderRows, foldersNote, MACHINE_ABOUT } from "./Teammate";
import { goalOf, type Helps, HelpsWith, OtherAgentsPicker, RunsOnPicker } from "./TeammatePickers";

/** Agents signed in on their rows while the form is open, and whether by an API key. */
export type SignedHere = ReadonlyMap<string, boolean>;

const NONE_SIGNED: SignedHere = new Map();

/** Why a teammate on another agent is not held to its folder, for the words' tooltip. */
const HARNESS_ABOUT =
	"Permissions are managed by this external harness. Selecting it trusts its tools and configuration; Hotline's shell sandbox does not confine it.";

/**
 * Making a teammate, the one form for both ways in: the setup wizard's
 * second step (`first`) and the plus. Its face large, as the desk will
 * draw it (`avatar.preview`, the seed sent with the draft), a name with the
 * dice (a roll draws a new name and a new face; typing changes only the
 * name), then what it runs on as a row of circles (the first-class agents,
 * and "…" for the others in a sheet) and what it helps with as chips over
 * the goal's words (Custom to write and refine its own), and one lit key.
 * The first teammate comes with a name already suggested, the goal any
 * helper starts on, and only agents that are ready; from the plus the name
 * is the person's to give, any agent this desk can start may be chosen (one
 * that needs a sign-in or an account says so beneath, with its key, as on
 * the Agent page), and all the rest the form has ever asked — the model,
 * the folder and the folders it may read, whole machine, background work, a
 * computer and the picture — waits behind More.
 *
 * A teammate is an identity (`goal`), a workspace (`cwd`), an agent
 * (`backendId`) and — on Hotline Agent only — a model under a name. An ACP
 * agent brings its own models once its session is up, so none is asked.
 * Created, it is opened at once and started.
 */
export function TeammateForm({
	first = false,
	models,
	head,
	canRunOn = null,
	signedHere: signedAbove,
	onSignedIn: onSignedAbove,
	said,
	onBack,
	onProviders,
	onCreated,
}: {
	/** The wizard's first teammate. */
	first?: boolean;
	models: ConfigChoice[];
	/** What stands above the face: the wizard's step and heading. */
	head?: ReactNode;
	/** The agent `welcome` says the room can already run on, before the desk's list is read. */
	canRunOn?: string | null;
	/** The wizard's own sign-ins; the plus keeps its own. */
	signedHere?: SignedHere;
	onSignedIn?: (backendId: string, withKey: boolean) => void;
	/** A refusal from outside the form (the wizard's reads). */
	said?: ReactNode;
	/** The wizard's Back, beside Create. */
	onBack?: () => void;
	/** Opens Settings › Providers, for Hotline Agent with no account. */
	onProviders?: (() => void) | undefined;
	onCreated(personaId: string): void;
}) {
	const { defaultBackendId } = useRoomSettings();
	const [signedOwn, setSignedOwn] = useState<SignedHere>(NONE_SIGNED);
	const signedHere = signedAbove ?? signedOwn;
	const signedIn = (backendId: string, withKey: boolean) => {
		if (onSignedAbove !== undefined) return onSignedAbove(backendId, withKey);
		setSignedOwn((was) => new Map(was).set(backendId, withKey));
		refreshRoomRead("backends.list");
	};
	const { first: firsts, others } = useWizardAgents(models, signedHere);
	const roomModel = useHotlineModel(models);
	const [name, setName] = useState(() => (first ? suggestName("") : ""));
	const [seed, setSeed] = useState(newFaceSeed);
	const [picked, setPicked] = useState<string | null>(null);
	const [pickedModel, setPickedModel] = useState<string | null>(null);
	// Helps with Anything until the person picks another, here as in the wizard.
	const [helps, setHelps] = useState<Helps>({ chip: "Anything", custom: "" });
	const goal = goalOf(helps);
	// The other agent picked in the sheet, a circle of its own while the form is open.
	const [extra, setExtra] = useState<string | null>(null);
	const [othersOpen, setOthersOpen] = useState(false);
	const othersKey = useRef<HTMLButtonElement>(null);
	const [more, setMore] = useState(false);
	const [cwd, setCwd] = useState("");
	const [folders, setFolders] = useState<FolderGrant[]>([]);
	const [machine, setMachine] = useState(false);
	const [backgroundWork, setBackgroundWork] = useState(false);
	const [computer, setComputer] = useState(false);
	const [computerReady, setComputerReady] = useState(false);
	const [picture, setPicture] = useState(true);
	const [busy, setBusy] = useState(false);
	const [refusal, setRefusal] = useState<string | null>(null);

	// A computer is offered only where one can start.
	useEffect(() => {
		if (first) return;
		void wire
			.command("computer.runtimes", {})
			.then((reports) => setComputerReady(reports.some((one) => one.state === "ready")))
			.catch(() => setComputerReady(false));
	}, [first]);

	const rows = [...firsts, ...others];
	// The first teammate runs on an agent that is ready; from the plus, on any this desk can start.
	const choices = rows.filter((one) => (first ? isReady(one) : startable(one)));
	// The one picked, else the room's default when it is ready, else the first
	// ready, so a working agent is never passed over for one that needs
	// setting up; with none ready, the room's default, else the first.
	const agent =
		choices.find((one) => one.id === picked) ??
		choices.find((one) => one.id === defaultBackendId && isReady(one)) ??
		choices.find(isReady) ??
		choices.find((one) => one.id === defaultBackendId) ??
		choices[0];
	const backendId = agent?.id ?? canRunOn;
	const onHotline = backendId === HOTLINE || backendId === null;
	const model = models.find((one) => one.id === pickedModel) ?? roomModel;
	const runsOn = (one: AgentRow) => (one.id === HOTLINE && model !== null ? `${one.name} · ${model.name}` : one.name);
	// A circle per first-class agent that could be chosen, and one for another agent once it is the choice.
	const pickable = (one: AgentRow) => choices.some((choice) => choice.id === one.id);
	const outside = extra ?? (agent !== undefined && !FIRST_CLASS.includes(agent.id) ? agent.id : null);
	const circles = [...firsts.filter(pickable), ...others.filter((one) => one.id === outside && pickable(one))].map((row) => ({ row, dim: !isReady(row) }));
	const choose = (id: string) => {
		setPicked(id);
		if (!FIRST_CLASS.includes(id)) setExtra(id);
	};
	const refineOff = agent !== undefined && !isReady(agent) ? "Agent not ready" : null;

	const create = async () => {
		const trimmed = name.trim();
		if (trimmed === "" || backendId === null || busy) return;
		setBusy(true);
		setRefusal(null);
		// The wizard's choice becomes the room's default, so the next teammate
		// lands there too. The draft names the agent either way, so a refusal
		// here stops nothing.
		if (first && backendId !== defaultBackendId) await wire.command("settings.update", { patch: { defaultBackendId: backendId } }).catch(() => {});
		const draft: PersonaDraft = { name: trimmed };
		if (goal.trim()) draft.goal = goal.trim();
		if (cwd.trim()) draft.cwd = cwd.trim();
		draft.backendId = backendId;
		if (onHotline && model !== null) draft.modelId = model.id;
		if (onHotline && machine) draft.reach = "machine";
		if (backgroundWork) draft.backgroundWork = true;
		if (computerReady && computer) draft.computer = { enabled: true };
		if (folders.length > 0) draft.folders = folders;
		if (picture) draft.faceSeed = seed;
		try {
			await createTeammate(draft, picture, onCreated);
		} catch (error) {
			setRefusal(error instanceof Error ? error.message : String(error));
			setBusy(false);
		}
	};

	const createKey = (
		<button type="submit" className="control btn btn-primary wz-cta" disabled={busy || name.trim() === "" || backendId === null}>
			Create
		</button>
	);

	return (
		<form
			className="wz-stage"
			data-first={first || undefined}
			onSubmit={(event) => {
				event.preventDefault();
				void create();
			}}
		>
			{head}
			<div className="wz-face">
				{/* The face it will wear, drawn by the desk from the seed the draft sends; the dice rolls it with the name. */}
				{picture ? <FacePreview seed={seed} name={name.trim() || "?"} size={120} /> : <Avatar id={seed} name={name.trim() || "?"} size={120} />}
			</div>
			<div className="wz-fields">
				<div>
					<label className="label" htmlFor="wz-name">
						Name
					</label>
					<div className="wz-name relative">
						<input
							id="wz-name"
							className="field"
							value={name}
							// biome-ignore lint/a11y/noAutofocus: from the plus the pane opens only when New teammate is asked for, and its name is the first thing it asks.
							autoFocus={!first}
							autoComplete="off"
							spellCheck={false}
							placeholder={first ? undefined : "Name your teammate"}
							onChange={(event) => setName(event.target.value)}
						/>
						<button
								type="button"
								className="nt-dice"
								title="Roll name and face"
								aria-label="Roll name and face"
								onClick={() => {
									setName((was) => suggestName(was));
									setSeed(newFaceSeed());
								}}
							>
							<DiceGlyph />
						</button>
					</div>
				</div>
				<RunsOnPicker
					circles={circles}
					chosen={agent?.id}
					line={
						agent === undefined ? (
							"No agent ready"
						) : (
							<>
								{runsOn(agent)}
								{!first && !onHotline && <span className="wz-runs-own"> · Its own permissions</span>}
							</>
						)
					}
					lineTip={!first && !onHotline ? HARNESS_ABOUT : undefined}
					others={others.length > 0}
					othersRef={othersKey}
					onChoose={choose}
					onOthers={() => setOthersOpen(true)}
				/>
				{/* An agent that needs a sign-in or an account says so under Runs on, with its key. */}
				{!first && agent !== undefined && !isReady(agent) && (
					<div className="wz-rows wz-under">
						<WizardRow row={agent} lead={false} model={model} providers={[]} signedHere={signedHere} onSignedIn={signedIn} onConnect={() => onProviders?.()} />
					</div>
				)}
				<HelpsWith helps={helps} backendId={backendId} refineOff={refineOff} disabled={busy} onChange={setHelps} />
				{!first && (
					<div className="set-pane">
						<button type="button" className="set-row set-open wz-fold" aria-expanded={more} onClick={() => setMore((was) => !was)}>
							<RowText title="More" />
							<span className="set-end">
								<ChevronRightIcon className="set-slot" />
							</span>
						</button>
					</div>
				)}
				{!first && more && (
					<div className="set-pane wz-more">
						{onHotline && models.length > 0 && (
							<Row title="Model">
								<Picker updown value={model?.id ?? ""} choices={models} placeholder="Model" label="Model" onChange={setPickedModel} />
							</Row>
						)}
						<div className="wz-block">
							<label className="label" htmlFor="wz-cwd" title={folderAbout(onHotline, machine, agent?.name ?? "This agent")}>
								Folder
							</label>
							<PathField id="wz-cwd" value={cwd} placeholder="Its own new folder" onChange={setCwd} />
						</div>
						<div className="wz-block">
							<p className="label">Also reads</p>
							<div className="grouped">
								<FolderRows folders={folders} disabled={busy} onChange={setFolders} />
							</div>
							{folders.length > 0 && <p className="hint">{foldersNote({ hotline: onHotline, machine, takesFolders: true, computer: computerReady && computer })}</p>}
						</div>
						{onHotline && <SwitchRow title="Whole machine" tip={MACHINE_ABOUT} checked={machine} disabled={busy} onChange={setMachine} />}
						<SwitchRow title="Background work" tip={BACKGROUND_ABOUT} checked={backgroundWork} disabled={busy} onChange={setBackgroundWork} />
						{computerReady && <SwitchRow title="Computer" tip={COMPUTER_ABOUT} checked={computer} disabled={busy} onChange={setComputer} />}
						<SwitchRow title="Picture" detail={picture ? "A drawn face" : "Its initial"} checked={picture} disabled={busy} onChange={setPicture} />
					</div>
				)}
			</div>
			{othersOpen && (
				<OtherAgentsPicker
					rows={others}
					chosen={agent?.id}
					first={first}
					onPick={(id) => {
						choose(id);
						setOthersOpen(false);
						othersKey.current?.focus({ preventScroll: true });
					}}
					onClose={() => {
						setOthersOpen(false);
						othersKey.current?.focus({ preventScroll: true });
					}}
				/>
			)}
			{refusal !== null ? <Refusal message={refusal} /> : said}
			{onBack !== undefined ? (
				<Nav flush onBack={onBack}>
					{createKey}
				</Nav>
			) : (
				<StickyFoot>{createKey}</StickyFoot>
			)}
		</form>
	);
}

/**
 * The plus's Create, at the column's end, held at the foot of the pane
 * while the form runs on under it (More open, a short window), so it is
 * never scrolled out of reach. A hairline shows only while something is
 * under it; a mark after it says whether the form's end is in view.
 */
function StickyFoot({ children }: { children: ReactNode }) {
	const end = useRef<HTMLSpanElement>(null);
	const [under, setUnder] = useState(false);
	useEffect(() => {
		const mark = end.current;
		if (mark === null || typeof IntersectionObserver === "undefined") return;
		const watch = new IntersectionObserver(([entry]) => setUnder(entry !== undefined && !entry.isIntersecting));
		watch.observe(mark);
		return () => watch.disconnect();
	}, []);
	return (
		<>
			<div className="wz-nav wz-foot" data-flush="" data-end="" data-under={under || undefined}>
				{children}
			</div>
			<span ref={end} className="wz-foot-end" aria-hidden="true" />
		</>
	);
}

/** Where a teammate's work is kept, and who holds it there, in a sentence for the label's tooltip. */
function folderAbout(hotline: boolean, machine: boolean, agent: string): string {
	if (!hotline) return `Where it keeps its work. ${agent} runs with its own permissions, so what it can touch is set there.`;
	return machine
		? "Where it keeps its work. Whole machine reaches the rest too."
		: "Where it keeps its work. It only touches files here and in the folders below, unless you give it the whole machine.";
}

/**
 * Makes a teammate from `draft`, as every way of making one does: created,
 * opened at once and started, and its face drawn when `picture`. Throws the
 * desk's refusal of the create.
 */
async function createTeammate(draft: PersonaDraft, picture: boolean, onCreated: (personaId: string) => void): Promise<void> {
	const persona = await wire.command("persona.create", { draft });
	// Opened as soon as it exists, not once it has started: a start
	// takes seconds, and the roster already shows the teammate, so
	// waiting left the window on no one. A start that fails says so in
	// the conversation, as an error notice and a session to retry.
	onCreated(persona.id);
	void wire.command("session.start", { personaId: persona.id }).catch((error: Error) => console.warn("session.start", error.message));
	// The face the desk draws at once from the draft's face seed (else its
	// id), the one the form showed; a refusal leaves the initial in place.
	if (picture) {
		void wire.command("avatar.generate", { personaId: persona.id }).catch((error: Error) => console.warn("avatar.generate", error.message));
	}
}

export function Nav({ onBack, flush = false, children }: { onBack(): void; flush?: boolean; children?: ReactNode }) {
	return (
		<div className="wz-nav" data-flush={flush || undefined}>
			<button type="button" className="control btn-quiet" onClick={onBack}>
				Back
			</button>
			{children}
		</div>
	);
}

/** The desk's agents, Hotline Agent standing before the list is read, as on the Agent page. */
export function useWizardAgents(models: ConfigChoice[], signedHere: SignedHere) {
	const { agents, listed, loaded } = useDeskAgents(models);
	const all: Agent[] = agents.some((agent) => agent.id === HOTLINE) ? agents : [{ id: HOTLINE, name: "Hotline Agent", models }, ...agents];
	// No teammate is in use here and nothing is switching.
	const { first, others } = agentPage(all, "", null, signedHere);
	return { first, others, listed, loaded };
}

/** Whether a teammate could be made on it now: ready, or signed in on its row just now. */
export function isReady(row: AgentRow): boolean {
	return row.state.kind === "ready" || row.state.kind === "signed-in";
}

/** Whether this desk can start it at all, signed in or not: not missing, and not broken past a sign-in. */
function startable(row: AgentRow): boolean {
	const { state } = row;
	return state.kind !== "missing" && (state.kind !== "failed" || state.key === "sign-in");
}

/** The model a teammate on Hotline Agent runs: the room's default, else the first. */
export function useHotlineModel(models: ConfigChoice[]): ConfigChoice | null {
	const { defaultModelId, lastModelId } = useRoomSettings();
	const id = hotlineModel(undefined, defaultModelId, lastModelId, models);
	return models.find((one) => one.id === id) ?? null;
}

/**
 * One agent as the Agent page draws it, with its one key: sign in where it
 * stands, set up (the docs), or connect an account for Hotline Agent.
 */
export function WizardRow({
	row,
	lead,
	model,
	providers,
	signedHere,
	onSignedIn,
	onConnect,
}: {
	row: AgentRow;
	/** Nothing is ready: Hotline Agent's Connect is the way forward, in the accent. */
	lead: boolean;
	model: ConfigChoice | null;
	providers: Provider[];
	signedHere: SignedHere;
	onSignedIn(backendId: string, withKey: boolean): void;
	onConnect(): void;
}) {
	const { state } = row;
	const mark = (
		<span className="menu-row-icon">
			<WizardMark row={row} />
		</span>
	);
	const title = <span className="menu-row-title">{row.name}</span>;
	const under = (text: string, tone?: "moving") => (
		<span className="menu-row-under" data-tone={tone}>
			{text}
		</span>
	);
	const still = (line: ReactNode, end: ReactNode, ready = false) => (
		<div className="menu-row agent-row" data-plain="" data-ready={ready || undefined} data-checking={state.kind === "checking" || undefined}>
			{mark}
			<span className="menu-row-words">
				{title}
				{line}
			</span>
			{end}
		</div>
	);
	const here = signedHere.get(row.id);
	const landed = (withKey: boolean) => onSignedIn(row.id, withKey);
	switch (state.kind) {
		case "ready":
		case "signed-in":
		case "in-use":
		case "starting": {
			// Signed in on its row: it says so in place, ticked, its key gone.
			if (here !== undefined)
				return still(
					under(here ? "Signed in with API key" : "Signed in", "moving"),
					<span className="agent-check" role="img" aria-label="Signed in">
						<CheckIcon />
					</span>,
					true,
				);
			const line = row.id === HOTLINE ? hotlineLine(row, model) : null;
			// Ready rows end in the word and a tick: done, nothing to press. Hotline Agent is connected; the person's own were found here.
			return still(line !== null ? under(line) : null, <ReadyMark word={row.id === HOTLINE ? "Connected" : "Detected"} />, true);
		}
		case "checking":
			return still(under("Checking"), null);
		case "sign-in":
			return <SignInRow backendId={row.id} name={row.name} mark={mark} title={title} idle={under("Signed out")} onLanded={landed} />;
		case "missing":
			return still(under(state.reason), <NeedKey which="set-up" onPress={() => void openLink(SETUP_DOCS).catch(() => {})} />);
		case "no-account":
			return still(under(connectLine(providers)), <NeedKey which="connect" lead={lead} onPress={onConnect} />);
		case "failed":
			if (state.key === "sign-in") return <SignInRow backendId={row.id} name={row.name} mark={mark} title={title} idle={under(state.words)} onLanded={landed} />;
			return still(under(state.words), null);
	}
}

/**
 * The end of a ready row: the word in the quiet line's ink, then the tick,
 * so a tick never stands alone to be guessed at. Said once to a screen
 * reader, by the tick.
 */
export function ReadyMark({ word }: { word: "Detected" | "Connected" }) {
	return (
		<span className="wz-ready">
			<span className="wz-ready-word" aria-hidden="true">
				{word}
			</span>
			<span className="agent-check" role="img" aria-label={word}>
				<CheckIcon />
			</span>
		</span>
	);
}

/** An agent's mark, or for one with none of its own, its initial, so a list of names keeps one edge. */
export function WizardMark({ row }: { row: Agent }) {
	if (row.id === HOTLINE || harnessMark(row.id) !== null) return <AgentMark id={row.id} />;
	return (
		<span className="agent-mark wz-initial" aria-hidden="true">
			{row.name.charAt(0).toUpperCase()}
		</span>
	);
}

/** Hotline Agent ready: the model a teammate on it runs, and who serves it ("GPT-5.5 · ChatGPT"). */
export function hotlineLine(row: AgentRow, model: ConfigChoice | null): string | null {
	const runs = model ?? modelFor(row, null);
	if (runs === null) return null;
	return runs.group !== undefined ? `${runs.name} · ${runs.group}` : runs.name;
}

/** Hotline Agent with no account: what Connect connects, from the desk's own list. */
function connectLine(providers: Provider[]): string {
	const names = signInServices(providers).map((one) => one.name);
	if (names.length === 0) return "No account connected";
	return names.length > 2 ? `${names.slice(0, 2).join(", ")}, and more` : names.join(", ");
}

function DiceGlyph() {
	return (
		<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth={1.5} strokeLinejoin="round" aria-hidden="true">
			<rect x="2.25" y="2.25" width="11.5" height="11.5" rx="2.5" />
			<circle cx="5.5" cy="5.5" r="0.9" fill="currentColor" stroke="none" />
			<circle cx="10.5" cy="5.5" r="0.9" fill="currentColor" stroke="none" />
			<circle cx="8" cy="8" r="0.9" fill="currentColor" stroke="none" />
			<circle cx="5.5" cy="10.5" r="0.9" fill="currentColor" stroke="none" />
			<circle cx="10.5" cy="10.5" r="0.9" fill="currentColor" stroke="none" />
		</svg>
	);
}
