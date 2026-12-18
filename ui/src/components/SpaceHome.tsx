import { useEffect, useRef, useState } from "react";
import { allDesks, LOCAL_DESK, type Desk, wireFor } from "../desks";
import { memberKind, memberSeat, type SpaceList } from "../spaces";
import type { HomePlan, HomeStatus } from "../generated/contract";
import { visibleWords } from "./deskWords";
import { count } from "./settings/format";
import { Footnote, PrimaryButton, Row, RowText, SwitchRow, TextKey } from "./settings/Rows";

type Props = {
	list: SpaceList;
	desks: readonly Desk[];
	nameOf: (d: SpaceList["desks"][number]) => string;
};

const DENIED = "This desk did not approve the move.";
const CHANGED = "A desk changed. Reopen Devices to review the move.";

/** The user opens a particular server in this window. A different Space
 * can be active in chat. Check both admissions before sharing even names. */
async function approval(list: SpaceList, plan: HomePlan, current: () => boolean) {
	const id = plan.to.desk;
	const seat = () => {
		const desks = allDesks();
		const member = list.desks.find((d) => !d.self && d.deskId === id && memberKind(list, d) === "server");
		if (!current() || !member || memberSeat(list.desks, member, desks) !== id
			|| !desks.some((d) => d.id === id && d.state === "open")) throw new Error(CHANGED);
		const wire = wireFor(id);
		// A member-only bridge can also invite desks, but cannot approve this move.
		if (!desks.some((d) => d.id === id && d.key === member.key && d.paired) || !wire.can("deskInvitations")) throw new Error(DENIED);
		return wire;
	};
	const server = seat();
	const view = await server.command("spaces.computers", {});
	if (server !== seat() || view?.here !== id || view.root !== plan.root || view.home !== plan.from.desk
		|| ![plan.from, plan.to].every((p) => view.hosts.some((h) => h.id === p.desk && h.admission === p.admission))) {
		throw new Error(CHANGED);
	}
	const token = await server.command("spaces.allowHome", { plan });
	if (server !== seat() || !token) throw new Error(CHANGED);
	return token;
}

