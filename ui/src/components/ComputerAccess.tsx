import { visibleWords } from "./deskWords";
import { useCallback, useEffect, useRef, useState } from "react";
import { allDesks, LOCAL_DESK, useDesks, wireFor } from "../desks";
import { memberKind, useSpaceMembers } from "../spaces";
import type { DeskAccess, DeskGrant, DeskOperation, DeskPolicy, DeskTeammate } from "../generated/contract";
import { pickDirectory } from "../native";
import { Picker } from "../ui/Menu";
import { clockTime, ComputerWord, shortDate } from "./settings/format";
import { Group } from "./settings/Group";
import { AddRow, Footnote, Glyph, MoreKey, PrimaryButton, Row, SwitchRow, TextKey } from "./settings/Rows";

const policies = [{ id: "ask", name: "Ask every time" }, { id: "always", name: "Always allow" }];
const verbs: Record<string, string> = { read: "Read", ls: "List files in", search: "Search", edit: "Edit", preview: "Build and share a preview of" };
const states: Record<string, string> = { done: "Completed", denied: "Declined", failed: "Failed", cancelled: "Stopped", uncertain: "Check the result" };

function local() {
	if (!allDesks().some((desk) => desk.id === LOCAL_DESK)) throw new Error("Open this computer’s desk to manage access.");
	return wireFor(LOCAL_DESK);
}

const who = (row: DeskGrant | DeskTeammate) => JSON.stringify([row.deskId, row.personaId]);
const identity = (row: DeskTeammate) => JSON.stringify([who(row), row.stamp]);
const folderName = (path: string) => visibleWords(path.split(/[\\/]/).at(-1) || path);

type Draft = { teammate: DeskTeammate | null; folder: string; writable: boolean; preview: boolean; policy: DeskPolicy };
const blank: Draft = { teammate: null, folder: "", writable: false, preview: false, policy: "ask" };

/**
 * Settings › Tools › Project folders: a teammate on another desk working in
 * one folder on this computer. Only a desktop in a Space with another desk
 * has anyone to give a folder to.
 */
export function ProjectFolders() {
	const list = useSpaceMembers();
	const self = list?.desks.find((desk) => desk.self);
	if (!list || !self || memberKind(list, self) !== "desktop" || list.desks.length < 2) return null;
	return <ComputerAccess key={`access-${list.space.id}`} standing={[list.space.id, list.comms, ...list.desks.map((d) => `${d.key}-${d.state}`)].join(",")} />;
}

/** The receiving window owns all grants. A remote desk open in this same
 * window must never supply either the folder picker or the decision wire. */
