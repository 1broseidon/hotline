import { WorkConsent } from "./WorkConsent";
import { visibleWords } from "./deskWords";
import { useCallback, useEffect, useRef, useState } from "react";
import { allDesks, LOCAL_DESK, useActiveDesk, useDesks, wireFor } from "../desks";
import type { DeskAllowance, DeskAnswered, DeskMode, DeskOperation, DeskOutcome, DeskWork } from "../generated/contract";
import type { Connection, Wire } from "../wire";
import { clockTime, shortDate } from "./settings/format";
import { ReadSheet, SheetEntry } from "./settings/ReadSheet";
import { EmptyRow, Footnote, OpenRow, Row, RowText, TextKey, Value } from "./settings/Rows";

const verbs: Record<string, string> = { shell: "Ran a command", read: "Read a file", ls: "Listed files", grep: "Searched files", glob: "Found files", write: "Wrote a file", edit: "Edited a file" };
const asks: Record<string, string> = { read: "Read", ls: "List", grep: "Search", glob: "Find in", write: "Write", edit: "Edit" };
const states: Record<string, string> = { done: "Completed", denied: "Not allowed", failed: "Failed", cancelled: "Stopped", uncertain: "Check the result" };

/** The three answers, in the order the picker lists them. */
const MODES: { id: DeskMode; name: string }[] = [
	{ id: "always", name: "Always allow" },
	{ id: "ask", name: "Ask every time" },
	{ id: "never", name: "Never allow" },
];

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

/** Until when one teammate may work on a desk with no card, how far, and who said so. */
function allowedWords(one: DeskAllowance): string {
	const day = new Date(one.until).toDateString() === new Date().toDateString() ? "" : `${shortDate(one.until)}, `;
	return `Allowed ${one.reach === "workspace" ? "in its own folder" : "anywhere"} until ${day}${clockTime(one.until)} by ${visibleWords(one.by)}`;
}

/** Who last chose a desk's setting and when, as the desk recorded it, in a sentence; nothing until someone has. */
function changedWords(setting: DeskWork | null): string | undefined {
	return setting?.by != null && setting.at != null ? `${modeName(setting.mode)} since ${shortDate(setting.at)}, ${clockTime(setting.at)}, set by ${visibleWords(setting.by)}.` : undefined;
}

/**
 * What a desk's closed row says in place of its quiet line while something
 * there needs the person: a few words, in the tone the whole sentence has
 * inside the row.
 */
export type DeskNote = { words: string; tone: "warn" | "danger" };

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

/** The three answers to who can work on a desk, each with what it lets happen. */
const WORK_CHOICES: readonly { id: DeskMode; name: string; says: string }[] = [
	{ id: "ask", name: "Ask me", says: "You get an approval card before a teammate opens files, edits them or runs a command." },
	{ id: "always", name: "Allow automatically", says: "Teammates can work here without asking." },
	{ id: "never", name: "Don’t allow", says: "Teammates on other desks can’t work here." },
];

/**
 * Settings › Devices, under a desk of the Space: whether teammates on other
 * desks may work on that desk. Three radio rows (Ask me, Allow
 * automatically, Don’t allow), each with what it lets happen under its
 * name, read from and changed on the desk itself over
 * this window's seat there, which is the person's own: its own window for
 * this computer, an owner's seat for any other desk of the Space. The desk
 * keeps and enforces its own setting; this row only asks it. The line
 * under the title names the desk and says what the choice lets happen,
 * plainly while it is Always allow. A desk this window cannot ask now
 * shows the last setting it said, read only, and one sentence why.
 */
