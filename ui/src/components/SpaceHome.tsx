import { useEffect, useRef, useState } from "react";
import { LOCAL_DESK, type Desk, wireFor } from "../desks";
import { memberKind, type SpaceList } from "../spaces";
import type { HomePlan, HomeStatus, HostPin } from "../generated/contract";
import { visibleWords } from "./deskWords";
import { count } from "./settings/format";
import { Footnote, PrimaryButton, Row, RowText, SwitchRow, TextKey } from "./settings/Rows";

type Props = {
	list: SpaceList;
	desks: readonly Desk[];
	nameOf: (d: SpaceList["desks"][number]) => string;
	/** Told which desk is Home while this shows, and how its move opens, so that desk's row can say so and offer it. */
	onHome?: (home: HomeRow | null) => void;
};

/** What the Home desk's own row carries: that it is Home, and the one entry that opens the move here under it. */
export type HomeRow = { desk: string | null; entry?: { text: string; disabled: boolean; open(): void } | undefined };

function same(a: HostPin, b: HostPin) {
	return a.desk === b.desk && a.admission === b.admission;
}

const DENIED = "Home transfer was not approved on this server.";
const CHANGED = "A desk changed. Reopen Devices to review the move.";

/** The user opens a particular server in this window. A different Space
 * can be active in chat. Check both admissions before sharing even names. */
async function approval(plan: HomePlan, current: () => boolean) {
	const id = plan.to.desk;
	const server = wireFor(id);
	const view = await server.command("spaces.computers", {});
	if (!current() || server !== wireFor(id) || view?.here !== id || view.root !== plan.root || view.home !== plan.from.desk
		|| ![plan.from, plan.to].every((p) => view.hosts.some((h) => h.id === p.desk && h.admission === p.admission))) {
		throw new Error(CHANGED);
	}
	const token = await server.command("spaces.allowHome", { plan });
	if (!current() || server !== wireFor(id) || !token) throw new Error(CHANGED);
	return token;
}

/** Visiting Devices reads one local journal. No network probe, report of
 * names or change of authority until the person opens the move. */
