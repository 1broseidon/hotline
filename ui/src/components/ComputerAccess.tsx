import { WorkConsent } from "./WorkConsent";
import { visibleWords } from "./deskWords";
import { useCallback, useEffect, useRef, useState } from "react";
import { allDesks, LOCAL_DESK, useDesks, wireFor } from "../desks";
import type { DeskMode, DeskOperation, DeskOutcome, DeskWork } from "../generated/contract";
import type { Connection } from "../wire";
import { Picker } from "../ui/Menu";
import { clockTime, shortDate } from "./settings/format";
import { Row, TextKey, Value } from "./settings/Rows";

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
 * What a seat that may read and change a desk's "Teammates on other desks
 * can work here", and read its Recent activity, is granted in its hello
 * (`wire/seat.rs`, `DESK_WORK`): the desk's own window, the person's phone
 * and any desktop of the Space. A desk without it is too old to be changed
 * from another desk.
 */
const DESK_WORK = "deskWork";

const KEPT = "hotline.deskWork:";

/** The setting a desk last said, kept so an offline or too old desk still shows it. */
function lastKnown(deskId: string): DeskMode | null {
	try {
		const kept = localStorage.getItem(KEPT + deskId);
		return kept === "always" || kept === "ask" || kept === "never" ? kept : null;
	} catch {
		return null;
	}
}

function keep(deskId: string, mode: DeskMode): void {
	try {
		localStorage.setItem(KEPT + deskId, mode);
	} catch {
		// Private mode: known for this session.
	}
}

const modeName = (mode: DeskMode) => MODES.find((one) => one.id === mode)?.name ?? mode;

/**
 * The desks in `ids` this window holds a seat on that may read and change
 * their setting and read their Recent activity, kept as each connection
 * opens.
 */
export function useDeskWorkSeats(ids: readonly string[]): ReadonlySet<string> {
	const wanted = [...new Set(ids)].sort().join("\n");
	const [seats, setSeats] = useState<ReadonlySet<string>>(NO_SEATS);
	useEffect(() => {
		const list = wanted === "" ? [] : wanted.split("\n").filter((id) => allDesks().some((desk) => desk.id === id));
		const open = new Set<string>();
		const read = () => {
			const next = list.filter((id) => open.has(id) && wireFor(id).can(DESK_WORK));
			setSeats((known) => (known.size === next.length && next.every((id) => known.has(id)) ? known : new Set(next)));
		};
		const stops = list.map((id) => wireFor(id).onConnection((state) => {
			if (state === "open") open.add(id);
			else open.delete(id);
			read();
		}));
		read();
		return () => {
			for (const stop of stops) stop();
		};
	}, [wanted]);
	return seats;
}

const NO_SEATS: ReadonlySet<string> = new Set();

/** When `wire` is reachable from this window: its connection as it moves, and whether its hello grants `deskWork`. */
function useReach(on: string | null): { state: Connection | "absent"; can: boolean; kind: string | null } {
	const [reach, setReach] = useState<{ state: Connection | "absent"; can: boolean; kind: string | null }>({ state: "absent", can: false, kind: null });
	useEffect(() => {
		if (on === null || !allDesks().some((desk) => desk.id === on)) {
			setReach({ state: "absent", can: false, kind: null });
			return;
		}
		const wire = wireFor(on);
		return wire.onConnection((state) => setReach({ state, can: state === "open" && wire.can(DESK_WORK), kind: wire.deskKind() }));
	}, [on]);
	return reach;
}

/**
 * Settings › Devices, under a desk of the Space: whether teammates on other
 * desks may work on that desk. One row and one picker (Always allow, Ask
 * every time, Never allow), read from and changed on the desk itself over
 * this window's seat there, which is the person's own: its own window for
 * this computer, an owner's seat for any other desk of the Space. The desk
 * keeps and enforces its own setting; this row only asks it. The line
 * under the title names the desk and says what the choice lets happen,
 * plainly while it is Always allow. A desk this window cannot ask now
 * shows the last setting it said, read only, and one sentence why.
 */
