import { visibleWords } from "./deskWords";
import { useCallback, useEffect, useRef, useState } from "react";
import { allDesks, LOCAL_DESK, useDesks, wireFor } from "../desks";
import { memberKind, useSpaceMembers } from "../spaces";
import type { DeskAccess, DeskMode, DeskOperation, DeskOutcome } from "../generated/contract";
import { Picker } from "../ui/Menu";
import { clockTime, computerWord, ComputerWord, shortDate } from "./settings/format";
import { Group } from "./settings/Group";
import { Footnote, Row, TextKey, Value } from "./settings/Rows";

const verbs: Record<string, string> = { shell: "Ran a command", read: "Read a file", ls: "Listed files", grep: "Searched files", glob: "Found files", write: "Wrote a file", edit: "Edited a file" };
const asks: Record<string, string> = { read: "Read", ls: "List", grep: "Search", glob: "Find in", write: "Write", edit: "Edit" };
const states: Record<string, string> = { done: "Completed", denied: "Not allowed", failed: "Failed", cancelled: "Stopped", uncertain: "Check the result" };

/** The three answers, in the order the picker lists them. */
const MODES: { id: DeskMode; name: string }[] = [
	{ id: "always", name: "Always allow" },
	{ id: "ask", name: "Ask every time" },
	{ id: "never", name: "Never allow" },
];

function local() {
	if (!allDesks().some((desk) => desk.id === LOCAL_DESK)) throw new Error("Open this computer’s desk to manage access.");
	return wireFor(LOCAL_DESK);
}

/**
 * Settings › Devices, under the desks: whether teammates on other desks may
 * work on this computer. Only a desktop in a Space with another desk has
 * anyone who could ask.
 */
export function WorkHere() {
	const list = useSpaceMembers();
	const self = list?.desks.find((desk) => desk.self);
	if (!list || !self || memberKind(list, self) !== "desktop" || list.desks.length < 2) return null;
	return <ComputerAccess key={`access-${list.space.id}`} space={list.space.name} standing={[list.space.id, list.comms, ...list.desks.map((d) => `${d.key}-${d.state}`)].join(",")} />;
}

/**
 * Where an operation ran, after its desk in the row's tag: the teammate's
 * own folder here (its Whole machine off), or anywhere here. The same fact
 * the card said.
 */
function where(event: DeskOutcome): string {
	return `${visibleWords(event.deskName)} · ${event.reach === "workspace" ? "its own folder" : "anywhere"}`;
}

/**
 * One thing a teammate did here: who and from which desk, and where, then what ran on
 * one line in mono (a command after `$`, a file action's path after its
 * verb), with how it ended and when at the right. A line that may be cut
 * has Show, which opens the whole text and its directory in place. A
 * row whose text is gone keeps its action's words.
 */
function Outcome({ event }: { event: DeskOutcome }) {
	const [open, setOpen] = useState(false);
	const ended = `${states[event.state] ?? event.state} · ${shortDate(event.at)} · ${clockTime(event.at)}`;
	const tone = event.state === "uncertain" ? "warn" : undefined;
	if (event.text == null) {
		return <Row kid title={`${visibleWords(event.name)} · ${verbs[event.action] ?? event.action}`} tag={where(event)} detail={ended} tone={tone} />;
	}
	const text = visibleWords(event.text);
	const mark = event.action === "shell" ? "$" : (asks[event.action] ?? event.action);
	const long = text.length > 56 || text.includes("\n") || event.directory != null;
	return (
		<>
			<Row kid title={visibleWords(event.name)} tag={where(event)} tone={tone}
				detail={<span className="set-mono">{`${mark} ${text.split("\n")[0]}`}</span>} tip={text}>
				<Value tone={tone === "warn" ? "warn" : "quiet"}>{ended}</Value>
				{long && <TextKey expanded={open} label={`${open ? "Hide" : "Show"} what ${visibleWords(event.name)} ran`} onClick={() => setOpen(!open)}>{open ? "Hide" : "Show"}</TextKey>}
			</Row>
			{open && (
				<div className="set-ran">
					{event.directory != null && event.reach !== "workspace" && <p className="ask-in">in <span className="selectable">{visibleWords(event.directory)}</span></p>}
					<p className="ask-command"><span className="ask-prompt" aria-hidden="true">{mark}</span><span className="selectable">{text}</span></p>
				</div>
			)}
		</>
	);
}

