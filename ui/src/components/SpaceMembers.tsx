import { RelayLoss, RoleRows, useDeskTags } from "./DeskTags";
import { OWNER_NOTICE } from "./WorkConsent";
import { Fragment, type ReactNode, useEffect, useRef, useState } from "react";
import { PendingMove } from "./MoveTeammate";
import { SpaceHome } from "./SpaceHome";
import type { SpacePhones } from "./Phones";
import { activeDeskId, type Desk } from "../desks";
import { matchesLink, OUTDATED, renameDesk, shortDeskName } from "../deskLinks";
import type { DeskLink, SpaceLogEntry, SpaceMemberKind } from "../generated/contract";
import { convertible, convertSpace, memberKind, removedWith, removeFromSpace, setSpaceComms, type SpaceList, type SpaceOffer, type SpaceRemovalRead, memberId, memberSeat } from "../spaces";
import { Refusal } from "../ui/Refusal";
import { DeskActivityRow, type DeskNote, DeskWorkRow, useDeskWorkSeats } from "./ComputerAccess";
import { openOnDesk } from "../useNavigation";
import { clockTime, computerWord, ComputerWord, count, shortDate } from "./settings/format";
import { Group } from "./settings/Group";
import { ReadSheet, SheetEntry } from "./settings/ReadSheet";
import { AddRow, DangerButton, Footnote, Glyph, type GlyphState, OpenRow, PrimaryButton, Row, RowText, SwitchRow, TextKey, Value } from "./settings/Rows";
import { ChevronRightIcon } from "../icons";

type ListedDesk = SpaceList["desks"][number];

/** A removal being asked in place: a desk's two ways out, or a phone's one. */
type Asking = { id: string; key: string; name: string; lost: boolean; phone: boolean };

const KIND: Record<SpaceMemberKind, string> = { desktop: "Desktop", server: "Server", phone: "Phone" };

/**
 * What being in the Space grants a desk of this kind, in one line: the kind is
 * the grant, so whoever adds a desk reads it before saying yes.
 */
export function grantWords(kind: "desktop" | "server", space: string): string {
	return kind === "desktop" ? `It gets full access to every desk in ${space}, and they to it` : "Desktops and phones can open it; its teammates message the others";
}

type RowState = { glyph: GlyphState; label: string; detail?: string; tone?: "warn" };

/** A row's three states, one signal each: connected says nothing more. */
const STATE: Record<ListedDesk["state"], RowState> = {
	inSpace: { glyph: "on", label: "Connected" },
	offline: { glyph: "off", label: "Offline", detail: "Offline" },
	needsUpdate: { glyph: "warn", label: "Needs update", detail: "Needs update", tone: "warn" },
};

/** An offline member the window's way to it has ended for good (the shell's `revoked`): why, it cannot know. */
const REFUSED: RowState = { glyph: "off", label: "Refused", detail: "This desk can’t connect to it" };
/** An offline member that refused this desk's key for now (the shell's `notAdmitted`), and is asked again. */
const WAITING: RowState = { glyph: "off", label: "Waiting", detail: "It hasn’t accepted this desk yet" };

/**
 * An offline member of the Space, as this desktop's window's own way to it
 * says why: one state word and one reason. The window has no address for it,
 * none of the addresses it has answers, it has not accepted this desk yet
 * (the shell's `notAdmitted`), or the way to it has ended (`revoked`).
 * A member with no seat here (its id shared, "local", or held by a desk of
 * the window's under another key) is not told apart and says only Offline.
 */
function offlineAs(window: Desk | undefined, unseated: boolean): RowState {
	if (unseated) return STATE.offline;
	if (!window) return { glyph: "off", label: "Offline", detail: "No address for it yet" };
	if (window.state === "notAdmitted") return WAITING;
	if (window.state === "revoked") return REFUSED;
	if (window.state === "unreachable") return { glyph: "off", label: "Offline", detail: "Can’t reach it from here" };
	return STATE.offline;
}

/** "1:12 AM" today, "Dec 12, 1:12 AM" before: a change's own time, shown and never reasoned from. */
function whenWords(ms: number, now = Date.now()): string {
	const today = new Date(ms).toDateString() === new Date(now).toDateString();
	return today ? clockTime(ms) : `${shortDate(ms, now)}, ${clockTime(ms)}`;
}

