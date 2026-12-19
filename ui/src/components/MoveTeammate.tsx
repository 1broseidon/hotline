import { useEffect, useRef, useState } from "react";
import { allDesks, type Desk, useDesks, wireFor } from "../desks";
import { hasSpaceMembersPush, memberKind, memberSeat, onSpaceMembersPush, type SpaceList, useSpaceDesks, useSpaceMembers } from "../spaces";
import type { HomePlan, HomeStatus, MoveAction, ScheduledJob } from "../generated/contract";
import { calendarWords } from "../jobRuns";
import { durationText } from "../room";
import { clockTime, shortDate } from "./settings/format";
import { Picker } from "../ui/Menu";
import { Scroll } from "../ui/Scroll";
import { Refusal } from "../ui/Refusal";
import { Sheet } from "./SheetParts";
import { useDeskTags } from "./DeskTags";
import { visibleWords } from "./deskWords";
import { Footnote, PrimaryButton, Row, SwitchRow, TextKey } from "./settings/Rows";

export type Picked = { source: string; id: string; name: string; all: string[] };
type Member = SpaceList["desks"][number];

function title(list: SpaceList, desk: Member) {
	const name = visibleWords(desk.name);
	if (!list.desks.some((d) => d !== desk && visibleWords(d.name) === name)) return name;
	const joined = list.records.findLast((r) => r.type === "desk" && r.subject.key === desk.key)?.ts;
	return `${name} (${memberKind(list, desk)}, joined ${joined ? shortDate(joined) : "at an unknown time"}, ${desk.key.slice(-6)})`;
}

function request(id: string, action: MoveAction) {
	const line = wireFor(id);
	if (!line.can("teammateMove")) throw new Error("Update both desks before moving a teammate.");
	return line.command("spaces.move", { action });
}

// Re-resolve after each await. A new pairing can occupy an id before
// React has had a chance to unmount the old move.
function openSeat(list: SpaceList, desk: Member) {
	const desks = allDesks();
	const id = memberSeat(list.desks, desk, desks);
	if (!id || !desks.some((row) => row.id === id && (row.kind === "local" || row.state === "open"))) {
		throw new Error("A desk changed. Review the move again.");
	}
	return id;
}

async function approve(list: SpaceList, desk: Member, plan: HomePlan) {
	const id = openSeat(list, desk);
	const wire = wireFor(id);
	if (!wire.can("teammateMove")) throw new Error("Update both desks before moving a teammate.");
	const view = await wire.command("spaces.computers", {});
	if (wireFor(openSeat(list, desk)) !== wire || view.here !== plan.to.desk || view.root !== plan.root
		|| ![plan.from, plan.to].every((pin) => view.hosts.some((host) => host.id === pin.desk && host.admission === pin.admission))) {
		throw new Error("A desk changed. Review the move again.");
	}
	return request(id, { step: "approve", plan });
}

/** "Dec 17, 9:00 AM": the day and the minute, as Settings writes them. */
const dayTime = (ms: number) => `${shortDate(ms)}, ${clockTime(ms)}`;

const errorWords = (e: unknown) => e instanceof Error ? e.message : String(e);
const pending = (s: HomeStatus) => s.plan?.selection && s.plan.from.desk === s.here && ["preparing", "ready", "committed"].includes(s.phase);

/** Recovery is available even after the last teammate on the source vanished. */
export function PendingMove({ source, list }: { source: string; list: SpaceList }) {
	const [status, setStatus] = useState<HomeStatus>();
	const [error, setError] = useState("");
	const [busy, setBusy] = useState(false);
	const desks = useDesks();
	const origin = list.desks.find((d) => memberSeat(list.desks, d, desks) === source);
	useEffect(() => {
		let current = true;
		if (!origin) return;
		const wire = wireFor(source);
		const check = () => {
			if (!wire.can("teammateMove") || busy) return;
			void wire.command("spaces.move", { action: { step: "status" } }).then((answer) => {
				if (current && answer && typeof answer !== "string" && "phase" in answer) setStatus(answer);
			}, () => {});
		};
		let timer: ReturnType<typeof setInterval> | null = null;
		let stopPush: (() => void) | null = null;
		const stopFallback = () => {
			if (timer !== null) {
				clearInterval(timer);
				timer = null;
			}
		};
		const stopPushWatch = () => {
			stopPush?.();
			stopPush = null;
		};
		const off = wire.onConnection((state) => {
			if (state === "open") {
				check();
				if (hasSpaceMembersPush()) {
					stopFallback();
					if (stopPush === null) stopPush = onSpaceMembersPush(check);
				} else {
					stopPushWatch();
					if (timer === null) timer = setInterval(check, 4000);
				}
			} else if (stopPush === null) {
				if (timer === null) timer = setInterval(check, 4000);
			}
		});
		return () => { current = false; off(); stopPushWatch(); stopFallback(); };
	}, [source, busy, origin]);
	if (!origin || !status || !pending(status) || !status.plan || status.plan.selection?.space !== list.space.id) return null;
	const plan = status.plan;
	const dest = list.desks.find((d) => d.deskId === plan.to.desk && memberSeat(list.desks, d, desks) !== null);
	const committed = status.phase === "committed";
	const run = async () => {
		setBusy(true);
		setError("");
		try {
			if (committed && dest) {
				const target = await request(openSeat(list, dest), { step: "status" });
				// An earlier receipt may already be archived behind another move.
				if (typeof target !== "string" && "phase" in target && target.plan?.id === plan.id && target.phase === "preparing") await approve(list, dest, plan);
			}
			await request(openSeat(list, origin), { step: committed ? "resume" : "cancel", transfer: plan.id });
			setStatus(undefined);
		} catch (e) { setError(errorWords(e)); } finally { setBusy(false); }
	};
	return <>
		<Row whole title={`Move ${plan.teammates.map(visibleWords).join(", ")}`} detail={committed ? "The old copy has stopped. Resume this move on the same two desks." : "Discard this unfinished copy and review the move again."}>
			<TextKey disabled={busy || (committed && !dest)} onClick={() => void run()}>{committed ? "Resume" : "Discard"}</TextKey>
		</Row>
		{error && <Refusal message={error} />}
	</>;
}