/**
 * One row and one picker: Always allow, Ask every time or Never allow, for
 * every teammate on every other desk of the Space, and what they did
 * under it. The line under the title says what the choice lets happen,
 * and says it plainly while it is Always allow. This computer's own window
 * reads and changes it: a remote desk open in the same window never
 * supplies the setting or takes the change.
 */
export function ComputerAccess({ standing, space }: { standing: string; space: string }) {
	const [data, setData] = useState<DeskAccess | null>(null);
	const [busy, setBusy] = useState(false);
	const [problem, setProblem] = useState("");
	const [history, setHistory] = useState(false);
	const ticket = useRef(0);
	const refresh = useCallback(async () => {
		const current = ++ticket.current;
		try {
			const next = await local().command("desks.access", {});
			if (current === ticket.current) {
				setData(next);
				setProblem("");
			}
		} catch (err) {
			if (current === ticket.current) setProblem(String(err));
		}
	}, []);
	useEffect(() => {
		if (!standing) return;
		void refresh();
		return () => { ticket.current++; };
	}, [refresh, standing]);
	const choose = async (mode: DeskMode) => {
		if (busy) return;
		setBusy(true);
		try {
			await local().command("desks.work", { mode });
			await refresh();
		} catch (err) {
			setProblem(String(err));
		} finally {
			setBusy(false);
		}
	};
	if (!data && !problem) return null;
	return (
		<Group title={ComputerWord()} action={problem ? <TextKey disabled={busy} onClick={() => void refresh()}>Refresh</TextKey> : undefined}>
			{problem && <Footnote tone="danger">{problem}</Footnote>}
			{data && (
				<Row title="Teammates on other desks can work here" whole={data.mode === "always"}
					detail={data.mode === "always" ? `Any teammate in ${visibleWords(space)} can open files and run commands here without asking.` : `Open files, edit them and run commands on ${computerWord()}.`}>
					<Picker updown value={data.mode} choices={MODES} placeholder="Ask every time" label="Teammates on other desks can work here" disabled={busy}
						onChange={(id) => void choose(id as DeskMode)} />
				</Row>
			)}
			{data && (
				<Row title="Recent activity">
					<TextKey expanded={history} onClick={() => { if (!history) void refresh(); setHistory(!history); }}>{history ? "Hide" : "Show"}</TextKey>
				</Row>
			)}
			{data && history && (data.recent.length ? data.recent.map((event) => <Outcome key={event.id} event={event} />) : <Footnote>No activity yet.</Footnote>)}
		</Group>
	);
}

/** One operation running here for a teammate on another desk, with Stop. */
function Running({ item }: { item: DeskOperation }) {
	const [busy, setBusy] = useState(false);
	const [problem, setProblem] = useState("");
	const stop = async () => {
		if (busy) return;
		setBusy(true);
		try {
			await local().command("desks.stop", { operation: item.id });
		} catch (err) {
			setProblem(String(err));
		} finally {
			setBusy(false);
		}
	};
	return (
		<section className="access-question" aria-label={`${visibleWords(item.name)} on this computer`}>
			<div className="access-byline"><strong>{visibleWords(item.name)}</strong> · {visibleWords(item.deskName)}<span>In progress</span></div>
			<div className="access-request selectable">
				{item.action === "shell" ? <p>Run a command</p> : <p>{asks[item.action] ?? item.action} <bdi>{visibleWords(item.path || ".")}</bdi></p>}
				{item.detail && <pre>{visibleWords(item.detail)}</pre>}
			</div>
			{problem && <p role="alert">{problem}</p>}
			<div className="set-form-foot">
				<TextKey danger disabled={busy} onClick={() => void stop()}>Stop</TextKey>
			</div>
		</section>
	);
}

/** Shown even while another desk is open. No polling or network discovery. */
export function ComputerActivity() {
	const present = useDesks().some((desk) => desk.id === LOCAL_DESK);
	const [active, setActive] = useState<DeskOperation[]>([]);
	useEffect(() => {
		if (!present) return;
		const wire = local();
		const off = wire.onConnection((state) => { if (state !== "open") setActive([]); });
		const close = wire.subscribe<DeskOperation>({ view: "computerAccess" }, {
			snapshot: setActive, event: () => {}, refused: () => setActive([]),
		});
		return () => { close(); off(); };
	}, [present]);
	if (!present || active.length === 0) return null;
	return <aside className="access-stack" aria-label="On this computer" aria-live="polite">
		{active.map((item) => <Running key={item.id} item={item} />)}
	</aside>;
}