/** The first eight characters of a member's key: names are chosen by the desk being added, the key is not. */
function keyCode(key: string): string {
	return key.slice(0, 8);
}

const entryKey = (entry: SpaceLogEntry) => [entry.type, entry.signer, entry.subject.id, entry.subject.key, entry.ts].join(":");

const SEEN = "hotline.space.seen:";

function readSeen(spaceId: string): string[] {
	try {
		const kept: unknown = JSON.parse(localStorage.getItem(SEEN + spaceId) ?? "[]");
		return Array.isArray(kept) ? kept.filter((one): one is string => typeof one === "string") : [];
	} catch {
		return [];
	}
}

/**
 * Settings › Devices for a Space with a member list (0.53.0-beta.4): the
 * person adds a desk to the Space once, and it works with every other desk
 * there by itself. So a row is a member, in one of three states, and says
 * nothing of links, pairings or sides. A desk leaves the whole Space from its
 * row, in one of two ways; a phone from its own, in the one list of phones
 * the page draws (`phones`). The desk that is Home says so on its row, and
 * moving Home is in its menu, the move itself opening under it. Under the Space's own name, one switch
 * turns messages between the desks on or off for all of them, and never
 * answers a teammate's first-contact card. What changed, and which desk
 * signed it, is folded under Recent changes, and a change this desk did not
 * make is said once at the head of the list until the person has seen it.
 */
