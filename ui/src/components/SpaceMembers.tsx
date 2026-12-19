import { RelayLoss, RoleRows, useDeskTags } from "./DeskTags";
import { Fragment, type ReactNode, useEffect, useRef, useState } from "react";
import { PendingMove } from "./MoveTeammate";
import type { SpacePhones } from "./Phones";
import { activeDeskId, type Desk } from "../desks";
import { matchesLink, renameDesk, shortDeskName } from "../deskLinks";
import type { DeskLink, SpaceLogEntry, SpaceMemberKind } from "../generated/contract";
import { memberKind, removedWith, removeFromSpace, setSpaceComms, type SpaceList, type SpaceRemovalRead, memberSeat } from "../spaces";
import { Refusal } from "../ui/Refusal";
import { DeskActiveOps, DeskActivityRow, DeskWorkRow, useDeskWorkSeats } from "./ComputerAccess";
import { HostedRows, useSpaceComputers } from "./SpaceMachines";
import { openOnDesk } from "../useNavigation";
import { clockTime, computerWord, ComputerWord, count, shortDate } from "./settings/format";
import { Group } from "./settings/Group";
import { ReadSheet, SheetEntry } from "./settings/ReadSheet";
import { DangerButton, Glyph, OpenRow, PrimaryButton, Row, RowText, SwitchRow, TextKey } from "./settings/Rows";
import { SettingsPage } from "./settings/Page";
import { cachedRoster, useBackgroundRosters } from "../deskWatch";

export type NewServer = { id: string; key: string; space: string; expires: number };

type ListedDesk = SpaceList["desks"][number];

function isMemberOutdated(member: ListedDesk, windowDesk: Desk | undefined): boolean {
	return member.state === "needsUpdate" || windowDesk?.outdated === true || windowDesk?.needsUpdate === true || windowDesk?.state === "outdated";
}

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