/** Recovery only for a whole-team transfer begun on Beta 5. */
export function SpaceHome({ list, desks, nameOf }: Props) {
	const [status, setStatus] = useState<HomeStatus>();
	const [approved, setApproved] = useState(false);
	const [progress, setProgress] = useState("");
	const [error, setError] = useState("");
	const operation = useRef(0);
	const here = list.desks.find((d) => d.self)?.deskId;
	// A server with a seat here, bound by its id and key (memberSeat), open now.
	const servers = list.desks.filter((d) => !d.self && memberKind(list, d) === "server"
		&& desks.some((row) => row.id === memberSeat(list.desks, d, desks) && row.state === "open"));
	const standing = JSON.stringify([here, list.space.id, list.comms, servers.map((s) => [s.deskId, s.key]), list.desks.map((d) => d.key)]);
	useEffect(() => {
		const n = ++operation.current;
		const [self] = JSON.parse(standing) as [string];
		setStatus(undefined);
		setProgress("");
		setError("");
		setApproved(false);
		const local = wireFor(LOCAL_DESK);
		void local.command("spaces.home", {}).then((s) => {
			if (n === operation.current && s?.here === self && s?.root) setStatus(s);
		}).catch(() => { /* Older versions may lack the recovery command. */ });
		return () => { operation.current++; };
	}, [standing]);
	if (!status || !here || status.here !== here || !status.plan || status.plan.selection
		|| !["ready", "preparing", "committed"].includes(status.phase)) return null;
	const plan = status.plan;
	const local = wireFor(LOCAL_DESK);
	const name = (id: string | null) => {
		const d = list.desks.find((row) => row.deskId === id);
		if (!d) return "Unavailable";
		const text = visibleWords(nameOf(d));
		return list.desks.some((r) => r.key !== d.key && visibleWords(nameOf(r)) === text) ? `${text} · ${d.key.slice(0, 6)}` : text;
	};
	const run = async (label: string, action: (current: () => boolean) => Promise<HomeStatus | undefined>) => {
		const id = ++operation.current;
		const current = () => id === operation.current && wireFor(LOCAL_DESK) === local;
		setProgress(label);
		setError("");
		try {
			const next = await action(current);
			if (!current() || !next) return;
			if (next.here !== here || next.root !== status.root) throw new Error(CHANGED);
			setStatus(next);
			setApproved(false);
		} catch (e) {
			if (!current()) return;
			const updated = await local.command("spaces.home", {}).catch(() => null);
			if (!current()) return;
			if (updated?.root === status.root && updated.here === here) {
				setStatus(updated);
				setApproved(false);
			}
			setError(e instanceof Error ? e.message : "Reconnect both desks and try again.");
		} finally {
			if (id === operation.current) setProgress("");
		}
	};
	const committed = status.phase === "committed";
	const incomplete = status.phase === "preparing";
	const busy = !!progress;
	const cancel = () => {
		void run("Discarding the copy…", () => local.command("spaces.cancelHome", { transfer: plan.id }));
	};
	const needsOwner = status.phase === "ready" || (committed && error === DENIED);
	const save = () => {
		void run("Confirming the handoff…", async (current) => {
			if (needsOwner && await approval(list, plan, current) !== "staged") throw new Error(CHANGED);
			if (!current()) return;
			return local.command("spaces.finishHome", { transfer: plan.id, resumeBackground: approved });
		});
	};
	const target = name(plan.to.desk);
	const consent = (plan.background > 0 || plan.schedules > 0) && status.phase === "ready";
	const owner = servers.some((s) => s.deskId === plan.to.desk);
	return <>
		{incomplete && !busy && <Row title="Copy interrupted" detail="Reconnect both desks, then discard the unfinished copy." tone="warn">
			<TextKey onClick={cancel}>Discard copy</TextKey>
		</Row>}
		{!incomplete && <section className="set-callout set-home" aria-label="Move teammates">
			<div className="set-row set-ask"><RowText title={`${name(plan.from.desk)} → ${target}`} /></div>
			<Footnote>{[count(plan.teammates.length, "teammate"), count(plan.messages, "message"), count(plan.memories, "memory", "memories"), count(plan.schedules, "schedule")].join(" · ")}</Footnote>
			{plan.teammates.length > 0 && <Footnote>{plan.teammates.map(visibleWords).join(", ")}</Footnote>}
			{committed
				? <Footnote>Work stopped here. Reconnect both desks to finish safely. This desk won’t take over again.</Footnote>
				: <>
					<Footnote>Moving stops these teammates here before they start on the server. Both desks keep a backup. You can’t undo this step.</Footnote>
					<Footnote>Reconnect agents on the server.{plan.schedules > 0 ? " Calendar schedules use the server’s time zone." : ""}</Footnote>
					{consent && <SwitchRow title="Resume background work" detail={["Required to move", plan.background > 0 && count(plan.background, "teammate"), plan.schedules > 0 && count(plan.schedules, "schedule")].filter(Boolean).join(" · ")} disabled={busy} checked={approved} onChange={setApproved} />}
				</>}
			{!owner && needsOwner && <Footnote>Open the server as an owner in this window.</Footnote>}
			<div className="set-row set-ask">
				<RowText title={committed ? "Confirm handoff" : "Copy verified"} />
				<span className="set-end">
					{!committed && <button type="button" className="set-key set-key-inline" disabled={busy} onClick={cancel}>Cancel</button>}
					<PrimaryButton disabled={busy || !list.comms || (!owner && needsOwner) || (consent && !approved)} onClick={save}>
						{committed ? "Resume" : "Move teammates"}
					</PrimaryButton>
				</span>
			</div>
		</section>}
		{progress && <Footnote>{progress}</Footnote>}
		{error && <Footnote tone="danger">{error === DENIED ? "Pair this desktop as an owner of the server again, then retry." : error}</Footnote>}
	</>;
}