export function ComputerAccess({ standing }: { standing: string }) {
	const [data, setData] = useState<DeskAccess | null>(null);
	const [draft, setDraft] = useState<Draft | null>(null);
	const [busy, setBusy] = useState(false);
	const [problem, setProblem] = useState("");
	const [history, setHistory] = useState(false);
	const ticket = useRef(0);
	const footer = useRef<HTMLDivElement>(null);
	const editing = draft?.teammate;
	useEffect(() => {
		if (editing) footer.current?.scrollIntoView?.({ block: "nearest" });
	}, [editing]);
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
			setDraft(null);
			await refresh();
		} catch (err) {
			setProblem(String(err));
		} finally {
			setBusy(false);
		}
	};
	if (!data && !problem) return null;
	const grants = data?.grants ?? [];
	const choices = data?.choices ?? [];
	const selected = draft?.teammate;
	const current = selected && choices.find((c) => identity(c) === identity(selected) && c.name === selected.name && c.deskName === selected.deskName);
	const matches = (g: DeskGrant) => choices.find((c) => who(c) === who(g));
	const replacing = current && grants.some((g) => who(current) === who(g));
	const choose = async () => {
		const path = await pickDirectory();
		if (path) setDraft((open) => open === draft && open ? { ...open, folder: path } : open);
	};
	const save = () => {
		if (!current || !draft?.folder) return;
		void change(() => local().command("desks.grant", { ...draft, teammate: current }));
	};
	const retry = <TextKey disabled={busy} onClick={() => void refresh()}>Refresh</TextKey>;
	return (
		<Group title="Project folders" where={ComputerWord()} count={grants.length || undefined}
			action={problem || (draft && !current) ? retry : undefined}>
			{problem && <Footnote tone="danger">{problem}</Footnote>}
			{grants.map((grant) => {
				const live = matches(grant);
				const policy = grant.policy === "ask" ? "Ask every time" : "Always allow";
				return (
					<Row key={grant.id} glyph={<Glyph state={live ? "on" : "off"} label={live ? "Available" : "Unavailable"} />}
						title={visibleWords(grant.name)} tag={visibleWords(grant.deskName)}
						detail={`${folderName(grant.folder)} · ${grant.writable ? "Read and edit" : "Read only"}${grant.preview ? " · Previews" : ""} · ${live ? policy : "Unavailable"}`}
						tip={visibleWords(grant.folder)}>
						<MoreKey label={`Access for ${visibleWords(grant.name)}`} entries={[
							{ kind: "item", id: "edit", text: "Change access…", disabled: busy || !live,
								onSelect: () => live && setDraft({ teammate: live, folder: grant.folder, writable: grant.writable, preview: grant.preview, policy: grant.policy }) },
							{ kind: "item", id: "revoke", text: "Revoke access", danger: true, disabled: busy,
								onSelect: () => void change(() => local().command("desks.revoke", { grant: grant.id })) },
						]} />
					</Row>
				);
			})}
			{!draft && data && (
				<>
					<AddRow label="Give a teammate access" disabled={busy} onAdd={() => { setDraft(blank); void refresh(); }} />
					{grants.length === 0 && <Footnote>Teammates on other desks can only use folders you choose here.</Footnote>}
				</>
			)}
			{draft && (
				<>
					<Row title="Teammate" detail={current ? visibleWords(current.deskName) : undefined}>
						<Picker updown label="Teammate" placeholder={choices.length ? "Choose" : "None available"} disabled={busy || !choices.length}
							value={current ? identity(current) : ""}
							choices={choices.map((c) => ({ id: identity(c), name: visibleWords(c.name), group: visibleWords(c.deskName), detail: c.deskId.slice(0, 8) }))}
							onChange={(id) => setDraft({ ...blank, teammate: choices.find((c) => identity(c) === id) ?? null })} />
					</Row>
					{!choices.length && <Footnote>Connect another updated desk with a teammate and turn on cross-desk communications. Then refresh.</Footnote>}
					{selected && !current && choices.length > 0 && <Footnote tone="danger">That teammate changed or disconnected. Choose again.</Footnote>}
					{current && (
						<>
							<Row title="Project folder" detail={draft.folder ? visibleWords(draft.folder) : "One folder on this computer"}>
								<TextKey disabled={busy} onClick={() => void choose()}>{draft.folder ? "Change…" : "Choose…"}</TextKey>
							</Row>
							<SwitchRow title="Allow edits" detail="Read, list and search are included." checked={draft.writable} disabled={busy}
								onChange={(writable) => setDraft({ ...draft, writable })} />
							{data?.previewAvailable && (
								<SwitchRow title="SwiftUI previews" detail="Always ask before building and sharing a simulator image."
									checked={draft.preview} disabled={busy} onChange={(preview) => setDraft({ ...draft, preview })} />
							)}
							<Row title="File approval">
								<Picker updown label="Approval" placeholder="Ask every time" disabled={busy} value={draft.policy} choices={policies}
									onChange={(id) => setDraft({ ...draft, policy: id === "always" ? "always" : "ask" })} />
							</Row>
							<Footnote>
								{visibleWords(current.deskName)} identifies {visibleWords(current.name)} and receives file contents. Choose a project without secrets.
								{draft.policy === "always" && ` This allows ${draft.writable ? "reads and edits" : "reads"} without a prompt.`}
								{replacing && " Saving replaces this teammate’s earlier access."}
							</Footnote>
						</>
					)}
					<div ref={footer} className="set-form-foot access-footer">
						<TextKey disabled={busy} onClick={() => setDraft(null)}>Cancel</TextKey>
						<PrimaryButton disabled={busy || !current || !draft.folder} onClick={save}>{replacing ? "Save changes" : "Give access"}</PrimaryButton>
					</div>
				</>
			)}
			{!draft && grants.length > 0 && (
				<Row title="Recent activity">
					<TextKey expanded={history} onClick={() => { if (!history) void refresh(); setHistory(!history); }}>{history ? "Hide" : "Show"}</TextKey>
				</Row>
			)}
			{!draft && history && grants.length > 0 && (data?.recent.length ? data.recent.map((event) => {
				const grant = grants.find((g) => g.id === event.grant);
				return grant && <Row key={event.id} kid title={`${visibleWords(grant.name)} · ${verbs[event.action] ?? event.action} ${folderName(grant.folder)}`}
					detail={`${shortDate(event.at)} · ${clockTime(event.at)} · ${states[event.state] ?? event.state}`} tone={event.state === "uncertain" ? "warn" : undefined} />;
			}) : <Footnote>No activity yet.</Footnote>)}
		</Group>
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
		<section className="access-question" aria-label={`Folder access for ${visibleWords(item.name)}`}>
			<div className="access-byline"><strong>{visibleWords(item.name)}</strong> · {visibleWords(item.deskName)}<span>{item.pending ? "Asking" : "In progress"}</span></div>
			<div className="access-request selectable">
				<p>{verbs[item.action] ?? item.action} <bdi>{visibleWords(item.path || ".")}</bdi></p>
				<p className="access-folder">{visibleWords(item.folder)}</p>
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
