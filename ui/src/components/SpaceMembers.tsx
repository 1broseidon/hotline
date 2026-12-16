import { TagRows, useDeskTags } from "./DeskTags";
import { OWNER_NOTICE } from "./WorkConsent";
import { Fragment, type ReactNode, useEffect, useRef, useState } from "react";
import { type HomeRow, SpaceHome } from "./SpaceHome";
import type { SpacePhones } from "./Phones";
import { activeDeskId, type Desk } from "../desks";
import { OUTDATED, renameDesk, shortDeskName } from "../deskLinks";
import type { DeskLink, SpaceLogEntry, SpaceMemberKind } from "../generated/contract";
import { convertible, convertSpace, memberKind, removedWith, removeFromSpace, setSpaceComms, type SpaceList, type SpaceOffer, type SpaceRemovalRead, windowDeskId } from "../spaces";
import { Refusal } from "../ui/Refusal";
import { DeskActivityRows, DeskWorkRow, useDeskWorkSeats } from "./ComputerAccess";
import type { MenuEntry } from "../ui/Menu";
import { openOnDesk } from "../useNavigation";
import { clockTime, computerWord, ComputerWord, count, shortDate } from "./settings/format";
import { Group } from "./settings/Group";
import { AddRow, DangerButton, Footnote, Glyph, type GlyphState, MoreKey, PrimaryButton, Row, RowText, SwitchRow, TextKey, Value } from "./settings/Rows";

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