export function SpaceHome({ list, desks, nameOf, onHome }: Props) {
	const [status, setStatus] = useState<HomeStatus>();
	const [preview, setPreview] = useState<HomePlan>();
	const [open, setOpen] = useState(false);
	const [approved, setApproved] = useState(false);
	const [progress, setProgress] = useState("");
	const [error, setError] = useState("");
	const operation = useRef(0);
	const here = list.desks.find((d) => d.self)?.deskId;
	const servers = list.desks.filter((d) => !d.self && memberKind(list, d) === "server"
		&& list.desks.filter((peer) => peer.deskId === d.deskId).length === 1
		&& desks.some((row) => row.id === d.deskId && row.kind === "remote" && row.state === "open"));
	const standing = JSON.stringify([here, list.space.id, list.comms, servers.map((s) => [s.deskId, s.key]), list.desks.map((d) => d.key)]);
	useEffect(() => {
		const n = ++operation.current;
		const [self] = JSON.parse(standing) as [string];
		setStatus(undefined);
		setOpen(false);
		setPreview(undefined);
		setProgress("");
		setError("");
		setApproved(false);
		const local = wireFor(LOCAL_DESK);
		void local.command("spaces.home", {}).then((s) => {
			if (n === operation.current && s?.here === self && s?.root) setStatus(s);
		}).catch(() => { /* An older laptop has no Home controls. */ });
		return () => { operation.current++; };
	}, [standing]);
	const shown = !!status && !!here && status.here === here
		&& !(status.phase === "original" && !list.desks.some((d) => memberKind(list, d) === "server"));
	const home = shown ? (status?.home ?? null) : null;
	// Under its own desk's row the desk already says it is Home. Nothing stands here until the move is opened or needs the person.
	const under = onHome !== undefined && home !== null && list.desks.some((d) => d.deskId === home);
	const phase = status?.phase;
	const inMove = phase === "preparing" || phase === "ready" || phase === "committed";
	const opens = shown && under && !inMove && !preview && !open && (home === here || (phase === "moved" && !!status?.plan));
	const entry = opens ? (phase === "moved" ? "Home details" : "Move Home…") : null;
	const waiting = !!progress;
	const opener = useRef(() => {});
	useEffect(() => {
		onHome?.(shown ? { desk: home, entry: entry ? { text: entry, disabled: waiting, open: () => opener.current() } : undefined } : null);
	}, [shown, home, entry, waiting, onHome]);
	useEffect(() => () => onHome?.(null), [onHome]);
	if (!shown || !status || !here) return null;
	const local = wireFor(LOCAL_DESK);
	const name = (id: string | null) => {
		const d = list.desks.find((row) => row.deskId === id);
		if (!d) return "Unavailable";
		const text = visibleWords(nameOf(d));
		return list.desks.some((r) => r.key !== d.key && visibleWords(nameOf(r)) === text) ? `${text} · ${d.key.slice(0, 6)}` : text;
	};
	const run = async (label: string, action: (current: () => boolean) => Promise<HomeStatus | undefined>, keepOpen = true) => {
		const id = ++operation.current;
		const current = () => id === operation.current && wireFor(LOCAL_DESK) === local;
		setProgress(label);
		setError("");
		try {
			const next = await action(current);
			if (!current() || !next) return;
			if (next.here !== here || next.root !== status.root) throw new Error(CHANGED);
			setStatus(next);
			setPreview(undefined);
			setApproved(false);
			setOpen(keepOpen);
		} catch (e) {
			if (!current()) return;
			const updated = await local.command("spaces.home", {}).catch(() => null);
			if (!current()) return;
			if (updated?.root === status.root && updated.here === here) {
				setStatus(updated);
				setPreview(undefined);
				setApproved(false);
			}
			setError(e instanceof Error ? e.message : "Reconnect both desks and try again.");
		} finally {
			if (id === operation.current) setProgress("");
		}
	};
	const choose = (target: HostPin) => void run("Reviewing this desk…", async (current) => {
		const plan = await local.command("spaces.previewHome", { target });
		if (!current()) return;
		if (plan.root !== status.root || plan.from.desk !== here || plan.from.admission !== plan.root || !same(plan.to, target)) throw new Error(CHANGED);
		setPreview(plan);
		setApproved(false);
	});
	const moving = ["preparing", "ready", "committed"].includes(status.phase);
	const moved = status.phase === "moved";
	const plan = preview ?? status.plan;
	const committed = status.phase === "committed";
	const incomplete = status.phase === "preparing";
	const busy = !!progress;
	const canOpen = moving || status.home === here || (moved && !!status.plan);
	const expanded = open || moving;
	const choices = status.servers.filter((p) => servers.some((s) => s.deskId === p.desk));
	const close = () => { setPreview(undefined); setOpen(false); setApproved(false); setError(""); };
	const toggle = () => {
		if (expanded) { close(); return; }
		setOpen(true);
		void run("Checking Home…", () => local.command("spaces.home", {}));
	};
	const cancel = () => {
		if (preview || !plan) { close(); return; }
		void run("Discarding the copy…", () => local.command("spaces.cancelHome", { transfer: plan.id }), false);
	};
	const save = () => {
		if (!plan) return;
		if (preview) {
			void run("Copying to the server…", async (current) => {
				const permit = await approval(plan, current);
				if (!current()) return;
				return local.command("spaces.prepareHome", { plan, permit });
			});
		} else {
			void run("Confirming the handoff…", async (current) => {
				const needsOwner = status.phase === "ready" || (committed && error === DENIED);
				if (needsOwner && await approval(plan, current) !== "staged") throw new Error(CHANGED);
				if (!current()) return;
				return local.command("spaces.finishHome", { transfer: plan.id, resumeBackground: approved });
			});
		}
	};

	opener.current = toggle;
	const action = moved ? "Details" : "Move…";
	const target = plan && name(plan.to.desk);
	const offline = list.desks.some((d) => d.deskId === status.home && d.state === "offline");
	const consent = !!plan && (plan.background > 0 || plan.schedules > 0) && status.phase === "ready";
	const owner = plan && servers.some((s) => s.deskId === plan.to.desk);
	return <>
		{(!under || expanded) && <Row kid={under} title="Home" detail={moving ? committed ? "Waiting for the server" : "Move in progress" : offline ? (under ? "Offline" : `${name(status.home)} · Offline`) : under ? undefined : name(status.home)} tone={!status.home || offline ? "warn" : undefined}>
			{canOpen && !moving && !preview && <TextKey disabled={busy} expanded={expanded} label={expanded ? "Close Home" : moved ? "Home details" : "Move Home"} onClick={toggle}>{expanded ? "Done" : action}</TextKey>}
		</Row>}
		{(offline || status.phase === "unavailable") && <Footnote>New assignments wait for Home to reconnect. No other desk will take over.</Footnote>}
		{expanded && moved && plan && <Footnote>
			{name(plan.to.desk)} now runs this Space. Reconnect agents on the server. Approve project access on each desk that shares a folder. Files and logins stayed on {name(plan.from.desk)}. Both desks kept a backup.
		</Footnote>}
		{expanded && !moved && !plan && !busy && <>
			<Footnote>Home keeps your team available. Move it to an always-on server so this desk can sleep.</Footnote>
			{!list.comms || !choices.length
				? <Footnote>{list.comms ? "Open a linked, up-to-date server in this window to continue." : "Turn on cross-desk communication first."}</Footnote>
				: choices.map((pin) => <Row kid key={pin.admission} title={name(pin.desk)} tag="Server">
					<TextKey label={`Review move to ${name(pin.desk)}`} onClick={() => choose(pin)}>Review</TextKey>
				</Row>)}
		</>}
		{incomplete && !busy && <Row title="Copy interrupted" detail="Reconnect both desks, then discard the unfinished copy." tone="warn">
			<TextKey onClick={cancel}>Discard copy</TextKey>
		</Row>}
		{expanded && !incomplete && !moved && plan && <section className="set-callout set-home" aria-label="Move Home">
			<div className="set-row set-ask"><RowText title={`${name(plan.from.desk)} → ${target}`} /></div>
			<Footnote>{[count(plan.teammates.length, "teammate"), count(plan.messages, "message"), count(plan.memories, "memory", "memories"), count(plan.schedules, "schedule")].join(" · ")}</Footnote>
			{plan.teammates.length > 0 && <Footnote>{plan.teammates.map(visibleWords).join(", ")}</Footnote>}
			{committed
				? <Footnote>Work stopped here. Reconnect both desks to finish safely. This desk won’t take over again.</Footnote>
				: <>
					<Footnote>{preview
						? "Copy goals, chat text, memory and schedules to the server. Files, attachments, logins and computer access stay here."
						: "Moving stops these teammates here before they start on the server. Both desks keep a backup. You can’t undo this step."}</Footnote>
					<Footnote>Reconnect agents on the server.{plan.schedules > 0 ? " Calendar schedules use the server’s time zone." : ""}</Footnote>
					{consent && <SwitchRow title="Resume background work" detail={["Required to move", plan.background > 0 && count(plan.background, "teammate"), plan.schedules > 0 && count(plan.schedules, "schedule")].filter(Boolean).join(" · ")} disabled={busy} checked={approved} onChange={setApproved} />}
				</>}
			{!owner && !committed && <Footnote>Open the server as an owner in this window.</Footnote>}
			<div className="set-row set-ask">
				<RowText title={preview ? "This desk stays Home" : committed ? "Confirm handoff" : "Copy verified"} />
				<span className="set-end">
					{!committed && <button type="button" className="set-key set-key-inline" disabled={busy} onClick={cancel}>Cancel</button>}
					<PrimaryButton disabled={busy || !list.comms || (!owner && !committed) || (consent && !approved)} onClick={save}>
						{preview ? "Prepare copy" : committed ? "Resume" : "Move Home"}
					</PrimaryButton>
				</span>
			</div>
		</section>}
		{progress && <Footnote>{progress}</Footnote>}
		{error && <Footnote tone="danger">{error === DENIED ? "Pair this desktop as an owner of the server again, then retry." : error}</Footnote>}
	</>;
}