export function MoveTeammate({ picked, close }: { picked: Picked; close(): void }) {
	const list = useSpaceMembers();
	const desks = useSpaceDesks();
	const source = list?.desks.find((d) => memberSeat(list.desks, d, desks) === picked.source);
	if (!list || !source) return <Unavailable close={close} />;
	const identity = JSON.stringify([list.space.id, list.comms, list.records.map((r) => r.sig).sort(), desks.map((d) => [d.id, d.key, d.state, d.origin])]);
	return <Review key={identity} list={list} source={source} desks={desks} picked={picked} close={close} />;
}

function Unavailable({ close }: { close(): void }) {
	const panel = useRef<HTMLDivElement>(null);
	return <Sheet panelRef={panel} label="Move teammate" lead="Reconnect both desks in this Space to move a teammate." onClose={close}>
		<div className="wz-others-foot"><TextKey onClick={close}>Cancel</TextKey></div>
	</Sheet>;
}

function Review({ list, source, desks, picked, close }: { list: SpaceList; source: Member; desks: Desk[]; picked: Picked; close(): void }) {
	const panel = useRef<HTMLDivElement>(null);
	const [destination, choose] = useState("");
	const [all, setAll] = useState(false);
	const [resume, setResume] = useState(false);
	const [plan, setPlan] = useState<HomePlan>();
	const [error, setError] = useState("");
	const [busy, setBusy] = useState(false);
	const [missing, setMissing] = useState("");
	const live = useRef(true);
	useEffect(() => { live.current = true; return () => { live.current = false; }; }, []);
	// Only a member with a seat in this window, bound by its id and key (memberSeat): one that names itself
	// "local", one whose id another member shares, or one whose id a desk under another key holds here has none.
	const seat = (d: SpaceList["desks"][number]) => memberSeat(list.desks, d, desks) ?? "";
	const candidates = list.desks.filter((d) => d !== source && d.state === "inSpace" && seat(d) !== "" && desks.some((row) => row.id === seat(d) && (row.kind === "local" || row.state === "open")));
	const tags = useDeskTags(candidates.map((d) => [seat(d), d.key]));
	const targets = candidates.filter((d) => tags.values[seat(d)]?.teammates);
	const dest = targets.find((d) => d.key === destination);
	const ids = JSON.stringify(all ? picked.all : [picked.id]);
	useEffect(() => {
		let current = true;
		setPlan(undefined);
		setError("");
		setMissing("");
		if (!dest) return;
		const read = async () => {
			const answer = await request(picked.source, { step: "review", desk: dest.deskId, ids: JSON.parse(ids), resume });
			if (typeof answer === "string" || !("selection" in answer) || !answer.selection || answer.selection.space !== list.space.id
				|| answer.selection.running.length !== answer.schedules
				|| answer.selection.running.some((j) => !answer.selection?.ids.includes(j.personaId) || j.pausedOnMove || j.dispatching !== undefined || j.endedAt !== undefined)
				|| answer.from.desk !== source.deskId || answer.to.desk !== dest.deskId || answer.selection.resume !== resume
				|| JSON.stringify(answer.selection.ids) !== JSON.stringify((JSON.parse(ids) as string[]).sort())) throw new Error("The move changed. Review it again.");
			if (!current) return;
			const agents = await wireFor(openSeat(list, dest)).command("backends.list", {});
			if (!current) return;
			const absent = answer.selection.agents.find((id) => !agents.some((agent) => agent.id === id && !agent.unavailable));
			if (absent) setMissing(`${visibleWords(absent)} isn’t installed on ${title(list, dest)}. Install it there first.`);
			setPlan(answer);
		};
		void read().catch((e) => { if (current) setError(errorWords(e)); });
		return () => { current = false; };
	}, [picked.source, dest, source.deskId, ids, resume, list]);
	const from = title(list, source);
	const to = dest ? title(list, dest) : "";
	const who = plan ? plan.teammates.map(visibleWords).join(", ") : visibleWords(picked.name);
	const safe = useRef<HTMLButtonElement>(null);
	useEffect(() => { safe.current?.focus(); }, []);
	const move = async () => {
		if (!plan || !dest || missing || busy || !plan.selection || JSON.stringify(plan.selection.ids) !== JSON.stringify((JSON.parse(ids) as string[]).sort()) || plan.selection.resume !== resume || plan.to.desk !== dest.deskId) return;
		setBusy(true);
		try {
			const permit = await approve(list, dest, plan);
			if (!live.current || typeof permit !== "string") throw new Error("Review the move again.");
			await request(openSeat(list, source), { step: "start", plan, permit });
			close();
		} catch (e) {
			setPlan(undefined);
			setError(`${errorWords(e)} Check Space & Devices for an unfinished move before trying again.`);
		} finally { setBusy(false); }
	};
	const dismiss = () => { if (!busy) close(); };
	return <Sheet panelRef={panel} label="Move teammate" lead={dest && plan ? `Move ${who} from ${from} to ${to}.` : `Choose where ${visibleWords(picked.name)} runs.`} onClose={dismiss}>
		<Scroll className="wz-others-scroll"><div className="wz-others-body move-review">
			<Row title="Runs on"><Picker label="Runs on" placeholder="Choose a desk" value={dest?.key ?? ""} disabled={busy}
				choices={targets.map((d) => ({ id: d.key, name: title(list, d) }))}
				onChange={(key) => { choose(key); setPlan(undefined); setResume(false); }} /></Row>
			{!targets.length && <Footnote>Open another desk with Teammates turned on in Space & Devices.</Footnote>}
			{picked.all.length > 1 && <SwitchRow title={`Move all ${picked.all.length} teammates`} checked={all} disabled={busy}
				onChange={(on) => { setAll(on); setPlan(undefined); setResume(false); }} />}
			{plan && dest && <>
				<Row title="What goes" detail="Its conversations, memory, notes and schedules." />
				<Row whole title="What stays" detail={`Sign-ins, permissions, files and running computers stay on ${from}. You give ${who} what it needs on ${to}.`} />
				<Row whole title="Who can read it" detail={`${to}, and anyone who controls it, can read what moves.`} />
				<Row whole title="What is kept" detail={`${from} keeps a backup of what moved. ${to} backs up its own data first.`} />
				{plan.schedules > 0 && <>
					<SwitchRow checked={resume} title={`Keep its ${plan.schedules} ${plan.schedules === 1 ? "schedule" : "schedules"} running on ${to}`}
						detail={`${resume ? "They keep running." : "They arrive paused."} A schedule that is paused or ended now stays that way.`}
						disabled={busy} onChange={(on) => { setPlan(undefined); setResume(on); }} />
					{plan.selection?.running.map((job) => <ScheduleReview key={job.id} job={job} plan={plan} resume={resume} to={to} />)}
				</>}
			</>}
			{(error || missing || tags.error) && <Refusal message={error || missing || tags.error} />}
		</div></Scroll>
		<div className="wz-others-foot">
			<button type="button" ref={safe} className="set-key" disabled={busy} onClick={dismiss}>Cancel</button>
			{plan && dest && !missing && !error && <PrimaryButton disabled={busy} onClick={() => void move()}>{busy ? "Moving…" : "Move"}</PrimaryButton>}
		</div>
	</Sheet>;
}