export function DeskWorkRow({ deskId, on, name, kind, state, open = true, onNote }: {
	deskId: string;
	/** The desk as this window opens it, or null when it cannot. */
	on: string | null;
	/** The desk as the row above names it, or this computer's own word. */
	name: string;
	kind: "desktop" | "server" | undefined;

	/** The desk's standing in the Space, as its row says it. */
	state: "inSpace" | "offline" | "needsUpdate";
	/** Shown; closed, the row draws nothing and says only what needs the person, through `onNote`. */
	open?: boolean;
	onNote?: ((note: DeskNote | null) => void) | undefined;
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
	/* A card answered from any window or phone may give a teammate time here, and time runs out. */
	useEffect(() => {
		if (!live || on === null || !open) return;
		return wireFor(on).subscribe<DeskAnswered>({ view: "deskAnswers" }, { snapshot: () => void read(), event: () => {}, refused: () => {} });
	}, [live, on, open, read]);
	const nextEnd = data?.allowed?.[0]?.until;
	useEffect(() => {
		if (nextEnd === undefined || !live) return;
		const timer = setTimeout(() => void read(), Math.max(0, nextEnd - Date.now()) + 1000);
		return () => clearTimeout(timer);
	}, [nextEnd, live, read]);
	const choose = (mode: DeskMode) => change({ mode });
	const change = async (params: { mode: DeskMode } | { end: string }) => {
		setConfirming(false);
		if (busy || on === null || !live || !wireFor(on).can(DESK_WORK)) return;
		setBusy(true);
		try {
			const current = ++ticket.current;
			const next = await wireFor(on).command("desks.work", params);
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
	// Read only: what it said last, and why it cannot be asked now.
	const old = !(live && data) && (state === "needsUpdate" || reach.state === "outdated" || (reach.state === "open" && !reach.can));
	const note: DeskNote | null = problem
		? { words: data ? "Couldn't change who can work here" : "Couldn't read who can work here", tone: "danger" }
		: old
			? { words: "Needs a Hotline update", tone: "warn" }
			: null;
	const said = useRef(onNote);
	said.current = onNote;
	const noteWords = note?.words ?? "";
	const noteTone = note?.tone ?? "warn";
	useEffect(() => {
		said.current?.(noteWords === "" ? null : { words: noteWords, tone: noteTone });
	}, [noteWords, noteTone]);
	useEffect(() => {
		if (!open) setConfirming(false);
	}, [open]);
	if (!open) return null;
	if (live && data) {
		if (confirming && data.scope) {
			return <WorkConsent desk={name} scope={data.scope} cancel={() => setConfirming(false)} confirm={() => void choose("always")} />;
		}
		const pick = (id: DeskMode) => {
			if (id === data.mode) return;
			if (id !== "always") void choose(id);
			else if (data.scope) setConfirming(true);
			else setProblem("Update this desk before allowing automatic access.");
		};
		return (
			<div role="radiogroup" aria-label={`${title}: ${name}`} className="contents">
				{WORK_CHOICES.map((one) => (
					<label key={one.id} className="set-row set-choice set-radio-row" data-disabled={busy || undefined}>
						<input type="radio" className="radio" name={`desk-work-${deskId}`} checked={data.mode === one.id} disabled={busy} onChange={() => pick(one.id)} />
						<RowText title={one.name} detail={one.says} whole />
					</label>
				))}
				{data.allowed?.map((one) => (
					<Row key={one.id} title={`${visibleWords(one.name)} on ${visibleWords(one.deskName)}`} detail={allowedWords(one)}>
						<TextKey disabled={busy} label={`End ${visibleWords(one.name)}’s time on ${name}`} onClick={() => void change({ end: one.id })}>End</TextKey>
					</Row>
				))}
				{problem && <Footnote tone="danger">{problem}</Footnote>}
			</div>
		);
	}
	if (live && !problem) return null;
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
 * A desk's Recent activity, in its opened row on Settings › Devices: who
 * last chose its setting and when, and Show, which opens the list in a
 * sheet.
 */
export function DeskActivityRow({ on, name }: { on: string; name: string }) {
	const [setting, setSetting] = useState<DeskWork | null>(null);
	const [open, setOpen] = useState(false);
	useEffect(() => {
		const wire = wireFor(on);
		let epoch = 0;
		const stop = wire.onConnection((state) => {
			const connection = ++epoch;
			setSetting(null);
			if (state !== "open" || !wire.can(DESK_WORK)) return;
			void wire.command("desks.work", {}).then((next) => {
				if (connection === epoch) setSetting(next);
			}, () => {});
		});
		return () => { epoch++; stop(); };
	}, [on]);
	const changed = changedWords(setting);
	return (
		<>
			<OpenRow title="Recent activity" detail={changed ?? `What teammates on other desks did on ${name}.`} label={`Show recent activity on ${name}`} onOpen={() => setOpen(true)} />
			{open && <DeskActivitySheet on={on} name={name} changed={changed} onClose={() => setOpen(false)} />}
		</>
	);
}

/**
 * A desk's Recent activity, in a sheet over the window: what teammates on
 * other desks did there, newest first, a page of twenty at a time, read
 * from the desk itself over this window's seat there.
 */
export function DeskActivitySheet({ on, name, changed, onClose }: { on: string; name: string; changed?: string | undefined; onClose(): void }) {
	const [rows, setRows] = useState<DeskOutcome[] | null>(null);
	const [more, setMore] = useState(false);
	const [busy, setBusy] = useState(false);
	const [problem, setProblem] = useState("");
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
			++epoch.current;
			setRows(null);
			setProblem("");
			setMore(false);
			setBusy(false);
			if (state !== "open" || !wire.can(DESK_WORK)) return;
			void load(undefined);
		});
		return () => { epoch.current++; stop(); };
	}, [load, on]);
	return (
		<ReadSheet label="Recent activity" lead={`on ${visibleWords(name)}`} onClose={onClose}>
			{changed !== undefined && <p className="set-read-lead">{changed}</p>}
			{rows?.map((event) => <Outcome key={event.id} event={event} />)}
			{rows !== null && rows.length === 0 && !problem && <EmptyRow>Nothing yet.</EmptyRow>}
			{rows === null && !problem && <EmptyRow>Reading…</EmptyRow>}
			{more && (
				<Row title="Earlier activity">
					<TextKey disabled={busy} onClick={() => void load(rows?.at(-1))}>Show</TextKey>
				</Row>
			)}
			{problem && <Footnote tone="danger">{problem}</Footnote>}
		</ReadSheet>
	);
}