export function SpaceMembers({
	list,
	desks,
	links,
	options,
	lead,
	spaceLead,
	note,
	after,
	phones,
	onAddDesk,
}: {
	list: SpaceList;
	/** The desks this window can open. */
	desks: readonly Desk[];
	links: readonly DeskLink[];
	/** The Space's own key at its rule's end. */
	options: ReactNode;
	/** What the desks ask first: a desk being added. */
	lead?: ReactNode;
	/** What the Space asks first: its name being changed, or leaving it. */
	spaceLead?: ReactNode;
	/** What the last add came to, in a sentence. */
	note?: string | null | undefined;
	/** Rows at the foot of the desks, before Add a desk. */
	after?: ReactNode;
	/** Draws the page's one list of phones, given the Space's own. */
	phones(members: SpacePhones): ReactNode;
	onAddDesk(): void;
}) {
	const space = list.space.name;
	const self = list.desks.find((desk) => desk.self);
	const desktop = self && memberKind(list, self) === "desktop";
	// After the last server leaves, keep a path to see a lost Home. A new laptop needs no such control.
	const hasServer = list.desks.some((d) => memberKind(list, d) === "server");
	const hadServer = !hasServer && list.records.some((r) => r.type === "desk" && r.subject.kind === "server");
	const [asking, setAsking] = useState<Asking | null>(null);
	const [read, setRead] = useState<SpaceRemovalRead | null>(null);
	const wanted = useRef<Asking | null>(null);
	const [renaming, setRenaming] = useState<string | null>(null);
	const [busy, setBusy] = useState(false);
	const [refusal, setRefusal] = useState<string | null>(null);
	const [changes, setChanges] = useState(false);
	const [earlier, setEarlier] = useState(false);
	const [seen, setSeen] = useState(() => readSeen(list.space.id));
	/** The desk asked how it leaves: from the Space, or as lost or compromised. */
	const [choosing, setChoosing] = useState<string | null>(null);
	/* Teammates on other desks can work on a desk only where there is another desk. */
	const working = list.desks.length > 1;
	const sharedId = (desk: ListedDesk) => list.desks.some((other) => other.deskId === desk.deskId && other.key !== desk.key);
	/* The window seat a member is opened through, bound by its id and key (memberSeat): none for a member whose id
	 * another shares, for one that names itself "local", or for one whose id a desk under another key holds here. */
	const seatOf = (desk: ListedDesk) => memberSeat(list.desks, desk, desks);
	/* Whether the member's id is its own here (memberId): only then can an address still to come be its seat. */
	const named = (desk: ListedDesk) => memberId(list.desks, desk, desks) !== null;
	const openable = (desk: ListedDesk) => {
		const seat = seatOf(desk);
		return seat !== null && desks.some((one) => one.id === seat && one.state !== "revoked" && one.state !== "outdated");
	};
	const seated = (desk: ListedDesk): string[] => {
		const seat = seatOf(desk);
		return seat !== null && openable(desk) ? [seat] : [];
	};
	const workSeats = useDeskWorkSeats(working ? list.desks.flatMap(seated) : []);

	const identityOf = (desk: ListedDesk) => JSON.stringify([list.space.id, desk.deskId, desk.key, list.records.filter((r) => r.subject.key === desk.key && (r.type === "desk" || r.type === "remove")).map((r) => r.sig).sort()]);
	const tags = useDeskTags(list.desks.filter((desk) => desk.state === "inSpace").flatMap((desk) => seated(desk).map((seat): [string, string] => [seat, identityOf(desk)])));
	/* Which desks' rows are open, by the identity their settings are kept under, for as long as the page is:
	 * each on its own, all closed at first. What needs the person inside a closed one is said on its row. */
	const [opened, setOpened] = useState<ReadonlySet<string>>(() => new Set());
	const [notes, setNotes] = useState<Record<string, DeskNote | null>>({});
	const toggle = (key: string) => setOpened((was) => {
		const next = new Set(was);
		if (!next.delete(key)) next.add(key);
		return next;
	});
	const noteOf = (key: string) => (note: DeskNote | null) =>
		setNotes((old) => (old[key]?.words === note?.words && old[key]?.tone === note?.tone ? old : { ...old, [key]: note }));

	const run = async (action: () => Promise<void>) => {
		setRefusal(null);
		setBusy(true);
		try {
			await action();
			setAsking(null);
			setChoosing(null);
			setRenaming(null);
		} catch (error) {
			setRefusal(error instanceof Error ? error.message : String(error));
		} finally {
			setBusy(false);
		}
	};

	const linkOf = (desk: ListedDesk) => links.find((link) => !desk.self && matchesLink(link, desk.deskId, desk.key));
	const nameOf = (desk: ListedDesk) => (desk.self ? undefined : linkOf(desk)?.name) ?? shortDeskName(desk.name);
	/** A member by the name this desk says, else the name its record gave it, else its key. */
	const said = (id: string, key?: string): string => {
		const desk = list.desks.find((one) => one.deskId === id && (!key || one.key === key));
		if (desk) return nameOf(desk);
		const named = list.devices.find((one) => one.id === id && (!key || one.key === key))?.name ?? list.records.findLast((record) => record.subject.id === id && (!key || record.subject.key === key) && record.subject.name)?.subject.name;
		return named ?? (key ? keyCode(key) : "A desk no longer here");
	};

	const askRemoval = (next: Asking) => {
		setRefusal(null);
		setRenaming(null);
		setChoosing(null);
		setRead(null);
		setAsking(next);
		wanted.current = next;
		if (next.phone) return;
		removedWith(next.id, next.key, next.lost).then(
			(answer) => {
				if (wanted.current === next) setRead(answer);
			},
			(error: unknown) => {
				// A plain removal is asked without the reading; only the lost one waits on it.
				if (wanted.current !== next || !next.lost) return;
				setAsking(null);
				setRefusal(error instanceof Error ? error.message : String(error));
			},
		);
	};

	const removal = (one: Asking) => {
		const also = one.lost ? (read?.falls ?? []) : [];
		const stays = read?.keeps ?? [];
		const names = (them: readonly { id: string; name: string; kind?: SpaceMemberKind }[]) =>
			them.map((member) => (
				<li key={member.id} className="set-mono">
					{[member.name, member.kind && KIND[member.kind]].filter(Boolean).join(" · ")}
				</li>
			));
		const detail = one.phone
			? "It can no longer open any desk. Pair it again to bring it back."
			: !one.lost
				? stays.length > 0
					? "Desks and phones it added stay."
					: "It leaves every desk and phone. Add it again to bring it back."
				: read === null
					? "Checking what it added…"
					: also.length === 0
						? `It added nothing else, so only ${one.name} goes`
						: "Also removes what it added, and whatever those added";
		return (
			<section key={one.key} className="set-callout" aria-label={`Remove ${one.name}`}>
				<div className="set-row set-ask">
					<RowText title={one.lost ? `Remove ${one.name} as lost or compromised?` : `Remove ${one.name} from ${space}?`} detail={detail} />
					<span className="set-end">
						<button type="button" className="set-key set-key-inline" onClick={() => setAsking(null)}>
							Cancel
						</button>
						<DangerButton disabled={busy || (one.lost && read === null)} onClick={() => void run(() => removeFromSpace(one.id, one.key, one.lost))}>
							{also.length > 0 ? `Remove all ${also.length + 1}` : "Remove"}
						</DangerButton>
					</span>
				</div>
				{tags.status && (tags.relay === one.id || also.some(d => d.id === tags.relay)) && <RelayLoss status={tags.status} name={said(tags.relay ?? one.id)} said={said} />}
				{also.length > 0 && (
					<ul className="set-list" aria-label={`Removed with ${one.name}`}>
						{names(also)}
					</ul>
				)}
				{one.lost && stays.length > 0 && (
					<>
						<Row title={`Stays in ${space}`} />
						<ul className="set-list" aria-label={`Stays in ${space}`}>
							{names(stays)}
						</ul>
					</>
				)}
			</section>
		);
	};

	/**
	 * How a desk leaves, asked first where both ways are open: from the
	 * Space, or as lost or compromised. Each goes on to its own confirmation.
	 */
	const leaving = (desk: ListedDesk, name: string): ReactNode => {
		const ask = (lost: boolean) => askRemoval({ id: desk.deskId, key: desk.key, name, lost, phone: false });
		return (
			<section key={desk.key} className="set-callout" aria-label={`Remove ${name}`}>
				<div className="set-row set-ask">
					<RowText title={`Remove ${name}?`} detail="Choose how it leaves." />
					<span className="set-end">
						<TextKey onClick={() => setChoosing(null)}>Cancel</TextKey>
					</span>
				</div>
				<OpenRow title={`Remove from ${space}`} detail="It leaves every desk and phone. Add it again to bring it back." onOpen={() => ask(false)} />
				<OpenRow title="Remove as lost or compromised" detail="Also removes what it added, and whatever those added" onOpen={() => ask(true)} />
			</section>
		);
	};

	/**
	 * A desk: its state, name and kind, and one quiet line, its roles or its
	 * state; the chevron at the right opens the rest under it, set in on the
	 * tree line. A desk that needs the person says so on that line, in a few
	 * words, open or closed, so the line does not move as it opens; the whole
	 * sentence is inside.
	 */
	const deskRow = (desk: ListedDesk): ReactNode => {
		// No seat: nothing of this computer's own desk is read or changed from this row.
		const id = seatOf(desk);
		const name = nameOf(desk);
		const link = linkOf(desk);
		if (asking?.key === desk.key && asking.id === desk.deskId) return removal(asking);
		if (choosing === desk.key) return leaving(desk, name);
		if (renaming === desk.key && link)
			return <RenameRow key={desk.key} initial={link.name} busy={busy} onSave={(next) => void run(() => renameDesk(desk.deskId, desk.key, next))} onCancel={() => setRenaming(null)} />;
		// Only a desktop's window opens the other members, so only there does its way to one say why it is offline.
		const state = desk.state === "offline" && desktop && !desk.self ? offlineAs(id === null ? undefined : desks.find((one) => one.id === id), !named(desk)) : (STATE[desk.state] ?? STATE.offline);
		const kind = memberKind(list, desk);
		const settings = id === null ? undefined : tags.values[id];
		const error = id === null ? undefined : tags.errors[id];
		const cacheKey = identityOf(desk);
		const open = opened.has(cacheKey);
		const opens = id !== null && desks.some((one) => one.id === id && one.kind === "remote" && one.state !== "revoked" && one.state !== "outdated") && id !== activeDeskId();
		const roles = id !== null && Boolean(settings || tags.relay === desk.deskId || error);
		const works = working && kind !== "phone";
		const activity = working && id !== null && workSeats.has(id);
		const has = roles || works || opens || Boolean(link) || activity || !desk.self;
		const word = computerWord();
		const own = desk.self && word !== "this browser" ? word : name;
		const failed = error ? { words: settings ? "Couldn't change its roles" : "Couldn't read its roles", tone: "danger" as const } : undefined;
		// One signal a line: a state that already needs the person keeps its own words.
		const note = state.tone ? undefined : (failed ?? notes[cacheKey] ?? undefined);
		const panel = `desk-${desk.key.slice(0, 12).replace(/[^A-Za-z0-9_-]/g, "")}-${list.desks.indexOf(desk)}`;
		const lead = [sharedId(desk) ? keyCode(desk.key) : desk.name !== name ? desk.name : undefined, note?.words ?? (desk.state === "offline" && id !== null && state !== REFUSED && state !== WAITING && tags.status?.revision ? "Unavailable. Open it on its own network, or pair it again." : state.detail)].filter(Boolean).join(" · ");
		const labels = settings && !note ? [settings.teammates && "Teammates", settings.computers && "Computers", tags.relay === desk.deskId && "Relay"].filter(Boolean) : [];
		return (
			<Fragment key={desk.key}>
				<Row
					glyph={<Glyph state={state.glyph} label={state.label} />}
					title={name}
					tag={desk.self ? ComputerWord() : kind && KIND[kind]}
					detail={lead === "" && labels.length === 0 ? undefined : <>{lead}{labels.length > 0 && <span className="desk-tags">{labels.map((label) => <span key={String(label)} className="set-tag">{label}</span>)}</span>}</>}
					tip={[desk.name, desk.state === "needsUpdate" ? OUTDATED : state.label, keyCode(desk.key)].join(" · ")}
					tone={note?.tone ?? state.tone}
				>
					{has && (
						<button type="button" className="set-more set-caret" aria-expanded={open} aria-controls={panel} aria-label={`${roles ? "Roles" : "Settings"} for ${name}`} onClick={() => toggle(cacheKey)}>
							<ChevronRightIcon />
						</button>
					)}
				</Row>
				{has && (
					<div id={panel} className="set-disclosed" hidden={!open}>
						{open && roles && id !== null && <RoleRows said={said} desks={list.desks.map(d => d.deskId)} tags={tags} on={id} deskId={desk.deskId} memberKey={desk.key} name={own} />}
						{/* Keyed by the admission, not the row's key: a desk removed and admitted again under the same key, in one update, starts from what this admission said, never the last one's. */}
						{works && <DeskWorkRow key={cacheKey} deskId={cacheKey} on={openable(desk) ? id : null} name={own} kind={kind} state={desk.state} open={open} onNote={noteOf(cacheKey)} />}
						{open && opens && (
							<Row kid title={`Open ${name}`} detail={`Switches this window to ${name}.`}>
								<TextKey label={`Open ${name}`} onClick={() => id !== null && openOnDesk(id, {})}>Open</TextKey>
							</Row>
						)}
						{open && link && (
							<Row kid title={`Rename ${name}`} detail="The name this desk calls it by.">
								<TextKey label={`Rename ${name}`} onClick={() => setRenaming(desk.key)}>Rename…</TextKey>
							</Row>
						)}
						{open && activity && id !== null && <DeskActivityRow on={id} name={own} />}
						{open && !desk.self && (
							<div className="set-row set-parted" data-kid="">
								<RowText title={`Remove ${name}`} detail={`From ${space}, or as lost or compromised.`} />
								<span className="set-end">
									<TextKey danger label={`Remove ${name}…`} onClick={() => { setRefusal(null); setRenaming(null); setChoosing(desk.key); }}>Remove…</TextKey>
								</span>
							</div>
						)}
					</div>
				)}
			</Fragment>
		);
	};

	// What needs the person stands first, then this computer; nothing else moves a row.
	const rank = (desk: ListedDesk) => (desk.state === "needsUpdate" ? 0 : desk.self ? 1 : 2);
	const ordered = [...list.desks].sort((a, b) => rank(a) - rank(b));

	const newest = [...list.log].sort((a, b) => b.ts - a.ts);
	const sentence = (entry: SpaceLogEntry, passive = false): string => {
		const who = said(entry.signer);
		const what = said(entry.subject.id, entry.subject.key);
		const own = entry.signer === entry.subject.id;
		if (entry.type === "setting" && entry.subject.id === "space-relay-v1") return `${who} changed the Relay`;
		if (entry.type === "setting") return `${who} changed cross-desk communications`;
		if (entry.type === "remove") return own ? `${what} left${passive ? ` ${space}` : ""}` : passive ? `${what} was removed from ${space} by ${who}` : `${who} removed ${what}`;
		if (own) return `${what} created ${space}`;
		return passive ? `${what} was added to ${space} by ${who}` : `${who} added ${what}`;
	};
	/** A setting's line is about the Space, so it has no member's key to show. */
	const codeOf = (entry: SpaceLogEntry) => (entry.type === "setting" ? undefined : keyCode(entry.subject.key));
	// Someone else's admission or removal, not yet seen at this window.
	const unseen = newest.filter((entry) => entry.type !== "setting" && entry.signer !== self?.deskId && !seen.includes(entryKey(entry)));
	const dismiss = () => {
		const keys = newest.map(entryKey);
		setSeen(keys);
		try {
			localStorage.setItem(SEEN + list.space.id, JSON.stringify(keys));
		} catch {
			// Private mode: seen for this session.
		}
	};
	const first = unseen[0];
	const shownLog = earlier ? newest : newest.slice(0, 8);

	// Home's row stands under the desk that is Home, and first until it has said which.
	const homeRow = desktop && (hasServer || hadServer) && <SpaceHome key={`home-${list.space.id}`} list={list} desks={desks} nameOf={nameOf} />;


	return (
		<>
			<Group title="Desks" count={list.desks.length}>
				{lead}
				<BringTogether space={space} standing={[...list.desks.map((desk) => desk.deskId), "|", ...links.map((link) => link.deskId), "|", ...desks.map((desk) => `${desk.id}:${desk.state ?? ""}`)].join(",")} />
				{first && (
					<Row
						title={sentence(first, true)}
						tag={codeOf(first)}
						detail={[whenWords(first.ts), unseen.length > 1 ? `${count(unseen.length - 1, "more change")} below` : undefined].filter(Boolean).join(" · ")}
					>
						<TextKey label="Dismiss this change" onClick={dismiss}>
							Dismiss
						</TextKey>
					</Row>
				)}
				{homeRow}
				{ordered.flatMap((desk) => [deskRow(desk), seated(desk).map((seat) => <PendingMove key={`pending-${desk.key}`} source={seat} list={list} />)])}
				{after}
				<AddRow label="Add a desk" onAdd={onAddDesk} />
				{note && <Footnote tone="accent">{note}</Footnote>}
			</Group>
			{phones({
				space,
				phones: list.devices,
				asking: (phone) => (asking?.key === phone.key && asking.id === phone.id ? removal(asking) : null),
				onRemove: (phone) => askRemoval({ id: phone.id, key: phone.key, name: phone.name, lost: false, phone: true }),
			})}
			<Group title={space} action={options}>
				{spaceLead}
				<SwitchRow
					title="Allow cross-desk communications"
					detail={list.comms ? `Teammates message across every desk in ${space}` : "Nothing in or out"}
					label={`Allow cross-desk communications in ${space}`}
					checked={list.comms}
					disabled={busy}
					onChange={(on) => void run(() => setSpaceComms(on))}
				/>
				{newest[0] && (
					<Row title="Recent changes" detail={`${sentence(newest[0])} · ${whenWords(newest[0].ts)}`}>
						<Value mono>{newest.length}</Value>
						<TextKey label="Show recent changes" onClick={() => setChanges(true)}>
							Show
						</TextKey>
					</Row>
				)}
				{changes && (
					<ReadSheet label="Recent changes" lead={`in ${space}`} onClose={() => { setChanges(false); setEarlier(false); }}>
						{shownLog.map((entry) => (
							<SheetEntry key={entryKey(entry)} says="first" first={sentence(entry)} second={codeOf(entry)} when={whenWords(entry.ts)} />
						))}
						{!earlier && newest.length > shownLog.length && (
							<Row title={count(newest.length - shownLog.length, "earlier change")}>
								<TextKey onClick={() => setEarlier(true)}>Show</TextKey>
							</Row>
						)}
					</ReadSheet>
				)}
			</Group>
			{refusal !== null && <Refusal message={refusal} />}
		</>
	);
}