/** A row's three states, one signal each: connected says nothing more. */
const STATE: Record<ListedDesk["state"], { glyph: GlyphState; label: string; detail?: string; tone?: "warn" }> = {
	inSpace: { glyph: "on", label: "Connected" },
	offline: { glyph: "off", label: "Offline", detail: "Offline" },
	needsUpdate: { glyph: "warn", label: "Needs update", detail: "Needs update", tone: "warn" },
};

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
	/** The desk that is Home, once the Home row under it has read which. */
	const [homeIs, setHome] = useState<HomeRow | null>(null);
	const home = homeIs?.desk ?? null;
	/** The desk whose Recent activity is open under its row. */
	const [activityOf, setActivityOf] = useState<string | null>(null);
	/* Teammates on other desks can work on a desk only where there is another desk. */
	const working = list.desks.length > 1;
	const sharedId = (desk: ListedDesk) => list.desks.some((other) => other.deskId === desk.deskId && other.key !== desk.key);
	const openable = (desk: ListedDesk) => !sharedId(desk) && desks.some((one) => one.id === windowDeskId(desk) && one.state !== "revoked" && one.state !== "outdated");
	const workSeats = useDeskWorkSeats(working ? list.desks.filter(openable).map(windowDeskId) : []);

	const identityOf = (desk: ListedDesk) => JSON.stringify([list.space.id, desk.deskId, desk.key, list.records.filter((r) => r.subject.key === desk.key && (r.type === "desk" || r.type === "remove")).map((r) => r.sig).sort()]);
	const tags = useDeskTags(list.desks.filter((desk) => openable(desk) && desk.state === "inSpace").map((desk) => [windowDeskId(desk), identityOf(desk)]));
	const [expanded, setExpanded] = useState<string | null>(null);

	const run = async (action: () => Promise<void>) => {
		setRefusal(null);
		setBusy(true);
		try {
			await action();
			setAsking(null);
			setRenaming(null);
		} catch (error) {
			setRefusal(error instanceof Error ? error.message : String(error));
		} finally {
			setBusy(false);
		}
	};

	const linkOf = (desk: ListedDesk) => sharedId(desk) ? undefined : links.find((link) => link.deskId === desk.deskId);
	const nameOf = (desk: ListedDesk) => (desk.self ? undefined : linkOf(desk)?.name) ?? shortDeskName(desk.name);
	/** A member by the name this desk says, else the name its record gave it, else its key. */
	const said = (id: string, key?: string): string => {
		const desk = list.desks.find((one) => one.deskId === id);
		if (desk) return nameOf(desk);
		const named = list.devices.find((one) => one.id === id)?.name ?? list.records.findLast((record) => record.subject.id === id && record.subject.name)?.subject.name;
		return named ?? (key ? keyCode(key) : "A desk no longer here");
	};

	const askRemoval = (next: Asking) => {
		setRefusal(null);
		setRenaming(null);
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

	const deskRow = (desk: ListedDesk): ReactNode => {
		const id = windowDeskId(desk);
		const name = nameOf(desk);
		const link = linkOf(desk);
		if (asking?.key === desk.key && asking.id === desk.deskId) return removal(asking);
		if (renaming === desk.deskId && link)
			return <RenameRow key={desk.key} initial={link.name} busy={busy} onSave={(next) => void run(() => renameDesk(desk.deskId, next))} onCancel={() => setRenaming(null)} />;
		const state = STATE[desk.state] ?? STATE.offline;
		const kind = memberKind(list, desk);
		const settings = tags.values[id];
		const opened = expanded === identityOf(desk);
		const opens = !sharedId(desk) && desks.some((one) => one.id === id && one.kind === "remote" && one.state !== "revoked" && one.state !== "outdated") && id !== activeDeskId();
		const entries: MenuEntry[] = [];
		if (opens) entries.push({ kind: "item", id: "open", text: "Open", onSelect: () => openOnDesk(id, {}) });
		if (link) entries.push({ kind: "item", id: "rename", text: "Rename…", onSelect: () => setRenaming(desk.deskId) });
		if (working && workSeats.has(id)) {
			const open = activityOf === desk.deskId;
			entries.push({ kind: "item", id: "activity", text: open ? "Hide recent activity" : "Recent activity", onSelect: () => setActivityOf(open ? null : desk.deskId) });
		}
		// Home is moved from the row of the desk that is Home.
		const move = desk.deskId === home ? homeIs?.entry : undefined;
		if (move) entries.push({ kind: "item", id: "home", text: move.text, disabled: move.disabled, onSelect: move.open });
		if (!desk.self) {
			if (entries.length > 0) entries.push({ kind: "rule" });
			const ask = (lost: boolean) => askRemoval({ id: desk.deskId, key: desk.key, name, lost, phone: false });
			entries.push({ kind: "item", id: "remove", text: `Remove from ${space}…`, danger: true, onSelect: () => ask(false) });
			entries.push({ kind: "item", id: "remove-lost", text: "Remove as lost or compromised…", danger: true, onSelect: () => ask(true) });
		}
		return (
			<Row
				key={desk.key}
				glyph={<Glyph state={state.glyph} label={state.label} />}
				title={name}
				tag={[desk.self ? ComputerWord() : kind && KIND[kind], desk.deskId === home ? "Home" : undefined].filter(Boolean).join(" · ")}
				detail={<>{[sharedId(desk) ? keyCode(desk.key) : desk.name !== name ? desk.name : undefined, state.detail].filter(Boolean).join(" · ")}{settings && <span className="desk-tags">{[settings.teammates && "Teammates", settings.computers && "Computers", tags.relay === desk.deskId && "Relay"].filter(Boolean).map((label) => <span key={String(label)} className="set-tag">{label}</span>)}</span>}</>}
				tip={[desk.name, desk.state === "needsUpdate" ? OUTDATED : state.label, keyCode(desk.key)].join(" · ")}
				tone={state.tone}
			>
				{settings && <TextKey expanded={opened} label={`Tags for ${name}`} onClick={() => setExpanded(opened ? null : identityOf(desk))}>{opened ? "Hide" : "Tags"}</TextKey>}
				{entries.length > 0 && <MoreKey label={`More for ${name}`} entries={entries} />}
			</Row>
		);
	};

	/**
	 * Under a desk: whether teammates on other desks can work there, set on
	 * that desk from here, and its Recent activity when its menu opened it.
	 * A desk being removed or renamed in place has only that row.
	 */
	const workRows = (desk: ListedDesk): ReactNode => {
		const kind = memberKind(list, desk);
		if (kind === "phone" || (asking?.key === desk.key && asking.id === desk.deskId) || renaming === desk.deskId) return null;
		const id = windowDeskId(desk);
		const word = computerWord();
		const name = desk.self && word !== "this browser" ? word : nameOf(desk);
		// A new key or a fresh admission never inherits an offline value.
		const cacheKey = identityOf(desk);
		if (tags.values[id] && expanded !== cacheKey && activityOf !== desk.deskId) return null;
		return (
			<Fragment key={cacheKey}>
				{expanded === cacheKey && <TagRows tags={tags} on={id} deskId={desk.deskId} memberKey={desk.key} name={name} />}
				{working && <DeskWorkRow deskId={cacheKey} on={openable(desk) ? id : null} name={name} kind={kind} state={desk.state} />}
				{activityOf === desk.deskId && workSeats.has(id) && <DeskActivityRows on={id} name={name} onHide={() => setActivityOf(null)} />}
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
	const homeRow = desktop && (hasServer || hadServer) && <SpaceHome key={`home-${list.space.id}`} list={list} desks={desks} nameOf={nameOf} onHome={setHome} />;
	const homeListed = ordered.some((desk) => desk.deskId === home);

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
				{/* One list, so Home's row keeps what it is doing as it moves under its desk. */}
				{[!homeListed && homeRow, ...ordered.flatMap((desk) => [deskRow(desk), desk.deskId === home && homeRow, workRows(desk)])]}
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
				{newest.length > 0 && (
					<Row title="Recent changes" detail={changes || !newest[0] ? undefined : `${sentence(newest[0])} · ${whenWords(newest[0].ts)}`}>
						<Value mono>{newest.length}</Value>
						<TextKey label={`${changes ? "Hide" : "Show"} recent changes`} expanded={changes} onClick={() => setChanges(!changes)}>
							{changes ? "Hide" : "Show"}
						</TextKey>
					</Row>
				)}
				{changes && shownLog.map((entry) => (
					<Row key={entryKey(entry)} title={sentence(entry)} tag={codeOf(entry)}>
						<Value mono>{whenWords(entry.ts)}</Value>
					</Row>
				))}
				{changes && !earlier && newest.length > shownLog.length && (
					<Row title={count(newest.length - shownLog.length, "earlier change")}>
						<TextKey onClick={() => setEarlier(true)}>Show</TextKey>
					</Row>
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