/**
 * Who did it and where, on an entry's first line: the teammate, the desk it
 * came from, and its own folder here (its Whole machine off) or anywhere
 * here. The same fact the card said.
 */
function where(event: DeskOutcome): string {
	return `${visibleWords(event.name)} · ${visibleWords(event.deskName)} · ${event.reach === "workspace" ? "its own folder" : "anywhere"}`;
}

/** How it ended, in a tone only where it did not go as asked. */
const TONES: Record<string, "warn" | "danger"> = { denied: "warn", failed: "danger", uncertain: "warn" };

/**
 * One thing a teammate did here: who, from which desk and where, then what
 * ran in mono (a command after `$`, a file action's path after its verb),
 * with how it ended and when at the right. A line that may be cut opens the
 * whole text and its directory in place. An entry whose text is gone keeps
 * its action's words.
 */
function Outcome({ event }: { event: DeskOutcome }) {
	// Today says its time alone.
	const today = new Date(event.at).toDateString() === new Date().toDateString();
	const when = `${today ? "" : `${shortDate(event.at)}, `}${clockTime(event.at)}`;
	const state = states[event.state] ?? event.state;
	const tone = TONES[event.state];
	if (event.text == null) {
		return <SheetEntry first={where(event)} second={verbs[event.action] ?? event.action} state={state} tone={tone} when={when} />;
	}
	const text = visibleWords(event.text);
	const mark = event.action === "shell" ? "$" : (asks[event.action] ?? event.action);
	const long = text.length > 56 || text.includes("\n") || event.directory != null;
	return (
		<SheetEntry first={where(event)} second={`${mark} ${text.split("\n")[0]}`} tip={text} state={state} tone={tone} when={when}
			label={long ? `What ${visibleWords(event.name)} ran: ${mark} ${text.split("\n")[0]}` : undefined}
			more={long ? (
				<>
					{event.directory != null && event.reach !== "workspace" && <p className="ask-in">in <span className="selectable">{visibleWords(event.directory)}</span></p>}
					<p className="ask-command"><span className="ask-prompt" aria-hidden="true">{mark}</span><span className="selectable">{text}</span></p>
				</>
			) : undefined} />
	);
}