/**
 * The desks this computer linked and paired before the Space kept a member
 * list, made members together after the person has read what each is
 * granted: one desk is asked as any added desk is, several as one card. Where
 * a linked desk keeps the list already and this one has none, there is
 * nothing to agree to here, and the row says where this desk is added from.
 * Asked again whenever `standing` moves (who is in the Space, who is linked,
 * what this window can open), since any of those can end the offer or make
 * one.
 */
export function BringTogether({ space, standing }: { space: string; standing: string }) {
	const [offered, setOffered] = useState<{ standing: string; offer: SpaceOffer } | null>(null);
	const [busy, setBusy] = useState(false);
	const [refusal, setRefusal] = useState<string | null>(null);
	useEffect(() => {
		let active = true;
		void convertible().then((offer) => {
			if (active) setOffered({ standing, offer });
		});
		return () => {
			active = false;
		};
	}, [standing]);
	// An answer from before the last move offers nothing.
	const offer = offered?.standing === standing ? offered.offer : null;
	if (!offer) return null;
	if (offer.addFrom !== undefined)
		return <Row glyph={<Glyph state="warn" />} title={`Add this desk from ${shortDeskName(offer.addFrom)}`} detail={`${space} was brought together there`} tone="warn" />;
	const [only, ...rest] = offer.desks;
	if (!only) return null;
	const bring = async () => {
		setRefusal(null);
		setBusy(true);
		try {
			await convertSpace(offer.preview);
			setOffered(null);
		} catch (error) {
			setRefusal(error instanceof Error ? error.message : String(error));
			setOffered({ standing, offer: await convertible() });
		} finally {
			setBusy(false);
		}
	};
	const grant = (kind: SpaceMemberKind | undefined) => (kind === "desktop" || kind === "server" ? grantWords(kind, space) : undefined);
	const alone = rest.length === 0 && (only.kind === "desktop" || only.kind === "server");
	const title = alone ? `Add ${shortDeskName(only.name)} to ${space} as a ${only.kind}?` : `Bring ${space} together`;
	return (
		<section className="set-callout" aria-label={alone ? `Add ${shortDeskName(only.name)} to ${space}` : title}>
			<div className="set-row set-ask">
				<Glyph state="warn" />
				<RowText title={title} detail={alone ? grant(only.kind) : `${count(offer.desks.length, "linked desk")} not in ${space} yet`} />
				<span className="set-end">
					<PrimaryButton disabled={busy} onClick={() => void bring()}>
						{alone ? "Add" : "Bring together"}
					</PrimaryButton>
				</span>
			</div>
			{offer.desks.some((desk) => desk.kind === "desktop") && <Footnote>{OWNER_NOTICE}</Footnote>}
			{!alone && offer.desks.map((desk) => <Row key={desk.id} title={shortDeskName(desk.name)} tag={desk.kind && KIND[desk.kind]} detail={grant(desk.kind)} />)}
			{refusal !== null && <Refusal message={refusal} />}
		</section>
	);
}