function ScheduleReview({ job, plan, resume, to }: { job: ScheduledJob; plan: HomePlan; resume: boolean; to: string }) {
	const [expanded, setExpanded] = useState(false);
	// One teammate needs no name on each of its own schedules.
	const owner = (plan.selection?.ids.length ?? 0) > 1 ? visibleWords(plan.teammates[plan.selection?.ids.indexOf(job.personaId) ?? -1] ?? "") : "";
	const when = dayTime(job.nextAt);
	const timing = job.calendar ? `${calendarWords(job.calendar)} on ${to}’s clock`
		: job.every ? `every ${durationText(job.every)}` : when;
	const heading = [owner, owner ? timing : timing.charAt(0).toUpperCase() + timing.slice(1)].filter(Boolean).join(" · ");
	const extra = [
		job.every && `Next run ${when}`,
		job.until && `Until ${dayTime(job.until)}`,
		job.times !== undefined && `${job.times} runs left`,
		job.reminder && "Reminder only",
		job.quiet && "Only reports changes",
		job.without?.length && `Without ${job.without.map((key) => key === "mcp_servers" ? "MCP servers" : key).join(", ")}`,
	].filter(Boolean).join(" · ");
	return <Row whole title={heading} detail={<>
		{extra && <span className="block">{extra}</span>}
		{job.goal && <span className="block">Goal · {visibleWords(job.goal)}</span>}
		{resume ? <span className="move-prompt">{visibleWords(job.prompt)}</span> : (
			<button type="button" className="move-prompt" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
				{visibleWords(job.prompt)}
			</button>
		)}
	</>} />;
}