/** One operation running on a desk for a teammate on another desk, with Stop. */
function Running({ item, wire, whereLabel }: { item: DeskOperation; wire: Wire; whereLabel: string }) {
	const [busy, setBusy] = useState(false);
	const [problem, setProblem] = useState("");
	const stop = async () => {
		if (busy) return;
		setBusy(true);
		try {
			await wire.command("desks.stop", { operation: item.id });
		} catch (err) {
			setProblem(String(err));
		} finally {
			setBusy(false);
		}
	};
	return (
		<section className="access-question" aria-label={`${visibleWords(item.name)} on ${visibleWords(whereLabel)}`}>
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

function useDeskOperations(targets: readonly { id: string; remote: boolean }[]): Record<string, DeskOperation[]> {
	const key = targets.map((t) => `${t.id}:${t.remote ? "r" : "l"}`).join("\n");
	const [active, setActive] = useState<Record<string, DeskOperation[]>>({});
	useEffect(() => {
		const watched = key === "" ? [] : key.split("\n").map((entry) => {
			const at = entry.lastIndexOf(":");
			return { id: entry.slice(0, at), remote: entry.slice(at + 1) === "r" };
		}).filter((t) => allDesks().some((desk) => desk.id === t.id));
		const stops: (() => void)[] = [];
		for (const target of watched) {
			const wire = wireFor(target.id);
			let close: (() => void) | undefined;
			const setList = (items: DeskOperation[]) => setActive((prev) => ({ ...prev, [target.id]: items }));
			const drop = () => {
				close?.();
				close = undefined;
				setList([]);
			};
			const watch = () => {
				if (target.remote && !wire.can(DESK_WORK)) {
					drop();
					return;
				}
				if (close) return;
				close = wire.subscribe<DeskOperation>({ view: "computerAccess" }, {
					snapshot: (items) => setList(Array.isArray(items) ? items : []),
					event: () => {},
					refused: () => setList([]),
				});
			};
			const off = wire.onConnection((state) => {
				if (state === "open") watch();
				else drop();
			});
			if (!target.remote || wire.can(DESK_WORK)) watch();
			stops.push(() => {
				off();
				drop();
			});
		}
		return () => {
			for (const stop of stops) stop();
		};
	}, [key]);
	return active;
}

/**
 * Live remote-work operations running on one desk (`on`), inside its opened
 * row in Settings › Space, each with a Stop button. Works on remote
 * servers as well when this seat holds `deskWork` (E9).
 */
export function DeskActiveOps({ on, name }: { on: string; name: string }) {
	const ops = useDeskOperations([{ id: on, remote: on !== LOCAL_DESK }])[on] ?? [];
	const [stopping, setStopping] = useState<string | null>(null);
	const [problem, setProblem] = useState("");
	if (ops.length === 0 && !problem) return null;
	const stop = async (id: string) => {
		if (stopping !== null) return;
		setStopping(id);
		setProblem("");
		try {
			await wireFor(on).command("desks.stop", { operation: id });
		} catch (err) {
			setProblem(err instanceof Error ? err.message : String(err));
		} finally {
			setStopping(null);
		}
	};
	return <>
		{ops.map((item) => {
			const action = item.action === "shell" ? "Running a command" : `${asks[item.action] ?? item.action} ${visibleWords(item.path || ".")}`;
			return (
				<Row kid key={item.id} title={`${visibleWords(item.name)} · ${visibleWords(item.deskName)}`} detail={action} tone="warn">
					<TextKey danger disabled={stopping === item.id} label={`Stop ${visibleWords(item.name)} on ${visibleWords(name)}`} onClick={() => void stop(item.id)}>Stop</TextKey>
				</Row>
			);
		})}
		{problem && <Footnote tone="danger">{problem}</Footnote>}
	</>;
}

/** Active remote-work operations on this computer (always) and on the selected desk. */
export function ComputerActivity() {
	const desks = useDesks();
	const activeDesk = useActiveDesk();
	const hasLocal = desks.some((desk) => desk.id === LOCAL_DESK);
	const remoteId = activeDesk && activeDesk.id !== LOCAL_DESK && activeDesk.kind === "remote" ? activeDesk.id : null;
	const active = useDeskOperations([
		...(hasLocal ? [{ id: LOCAL_DESK, remote: false }] : []),
		...(remoteId !== null ? [{ id: remoteId, remote: true }] : []),
	]);
	const entries = [
		...(hasLocal ? (active[LOCAL_DESK] ?? []).map((item) => ({ deskId: LOCAL_DESK, whereLabel: "this computer", item })) : []),
		...(remoteId !== null ? (active[remoteId] ?? []).map((item) => ({ deskId: remoteId, whereLabel: activeDesk?.name ?? remoteId, item })) : []),
	];
	if (entries.length === 0) return null;
	return <aside className="access-stack" aria-label="On this computer" aria-live="polite">
		{entries.map(({ deskId, whereLabel, item }) => <Running key={`${deskId}:${item.id}`} item={item} wire={wireFor(deskId)} whereLabel={whereLabel} />)}
	</aside>;
}