export function DeskWorkRow({ deskId, on, name, kind, state }: {
	deskId: string;
	/** The desk as this window opens it, or null when it cannot. */
	on: string | null;
	/** The desk as the row above names it, or this computer's own word. */
	name: string;
	kind: "desktop" | "server" | undefined;

	/** The desk's standing in the Space, as its row says it. */
	state: "inSpace" | "offline" | "needsUpdate";
}) {
	const reach = useReach(on);
	const [data, setData] = useState<DeskWork | null>(null);
	const [known, setKnown] = useState<DeskMode | null>(() => lastKnown(deskId));
	const [busy, setBusy] = useState(false);
	const [problem, setProblem] = useState("");
	const ticket = useRef(0);
	const [confirming, setConfirming] = useState(false);
	const live = on !== null && reach.can && state === "inSpace";
	const read = useCallback(async () => {
		if (on === null) return;
		const current = ++ticket.current;
		try {
			const next = await wireFor(on).command("desks.work", {});
			if (current !== ticket.current) return;
			setData(next);
			setKnown(next.mode);
			keep(deskId, next.mode);
			setProblem("");
		} catch (err) {
			if (current === ticket.current) setProblem(err instanceof Error ? err.message : String(err));
		}
	}, [on, deskId]);
	useEffect(() => {
		if (!live) {
			setConfirming(false);
			setData(null);
			return;
		}
		void read();
		return () => {
			ticket.current++;
		};
	}, [live, read]);
	const choose = async (mode: DeskMode) => {
		setConfirming(false);
		if (busy || on === null || !live || !wireFor(on).can(DESK_WORK)) return;
		setBusy(true);
		try {
			const current = ++ticket.current;
			const next = await wireFor(on).command("desks.work", { mode });
			if (current !== ticket.current) return;
			setData(next);
			setKnown(next.mode);
			setProblem("");
			keep(deskId, next.mode);
		} catch (err) {
			setProblem(err instanceof Error ? err.message : String(err));
		} finally {
			setBusy(false);
		}
	};
	const title = "Teammates on other desks can work here";
	if (live && data) {
		if (confirming && data.scope) {
			return <WorkConsent desk={name} scope={data.scope} cancel={() => setConfirming(false)} confirm={() => void choose("always")} />;
		}
		return (
			<Row kid title={title} whole tone={problem ? "danger" : undefined}
				detail={problem || (data.mode === "always" ? "Teammates on other desks work here without asking." : `Open files, edit them and run commands on ${name}.`)}>
				<Picker updown value={data.mode} choices={MODES} placeholder="Ask every time" label={`${title}: ${name}`} disabled={busy}
					onChange={(id) => {
						if (id !== "always") void choose(id as DeskMode);
						else if (data.scope) setConfirming(true);
						else setProblem("Update this desk before choosing Always allow.");
					}} />
			</Row>
		);
	}
	if (live && !problem) return null;
	// Read only: what it said last, and why it cannot be asked now.
	const old = state === "needsUpdate" || reach.state === "outdated" || (reach.state === "open" && !reach.can);
	const server = kind === "server" || reach.kind === "server";
	const why = problem
		? problem
		: old
			? server
				? "It needs a Hotline update before teammates on other desks can work there."
				: "It needs a Hotline update before it can be changed from here."
			: on === null || reach.state === "absent"
				? "This window cannot open it, so change it on that desk or from your phone."
				: state === "offline" || reach.state === "closed"
					? "It is offline, so it cannot be changed now."
					: "Connecting to it.";
	const shown = known;
	return (
		<Row kid dim title={title} detail={why} tone={old ? "warn" : undefined} whole>
			{shown !== null && <Value tone="quiet">{modeName(shown)}</Value>}
			{problem && live && <TextKey disabled={busy} onClick={() => void read()}>Refresh</TextKey>}
		</Row>
	);
}

/**
 * A desk's Recent activity, opened from its row's menu on Settings ›
 * Devices: what teammates on other desks did there, newest first, a page
 * of twenty at a time, read from the desk itself over this window's seat
 * there.
 */
export function DeskActivityRows({ on, name, onHide }: { on: string; name: string; onHide(): void }) {
	const [rows, setRows] = useState<DeskOutcome[] | null>(null);
	const [more, setMore] = useState(false);
	const [busy, setBusy] = useState(false);
	const [problem, setProblem] = useState("");
	const [setting, setSetting] = useState<DeskWork | null>(null);
	const epoch = useRef(0);
	const load = useCallback(
		async (after: DeskOutcome | undefined) => {
			const connection = epoch.current;
			setBusy(true);
			try {
				const page = await wireFor(on).command("desks.activity", after ? { before: { at: after.at, id: after.id } } : {});
				if (connection !== epoch.current) return;
				setRows((known) => (after ? [...(known ?? []), ...page.rows] : page.rows));
				setMore(page.more);
				setProblem("");
			} catch (err) {
				if (connection === epoch.current) setProblem(err instanceof Error ? err.message : String(err));
			} finally {
				if (connection === epoch.current) setBusy(false);
			}
		},
		[on],
	);
	useEffect(() => {
		const wire = wireFor(on);
		const stop = wire.onConnection((state) => {
			const connection = ++epoch.current;
			setRows(null);
			setSetting(null);
			setProblem("");
			setMore(false);
			setBusy(false);
			if (state !== "open" || !wire.can(DESK_WORK)) return;
			void load(undefined);
			void wire.command("desks.work", {}).then((next) => {
				if (connection === epoch.current) setSetting(next);
			}, () => {});
		});
		return () => { epoch.current++; stop(); };
	}, [load, on]);
	const changed = setting?.by != null && setting.at != null ? `${modeName(setting.mode)} since ${shortDate(setting.at)}, ${clockTime(setting.at)}, set by ${visibleWords(setting.by)}.` : undefined;
	const empty = rows !== null && rows.length === 0 ? `Nothing has run on ${name} for a teammate on another desk.` : undefined;
	return (
		<>
			<Row kid whole title="Recent activity" detail={problem || [changed, empty].filter(Boolean).join(" ") || undefined} tone={problem ? "danger" : undefined}>
				<TextKey expanded label={`Hide recent activity on ${name}`} onClick={onHide}>Hide</TextKey>
			</Row>
			{rows?.map((event) => <Outcome key={event.id} event={event} />)}
			{more && (
				<Row kid title="Earlier activity">
					<TextKey disabled={busy} onClick={() => void load(rows?.at(-1))}>Show</TextKey>
				</Row>
			)}
		</>
	);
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
	// Today says its time alone, so the row keeps room for who ran it under a desk's row on a narrow window.
	const today = new Date(event.at).toDateString() === new Date().toDateString();
	const ended = `${states[event.state] ?? event.state} · ${today ? "" : `${shortDate(event.at)}, `}${clockTime(event.at)}`;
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