/** Navigation is keyed by admission, so a replacement cannot inherit an open action. */
export function SpaceMembers({ list, desks, links, main, advanced, newServer }: {
	newServer: NewServer | null;
	list: SpaceList;
	desks: readonly Desk[];
	links: readonly DeskLink[];
	main(rows: ReactNode, members: SpacePhones): ReactNode;
	advanced: ((sharing: ReactNode, history: ReactNode) => ReactNode) | undefined;
}) {
	const space = list.space.name;
	const self = list.desks.find((desk) => desk.self);
	const rosters = useBackgroundRosters();
	const [selected, setSelected] = useState<string | null>(null);
	const [asking, setAsking] = useState<Asking | null>(null);
	const [read, setRead] = useState<SpaceRemovalRead | null>(null);
	const wanted = useRef<Asking | null>(null);
	const [renaming, setRenaming] = useState<string | null>(null);
	const [busy, setBusy] = useState(false);
	const [refusal, setRefusal] = useState<string | null>(null);
	const [changes, setChanges] = useState(false);
	const [earlier, setEarlier] = useState(false);
	/** The desk asked how it leaves: from the Space, or as lost or compromised. */
	const [choosing, setChoosing] = useState<string | null>(null);
	/* Teammates on other desks can work on a desk only where there is another desk. */
	const working = list.desks.length > 1;
	const across = list.desks.length > 1 || list.records.some((record) => record.type === "desk" && record.subject.key !== self?.key);
	const hosts = useSpaceComputers(across ? list : null, desks);
	/* The window seat a member is opened through, bound by its id and key (memberSeat): none for a member whose id
	 * another shares, for one that names itself "local", or for one whose id a desk under another key holds here. */
	const seatOf = (desk: ListedDesk) => memberSeat(list.desks, desk, desks);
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
	// Only a server just approved here is eligible. Never replace an existing
	// route or a deliberate clear, or retry an offer on a different admission.
	const attempted = useRef<NewServer | null>(null);
	useEffect(() => {
		if (!newServer || attempted.current === newServer || newServer.space !== list.space.id ||
			newServer.expires <= Date.now() || tags.busy || !tags.status) return;
		const member = list.desks.find(d => !d.self && d.deskId === newServer.id && d.key === newServer.key);
		if (member?.state !== "inSpace" || memberKind(list, member) !== "server") return;
		const seat = memberSeat(list.desks, member, desks);
		const data = seat && tags.values[seat];
		if (!seat || !data) return;
		attempted.current = newServer;
		if (tags.status.revision === null && !tags.relay && data.relayCapable && data.spaceRelay?.base?.startsWith("https://")) {
			void tags.setRelay(seat, member.deskId, member.key, false);
		}
	}, [newServer, list, desks, tags]);
	const back = () => {
		setSelected(null);
		setRenaming(null);
		setAsking(null);
		setChoosing(null);
		setRefusal(null);
		wanted.current = null;
	};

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
		const ambiguous = one.phone
			? list.devices.some(device => device.key !== one.key && (device.name === one.name || device.id === one.id))
			: list.desks.some(desk => desk.key !== one.key && (nameOf(desk) === one.name || desk.deskId === one.id));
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
					<RowText title={one.lost ? `Remove ${one.name} as lost or stolen?` : `Remove ${one.name} from ${space}?`} detail={detail} />
					<span className="set-end">
						<button type="button" className="set-key set-key-inline" onClick={() => setAsking(null)}>
							Cancel
						</button>
						<DangerButton disabled={busy || (one.lost && read === null)} onClick={() => void run(() => removeFromSpace(one.id, one.key, one.lost))}>
							{also.length > 0 ? `Remove all ${also.length + 1}` : "Remove"}
						</DangerButton>
					</span>
				</div>
				{ambiguous && <Row title="Check device code" detail={`Match ${keyCode(one.key)} in Recent Space changes before removing this device.`} />}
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
				<OpenRow title="Remove normally" detail="It leaves every desk and phone. Add it again to bring it back." onOpen={() => ask(false)} />
				<OpenRow title="This device was lost or stolen" detail="Also removes what it added, and whatever those added" onOpen={() => ask(true)} />
			</section>
		);
	};

	const stateOf = (desk: ListedDesk) => {
		const seat = seatOf(desk);
		const target = desks.find((one) => one.id === seat);
		return isMemberOutdated(desk, target) ? "needsUpdate" : desk.state;
	};
	const deskRow = (desk: ListedDesk) => {
		const id = seatOf(desk);
		const name = nameOf(desk);
		const kind = memberKind(list, desk);
		const data = id ? tags.values[id] : undefined;
		const team = id ? rosters[id] ?? cachedRoster(id) : undefined;
		const state = stateOf(desk);
		const outdated = state === "needsUpdate";
		const offline = state === "offline";
		const serving = tags.relay === desk.deskId && tags.status?.registered;
		const error = id && tags.errors[id];
		const summary = [
			kind === "server" ? "Always on" : team ? count(team.length, "teammate") : data?.teammates ? "Hosts teammates" : "",
			serving ? "Keeps your phone connected away from home" : data?.computers ? "Runs virtual computers" : "",
		].filter(Boolean).join(" · ");
		return <Fragment key={identityOf(desk)}>
			<OpenRow title={name} tag={desk.self ? ComputerWord() : kind && KIND[kind]}
				glyph={<Glyph state={outdated ? "warn" : offline ? "off" : "on"} label={outdated ? "Needs update" : offline ? "Offline" : "Online"} />}
				detail={outdated ? `Update Hotline on ${name}` : offline ? "Offline" : error ? "Couldn’t read its roles" : summary || "Online"}
				label={`Settings for ${name}`} tone={outdated ? "warn" : error && !offline ? "danger" : undefined} onOpen={() => setSelected(identityOf(desk))} />
			{id && <PendingMove source={id} list={list} />}
		</Fragment>;
	};

	const desk = list.desks.find((one) => identityOf(one) === selected);
	if (desk && !advanced) {
		const id = seatOf(desk);
		const name = nameOf(desk);
		const link = linkOf(desk);
		const kind = memberKind(list, desk);
		const state = stateOf(desk);
		const live = state === "inSpace";
		const label = live ? "Online" : state === "offline" ? "Offline" : "Needs update";
		const own = desk.self && computerWord() !== "this browser" ? computerWord() : name;
		const activity = working && id !== null && workSeats.has(id);
		const opens = id !== null && openable(desk) && !desk.self && id !== activeDeskId();
		return <SettingsPage key={selected} title={name} back={{ label: space, onBack: back }}
			meta={<>{kind && KIND[kind]} · <span data-tone={live ? "accent" : state === "needsUpdate" ? "warn" : undefined}>{label}</span></>}
			actions={<>
				{link && renaming !== desk.key && <TextKey label={`Rename ${name}`} onClick={() => setRenaming(desk.key)}>Rename</TextKey>}
				{opens && <TextKey label={`Open ${name}`} onClick={() => openOnDesk(id, {})}>Open desk</TextKey>}
			</>}>
			{renaming === desk.key && link && <RenameRow initial={link.name} busy={busy} onSave={(next) => void run(() => renameDesk(desk.deskId, desk.key, next))} onCancel={() => setRenaming(null)} />}
			{!live && <section className="set-callout"><Row title={state === "offline" ? `${name} is offline` : `Update Hotline on ${name}`}
				detail={state === "offline" ? "Settings will be available when it reconnects." : "Install the latest version to manage this desk."} tone="warn" /></section>}
			{(id && (tags.values[id] || tags.errors[id] || tags.relay === desk.deskId) || across && hosts.snapshot?.local.view.hosted.length) ?
				<Group title={`What ${name} does`}>
					{id && <RoleRows said={said} desks={list.desks.map(d => d.deskId)} server={kind === "server"} tags={tags} on={id} deskId={desk.deskId} memberKey={desk.key} name={own} />}
					{across && <HostedRows hosts={hosts} deskId={desk.deskId} where={own} />}
				</Group> : null}
			{working && kind !== "phone" && <Group title="When teammates from other desks work here">
				<DeskWorkRow key={selected} deskId={identityOf(desk)} on={openable(desk) ? id : null} name={own} kind={kind} state={state} />
			</Group>}
			{(activity || !desk.self) && <Group title={desk.self ? "Activity" : "Activity & removal"}>
				{activity && <><DeskActiveOps on={id} name={own} /><DeskActivityRow on={id} name={own} /></>}
				{!desk.self && (asking?.key === desk.key && asking.id === desk.deskId ? removal(asking) : choosing === desk.key ? leaving(desk, name) :
					<Row title={`Remove ${name}`} detail={`Disconnect it from ${space}, or mark it as lost or stolen.`}>
						<TextKey danger label={`Remove ${name} from ${space}`} onClick={() => { setRefusal(null); setChoosing(desk.key); }}>Remove…</TextKey>
					</Row>)}
			</Group>}
			{refusal && <Refusal message={refusal} />}
		</SettingsPage>;
	}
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
	const shownLog = earlier ? newest : newest.slice(0, 8);
	if (advanced) return advanced(
		<>
			<SwitchRow title="Teammates message across desks" detail={list.comms ? `Teammates in ${space} can hand work off to each other.` : "Nothing in or out"}
				checked={list.comms} disabled={busy} onChange={(on) => void run(() => setSpaceComms(on))} />
			{refusal && <Refusal message={refusal} />}
		</>,
		<>
			<OpenRow title="Recent Space changes" detail={newest[0] && `${sentence(newest[0])} · ${whenWords(newest[0].ts)}`}
				value={newest.length} onOpen={() => setChanges(true)} />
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
		</>
	);
	return main(<>
		{list.desks.map(deskRow)}
		{refusal && <Refusal message={refusal} />}
	</>, {
				space,
				phones: list.devices,
				asking: (phone) => (asking?.key === phone.key && asking.id === phone.id ? removal(asking) : null),
				onRemove: (phone) => askRemoval({ id: phone.id, key: phone.key, name: phone.name, lost: false, phone: true }),
	});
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
					if (event.key === "Escape") { event.stopPropagation(); onCancel(); }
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
