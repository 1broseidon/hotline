import { visibleWords } from "./deskWords";
import { useCallback, useEffect, useRef, useState } from "react";
import { allDesks, LOCAL_DESK, useDesks, wireFor } from "../desks";
import { memberKind, useSpaceMembers } from "../spaces";
import type { DeskAccess, DeskOperation, DeskOutcome } from "../generated/contract";
import { clockTime, computerWord, ComputerWord, shortDate } from "./settings/format";
import { Group } from "./settings/Group";
import { Footnote, PrimaryButton, Row, SwitchRow, TextKey } from "./settings/Rows";

const verbs: Record<string, string> = { run: "Ran a command", read: "Read", ls: "Listed files in", search: "Searched", edit: "Edited", preview: "Built a preview of" };
const asks: Record<string, string> = { read: "Read", ls: "List files in", search: "Search", edit: "Edit", preview: "Build and share a preview of" };
const states: Record<string, string> = { done: "Completed", denied: "Not allowed", failed: "Failed", cancelled: "Stopped", uncertain: "Check the result" };

function local() {
	if (!allDesks().some((desk) => desk.id === LOCAL_DESK)) throw new Error("Open this computer’s desk to manage access.");
	return wireFor(LOCAL_DESK);
}

const folderName = (path: string) => visibleWords(path.split(/[\\/]/).at(-1) || path);

/** What a finished operation says of itself: who, what, and where when it was a folder's. */
function outcomeWords(event: DeskOutcome): string {
	const what = verbs[event.action] ?? event.action;
	const where = event.action === "run" ? "" : event.folder ? ` ${folderName(event.folder)}` : " the home folder";
	return `${visibleWords(event.name)} · ${what}${where}`;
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
	return <ComputerAccess key={`access-${list.space.id}`} standing={[list.space.id, list.comms, ...list.desks.map((d) => `${d.key}-${d.state}`)].join(",")} />;
}

/**
 * One switch, then who the person answered Always allow for, then any
 * folder grants saved before the switch, each with Remove. This computer's
 * own window reads and changes them: a remote desk open in the same window
 * never supplies the list or takes the change.
 */
export function ComputerAccess({ standing }: { standing: string }) {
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
	const change = async (save: () => Promise<unknown>) => {
		if (busy) return;
		setBusy(true);
		try {
			await save();
			await refresh();
		} catch (err) {
			setProblem(String(err));
		} finally {
			setBusy(false);
		}
	};
	if (!data && !problem) return null;
	const allowed = data?.allowed ?? false;
	const always = data?.always ?? [];
	const grants = data?.grants ?? [];
	const remove = (id: string) => void change(() => local().command("desks.revoke", { grant: id }));
	const anything = allowed || always.length > 0 || grants.length > 0;
	return (
		<>
			<Group title={ComputerWord()} action={problem ? <TextKey disabled={busy} onClick={() => void refresh()}>Refresh</TextKey> : undefined}>
				{problem && <Footnote tone="danger">{problem}</Footnote>}
				{data && (
					<SwitchRow title="Let teammates on other desks work here"
						detail={`They can run commands and change files on ${computerWord()}, after you allow each one.`}
						checked={allowed} disabled={busy}
						onChange={(on) => void change(() => local().command("desks.work", { allowed: on }))} />
				)}
				{anything && (
					<Row title="Recent activity">
						<TextKey expanded={history} onClick={() => { if (!history) void refresh(); setHistory(!history); }}>{history ? "Hide" : "Show"}</TextKey>
					</Row>
				)}
				{anything && history && (data?.recent.length ? data.recent.map((event) => (
					<Row key={event.id} kid title={outcomeWords(event)} tag={visibleWords(event.deskName)}
						detail={`${shortDate(event.at)} · ${clockTime(event.at)} · ${states[event.state] ?? event.state}`} tone={event.state === "uncertain" ? "warn" : undefined} />
				)) : <Footnote>No activity yet.</Footnote>)}
			</Group>
			{always.length > 0 && (
				<Group title="Always allowed" count={always.length}>
					{always.map((row) => (
						<Row key={row.id} dim={!allowed} title={visibleWords(row.name)} tag={visibleWords(row.deskName)}>
							<TextKey disabled={busy} label={`Remove ${visibleWords(row.name)}`} onClick={() => remove(row.id)}>Remove</TextKey>
						</Row>
					))}
					{!allowed && <Footnote>Not allowed while the switch is off.</Footnote>}
				</Group>
			)}
			{grants.length > 0 && (
				<Group title="Project folders" count={grants.length}>
					{grants.map((grant) => (
						<Row key={grant.id} title={folderName(grant.folder)} tag={`${visibleWords(grant.name)} · ${visibleWords(grant.deskName)}`}
							detail={`${grant.writable ? "Read and edit" : "Read only"}${grant.preview ? " · Previews" : ""} · ${grant.policy === "ask" ? "Asks every time" : "Always allowed"}`}
							tip={visibleWords(grant.folder)}>
							<TextKey disabled={busy} label={`Remove ${folderName(grant.folder)}`} onClick={() => remove(grant.id)}>Remove</TextKey>
						</Row>
					))}
				</Group>
			)}
		</>
	);
}

function Question({ item }: { item: DeskOperation }) {
	const [busy, setBusy] = useState(false);
	const [problem, setProblem] = useState("");
	const decide = async (allow: boolean) => {
		if (busy) return;
		setBusy(true);
		try {
			if (item.pending) await local().command("desks.decide", { operation: item.id, allow });
			else await local().command("desks.stop", { operation: item.id });
		} catch (err) {
			setProblem(String(err));
		} finally {
			setBusy(false);
		}
	};
	return (
		<section className="access-question" aria-label={`${visibleWords(item.name)} on this computer`}>
			<div className="access-byline"><strong>{visibleWords(item.name)}</strong> · {visibleWords(item.deskName)}<span>{item.pending ? "Asking" : "In progress"}</span></div>
			<div className="access-request selectable">
				{item.action === "run" ? <p>Run a command</p> : <p>{asks[item.action] ?? item.action} <bdi>{visibleWords(item.path || ".")}</bdi></p>}
				{item.action !== "run" && <p className="access-folder">{item.folder ? visibleWords(item.folder) : "Home folder"}</p>}
				{item.action === "preview" && <p>A temporary iPhone simulator will show the view. Its screenshot goes to the teammate and your chat.</p>}
				{item.action === "edit" ? (
					<><p>Replace</p><pre>{visibleWords(item.detail)}</pre><p>With</p><pre>{item.replacement ? visibleWords(item.replacement) : "(delete)"}</pre></>
				) : item.detail && <pre>{visibleWords(item.detail)}</pre>}
			</div>
			{problem && <p role="alert">{problem}</p>}
			<div className="set-form-foot">
				<TextKey danger disabled={busy} onClick={() => void decide(false)}>{item.pending ? "Decline" : "Stop"}</TextKey>
				{item.pending && <PrimaryButton disabled={busy} onClick={() => void decide(true)}>Allow once</PrimaryButton>}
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
		{active.map((item) => <Question key={item.id} item={item} />)}
	</aside>;
}