/**
 * A linked desk's name, being changed: what this computer's desk calls it
 * everywhere. Saved empty, it goes by its own name again. Enter saves, Esc
 * keeps the name it had.
 */
export function RenameRow({ initial, space = false, busy, onSave, onCancel }: { initial: string; space?: boolean; busy: boolean; onSave(name: string): void; onCancel(): void }) {
	const [name, setName] = useState(initial);
	return (
		<form
			className="set-row set-rename"
			onSubmit={(event) => {
				event.preventDefault();
				onSave(name);
			}}
		>
			<input
				className="field min-w-0 flex-1"
				aria-label={space ? "Space name" : `Name for ${initial}`}
				maxLength={space ? 48 : 40}
				autoComplete="off"
				spellCheck={false}
				// biome-ignore lint/a11y/noAutofocus: the field opens on a press of Rename, which wants a name typed next.
				autoFocus
				value={name}
				onChange={(event) => setName(event.target.value)}
				onKeyDown={(event) => {
					if (event.key === "Escape") onCancel();
				}}
			/>
			<span className="set-end">
				<TextKey onClick={onCancel}>Cancel</TextKey>
				<PrimaryButton type="submit" disabled={busy || (space && !name.trim())}>
					Save
				</PrimaryButton>
			</span>
		</form>
	);
}
