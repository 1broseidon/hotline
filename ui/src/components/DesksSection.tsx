import { OWNER_NOTICE } from "./WorkConsent";
import { Fragment, type ReactNode, useEffect, useState } from "react";
import { remoteKind } from "../deskWords";
import type { DeskTarget } from "../useNavigation";
import { ConnectionSection } from "./ConnectionSection";
import { forgetDesk } from "../native";
import { SettingsIcon } from "../icons";
import { LOCAL_DESK, useDesks, wireFor, type Desk } from "../desks";
import { type Calm, deskCalmKey, useCalmAll } from "../calm";
import { linkDesk, linkWords, matchesLink, OUTDATED, renameDesk, shortDeskName, unlinkDesk, useDeskLinks } from "../deskLinks";
import { bring, sameComputer, useComing } from "../coming";
import { memberSeat, refreshSpaces, useSpaceMembers, useSpaces, type Space } from "../spaces";
import { type NewServer, grantWords, RenameRow, SpaceMembers } from "./SpaceMembers";
import { ComingRows } from "./SpaceComing";
import { PairedDesktops, PhoneDetail, Phones, type SpacePhones } from "./Phones";
import { useRemoteAccess } from "./remoteAccess";
import type { DeskLink, LinkSpaces } from "../generated/contract";
import { HoldButton } from "../ui/HoldButton";
import { Refusal } from "../ui/Refusal";
import type { MenuEntry } from "../ui/Menu";
import { ComputerWord } from "./settings/format";
import { Group, type Scope } from "./settings/Group";
import { SettingsPage } from "./settings/Page";
import { DeviceMark, OpenRow, SwitchRow, ConfirmRow, Footnote, Glyph, type GlyphState, MoreKey, PrimaryButton, Row, RowText, TextKey, Value } from "./settings/Rows";

function linkSpaces(home?: Space, peer?: Space): LinkSpaces | null {
	if (!home || !peer || home.unverified || peer.unverified) return null;
	if (!home.ungrouped && !peer.ungrouped && home.id !== peer.id) return null;
	return { local: home.ungrouped ? null : home.id, peer: peer.ungrouped ? null : peer.id };
}

const SERVER_REACH = "If this server has a public address, it can keep your phone connected away from home automatically.";

type Confirmation =
	| { deskId: string; action: "review" }
	| { deskId: string; key: string | undefined; action: "server"; from: string; to: string }
	| { deskId: string; key: string; action: "bring"; space: string }
	| { deskId: string; action: "leave"; spaceId: string }
	| { deskId: string; key: string | undefined; action: "forget" | "unlink" }
	| { deskId: string; key: string | undefined; action: "link"; expected: LinkSpaces };

/**
 * Devices: every desk and phone, once. The desks this window reaches
 * (BRO-145) are this computer's, and the desks on
 * other computers it is paired with as owner, servers and desktop apps
 * alike. Forgetting one stops reaching it from here; that desk still lists
 * this computer until it is revoked there.
 *
 * Linking a desk (ADR 0003) is a separate, deliberate step: it lets this
 * computer's teammates and that desk's see and message each other, each
 * under its own grants. Either side can end it, and ending it ends it on
 * both. A linked desk goes by a short form of its own name, or by the one
 * the person gives it here, which this computer's desk says everywhere it
 * names that desk: the rail, the cards, the lines. Its own full name is
 * the first thing under it whenever it goes by another, so the real name is
 * always here to read; a name another desk goes by is refused by the desk.
 *
 * Where this computer's desk keeps a member list for its Space (spaces.ts),
 * the Space is drawn from that list instead (SpaceMembers.tsx), and only the
 * desks that are not in it keep the rows below, under Other desks, each with
 * the one way into the Space: pair it if this window has not, then add it,
 * after the person has read what its kind is granted.
 *
 * Phones are one list (Phones.tsx): the ones paired with this computer's
 * desk and the ones in the Space, a phone that is both on one row. The
 * desktop grants stay available for revocation under Advanced.
 */
export function DesksSection({ onAddDesk, review, onBack, advanced, onMain }: { advanced?: boolean; onMain?: () => void; onAddDesk(target?: DeskTarget): void; review?: string | undefined; scope?: Scope; onBack?: (() => void) | undefined }) {
	const desks = useDesks();
	const spaces = useSpaces();
	const spaceOf = (id: string) => spaces.find((space) => space.deskIds.includes(id));
	const home = spaceOf(LOCAL_DESK);
	const list = useSpaceMembers();
	const isMember = (id: string) => list?.desks.some((desk) => memberSeat(list.desks, desk, desks) === id) ?? false;
	const isMemberLink = (link: DeskLink) => list?.desks.some((desk) => !desk.self && matchesLink(link, desk.deskId, desk.key)) ?? false;
	const links = useDeskLinks();
	const { coming, phones: joinable } = useComing();
	const isComing = (desk: Desk) => coming.some((one) => sameComputer(one, desk));
	const [refusal, setRefusal] = useState<string | null>(null);
	const [confirming, setConfirming] = useState<Confirmation | null>(review ? { deskId: review, action: "review" } : null);
	const [newServer, setNewServer] = useState<NewServer | null>(null);
	/** What the last add to the Space came to, in a sentence. */
	const [added, setAdded] = useState<string | null>(null);
	// The owner connection can arrive after the pairing code. Ask once, only
	// after both desks have answered. A teammate link needs no second grant.
	useEffect(() => {
		if (confirming?.action !== "review") return;
		const { deskId } = confirming;
		const desk = desks.find((one) => one.id === deskId);
		if (links.some((link) => matchesLink(link, deskId, desk?.key)) || list?.desks.some((member) => memberSeat(list.desks, member, desks) === deskId)) {
			setConfirming(null);
			return;
		}
		const peer = spaces.find((space) => space.deskIds.includes(deskId));
		if (desk?.kind !== "remote" || desk.state !== "open" || !peer || peer.unverified || !home || home.unverified) return;
		if (!home.ungrouped && !peer.ungrouped && home.id !== peer.id && wireFor(deskId).can("serverStarter")) {
			setConfirming({ deskId, key: desk.key, action: "server", from: peer.id, to: home.id });
			return;
		}
		const expected = linkSpaces(home, peer);
		setConfirming(expected && { deskId, key: desk.key, action: "link", expected });
	}, [confirming, desks, home, links, list, spaces]);
	const [linking, setLinking] = useState<string | null>(null);
	const [renaming, setRenaming] = useState<DeskLink | null>(null);
	const editing = (link: DeskLink) => renaming?.deskId === link.deskId && renaming.key === link.key;
	/** The phone whose page is open, by its row's key (Phones.tsx). */
	const [phone, setPhone] = useState<string | null>(null);
	// Who is paired is this computer's to say, whichever desk is open.
	const remote = useRemoteAccess(desks.some((desk) => desk.id === LOCAL_DESK));
	/* Each desk and link read calmly (calm.ts): a blip changes no word, no dot and no place in
	 * the list; past the grace it reconnects, and only once it is away does it need the person. */
	const calms = useCalmAll([
		...desks.filter((desk) => desk.kind === "remote").map((desk) => ({ key: deskCalmKey(desk), up: desk.state === "open" })),
		...links.map((link) => ({ key: `link:${link.deskId}:${link.key}`, up: link.state === "connected" })),
	]);
	const calmOf = (desk: Desk): Calm => calms[deskCalmKey(desk)] ?? "up";
	const shown = (desk: Desk) => shownState(desk, calmOf(desk));
	const linkCalm = (link: DeskLink): Calm => calms[`link:${link.deskId}:${link.key}`] ?? "up";

	const act = async (deskId: string, action: () => Promise<void>) => {
		setRefusal(null);
		setAdded(null);
		setLinking(deskId);
		try {
			await action();
			refreshSpaces();
			setConfirming(null);
			setRenaming(null);
		} catch (error) {
			if (confirming?.action === "link" || confirming?.action === "server") {
				setConfirming(null);
				refreshSpaces();
			}
			setRefusal(error instanceof Error ? error.message : String(error));
		} finally {
			setLinking(null);
		}
	};
	const linkOf = (desk: Desk) => links.find((link) => desk.kind === "remote" && matchesLink(link, desk.id, desk.key));
	// A link to a desk this window no longer shows is still a link, and still ends here.
	const elsewhere = links.filter((link) => !desks.some((desk) => linkOf(desk) === link));
	// A desk that needs the person (out of reach, unpaired) stands first.
	const ordered = [...desks].sort((a, b) => Number(needsYou(shown(b))) - Number(needsYou(shown(a))));
	// The rows count the desks and phones, so the head says only what they do not: that the Space is reachable anywhere.
	const relay = remote.status?.relay;
	const reachable = remote.status?.enabled && relay?.url && !relay.error;
	const meta = reachable ? <span data-tone="accent">Reachable anywhere</span> : undefined;
	const [showAdvanced, setAdvanced] = useState(!!advanced);

	const rowsOf = (desk: Desk): ReactNode => {
		const link = linkOf(desk);
		const space = spaceOf(desk.id);
		const needsPairing = desk.kind === "remote" && desk.state === "open" && space?.needsPairing;
		const expected = linkSpaces(home, space);
		const asking = confirming?.deskId === desk.id && "key" in confirming && confirming.key === desk.key ? confirming : null;
		const name = desk.kind === "local" ? ComputerWord() : (link?.name ?? desk.name);
		if (link !== undefined && editing(link))
			return (
				<RenameRow
					key={desk.id}
					initial={link.name}
					busy={linking === desk.id}
					onSave={(next) => void act(desk.id, () => renameDesk(desk.id, link.key, next))}
					onCancel={() => setRenaming(null)}
				/>
			);
		const starter = desk.kind === "remote" && desk.state === "open" && !links.some((one) => one.deskId === desk.id) && home && !home.unverified && !home.ungrouped
			&& space && !space.unverified && !space.ungrouped && space.id !== home.id && wireFor(desk.id).can("serverStarter");
		if (starter && asking?.action === "server" && asking.from === space.id && asking.to === home.id) {
			return <ConfirmRow key={desk.id} question={`Move ${name} from ${space.name} to ${home.name}?`}
				detail={`This closes the server’s empty Space. ${grantWords("server", home.name)}. ${SERVER_REACH}`}
				act="Move" busy={linking === desk.id} holdCancel={false} onCancel={() => setConfirming(null)}
				onAct={() => void act(desk.id, async () => {
					if (!asking.key) throw new Error("Check the server in Space again.");
					await wireFor(desk.id).command("spaces.releaseStarter", { id: asking.from, key: asking.key });
					await linkDesk(desk.id, asking.key, { local: asking.to, peer: null });
					setNewServer({ id: desk.id, key: asking.key, space: asking.to, expires: Date.now() + 30000 });
				})} />;
		}
		// A refresh must never retarget an open confirmation, even to an identically named Space.
		if (!list && asking?.action === "link" && home && space && desk.state === "open" && !link
			&& asking.expected.local === expected?.local && asking.expected.peer === expected.peer) {
			const target = home.ungrouped ? (space.ungrouped ? "Personal" : space.name) : home.name;
			return <ConfirmRow key={desk.id} question={`Link ${name} with ${ComputerWord()} in ${target}?`}
				detail="The two desks will share their teammate lists. Message permissions still apply."
				act="Link" busy={linking === desk.id} holdCancel={false} onCancel={() => setConfirming(null)}
				onAct={() => void act(desk.id, () => linkDesk(desk.id, asking.key, asking.expected))} />;
		}
		if (asking?.action === "forget" || (link && asking?.action === "unlink"))
			return (
				<ConfirmRow
					key={desk.id}
					question={asking.action === "forget" ? `Forget ${name}?` : `Unlink ${name}?`}
					detail={asking.action === "forget" ? "Pair again to reach it" : "Ends it on both desks"}
					act={asking.action === "forget" ? "Forget" : "Unlink"}
					busy={linking === desk.id}
					holdCancel={false}
					onCancel={() => setConfirming(null)}
					onAct={() => void act(desk.id, asking.action === "forget" ? () => forgetDesk(desk.id, desk.key ?? "") : () => unlinkDesk(desk.id, asking.key))}
				/>
			);
		// Paired before there were Spaces, or in the one its update gave it: this computer's desk asks it in.
		const brings = !starter && home && !home.unverified && !home.ungrouped && desk.kind === "remote" && desk.paired && desk.key && remoteKind(desk.id) !== null
			&& (desk.outdated || needsPairing || (space && !space.unverified && !space.ungrouped && space.id !== home.id)) ? { deskId: desk.id, key: desk.key, action: "bring" as const, space: home.id } : null;
		const actions: MenuEntry[] = [];
		if (desk.kind === "remote") {
			if (needsPairing && !brings && !list)
				actions.push({ kind: "item", id: "pair", text: "Pair again…", onSelect: () => onAddDesk() });
			if (expected && link === undefined && desk.state === "open" && !list)
				actions.push({ kind: "item", id: "link", text: "Link teammates", onSelect: () => setConfirming({ deskId: desk.id, key: desk.key, action: "link", expected }) });
			if (link !== undefined) {
				actions.push({ kind: "item", id: "rename", text: "Rename…", disabled: !link.key, onSelect: () => setRenaming(link) });
				actions.push({ kind: "item", id: "unlink", text: "Unlink…", danger: true, onSelect: () => setConfirming({ deskId: desk.id, key: desk.key, action: "unlink" }) });
			}
			actions.push({ kind: "item", id: "forget", text: "Forget…", danger: true, onSelect: () => setConfirming({ deskId: desk.id, key: desk.key, action: "forget" }) });
		}
		return (
			<Fragment key={desk.id}>
				<Row
					glyph={<DeviceMark kind={desk.kind === "local" ? "desktop" : (remoteKind(desk.id) ?? "desktop")} state={glyphOf(shown(desk))} label={stateWords(shown(desk))} />}
					title={name}
					detail={shown(desk) === "outdated" ? `Update Hotline on ${name}` : [link?.ownName !== undefined && shortDeskName(link.ownName) !== name ? link.ownName : undefined, stateWords(shown(desk)), needsPairing && !brings ? "Pair again to link teammates" : undefined, space && !space.ungrouped && space.id !== home?.id ? space.name : undefined, link === undefined ? undefined : linkState(link, linkCalm(link), shown(desk))]
						.filter(Boolean)
						.join(" · ")}
					tip={[link?.ownName, detail(desk, shown(desk)), link === undefined ? undefined : linkWords(link)].filter(Boolean).join(" · ")}
					tone={shown(desk) === "revoked" ? "danger" : needsPairing || needsYou(shown(desk)) ? "warn" : undefined}
				>
					{starter && linking !== desk.id ? (
						<TextKey onClick={() => setConfirming({ deskId: desk.id, key: desk.key, action: "server", from: space.id, to: home.id })}>Add to {home.name}</TextKey>
					) : brings && linking !== desk.id ? (
						<TextKey onClick={() => setConfirming(brings)}>Add to {home!.name}</TextKey>
					) : list && needsPairing && linking !== desk.id ? (
						<TextKey onClick={() => onAddDesk()}>Add to {list.space.name}</TextKey>
					) : desk.kind === "remote" && !link && expected && desk.state === "open" && linking !== desk.id && (
						<TextKey onClick={() => setConfirming({ deskId: desk.id, key: desk.key, action: "link", expected })}>{list ? `Add to ${list.space.name}` : space?.id === home?.id ? "Link teammates" : "Join Space"}</TextKey>
					)}
					{linking === desk.id ? <Value tone="quiet">Linking…</Value> : actions.length > 0 && <MoreKey label={`More for ${name}`} entries={actions} />}
				</Row>
			</Fragment>
		);
	};

	const elsewhereRows = (link: DeskLink): ReactNode =>
		confirming?.action === "unlink" && confirming.deskId === link.deskId && confirming.key === link.key ? (
			<ConfirmRow key={link.deskId} question={`Unlink ${link.name}?`} detail={link.key ? "Ends it on both desks" : "Removes this old link here only"}
				act="Unlink" busy={linking === link.deskId} holdCancel={false} onCancel={() => setConfirming(null)}
				onAct={() => void act(link.deskId, () => unlinkDesk(link.deskId, link.key))} />
		) : editing(link) ? (
			<RenameRow
				key={link.deskId}
				initial={link.name}
				busy={linking === link.deskId}
				onSave={(name) => void act(link.deskId, () => renameDesk(link.deskId, link.key, name))}
				onCancel={() => setRenaming(null)}
			/>
		) : (
			<Row
				key={link.deskId}
				glyph={<DeviceMark kind="desktop" state="warn" label="Teammates only" />}
				title={link.name}
				detail={link.state === "outdated" || spaceProblem(link) ? linkState(link, linkCalm(link)) : `${linkState(link, linkCalm(link))} · Pair to chat`}
				tip={[link.ownName, linkWords(link), "Teammates only"].filter(Boolean).join(" · ")}
			>
				{link.key && link.state !== "outdated" && !spaceProblem(link) && (
					<TextKey disabled={linking === link.deskId} onClick={() => onAddDesk({ deskId: link.deskId, name: link.name })}>{list ? `Add to ${list.space.name}` : "Add desk"}</TextKey>
				)}
				<MoreKey
					label={`More for ${link.name}`}
					entries={[
						{ kind: "item", id: "rename", text: "Rename…", disabled: !link.key, onSelect: () => setRenaming(link) },
						{ kind: "item", id: "unlink", text: "Unlink…", danger: true, disabled: linking === link.deskId, onSelect: () => setConfirming({ deskId: link.deskId, key: link.key, action: "unlink" }) },
					]}
				/>
			</Row>
		);

	const grouped = home && !home.unverified && !home.ungrouped;
	// With a member list the Space's own group is the list's, and every desk outside it is another desk.
	const here = list ? [] : ordered.filter((desk) => !grouped || home.deskIds.includes(desk.id));
	const other = ordered.filter((desk) => !isComing(desk) && (list ? !isMember(desk.id) : !here.includes(desk)));
	const linkedHere = list ? [] : elsewhere.filter((link) => !grouped || (link.key && link.state !== "outdated" && !spaceProblem(link)));
	const remaining = elsewhere.filter((link) => !coming.some((one) => one.deskId === link.deskId) && (list ? !isMemberLink(link) : !linkedHere.includes(link)));
	// A Space with a member list is left by this desk's own signed removal, links and all; one without is left once its links are gone.
	const leaves = list !== null || !links.length;
	// Keep the row key through a reconnect so an open menu stays usable.
	const renderList = (members: Desk[], linked: DeskLink[]) => <>
		{members.map((desk) => <Fragment key={JSON.stringify([desk.id, desk.key])}>{rowsOf(desk)}</Fragment>)}
		{linked.map((link) => <Fragment key={JSON.stringify(["link", link.deskId, link.key])}>{elsewhereRows(link)}</Fragment>)}
	</>;
	const leaveSpace = (spaceId: string) => void act(LOCAL_DESK, async () => { await wireFor(LOCAL_DESK).command("spaces.leave", { id: spaceId }); });
	const leave = grouped && leaves && (confirming?.action === "leave" && confirming.spaceId === home.id ? (
		<ConfirmRow question={`Leave ${home.name}?`} detail="This desk keeps its teammates and chat history. Other desks stay in the Space."
			act="Leave" busy={linking === LOCAL_DESK} holdCancel={false} onCancel={() => setConfirming(null)}
			onAct={() => leaveSpace(confirming.spaceId)} />
	) : <Row title={`Leave ${home.name}`} detail="Keeps this desk’s teammates and chats and disconnects the other desks." whole>
		<HoldButton done="Left" disabled={linking === LOCAL_DESK} onHeld={() => leaveSpace(home.id)}
			onAsk={() => setConfirming({ deskId: LOCAL_DESK, action: "leave", spaceId: home.id })}>Leave</HoldButton>
	</Row>);
	/* Adding a desk to a Space with a member list is one question, asked at the head of the Space: the
	 * desk's kind and what that kind is granted, since the kind is the grant. A refresh must never
	 * retarget it, even to an identically named Space. */
	const addAsk = (): ReactNode => {
		if (!list || confirming?.action !== "link") return null;
		const desk = desks.find((one) => one.id === confirming.deskId && one.key === confirming.key);
		const expected = desk && linkSpaces(home, spaceOf(desk.id));
		if (desk?.state !== "open" || linkOf(desk) || confirming.expected.local !== expected?.local || confirming.expected.peer !== expected.peer) return null;
		const kind = remoteKind(desk.id);
		const space = list.space.name;
		return (
			<section className="set-callout" aria-label={`Add ${desk.name} to ${space}`}>
				<div className="set-row set-ask">
					<Glyph state="warn" />
					<RowText title={kind ? `Add ${desk.name} to ${space} as a ${kind}?` : `Add ${desk.name} to ${space}?`}
						detail={kind ? grantWords(kind, space) : "Waiting for it to say what kind of desk it is"} />
					<span className="set-end">
						<TextKey onClick={() => setConfirming(null)}>Cancel</TextKey>
						<PrimaryButton disabled={kind === null || linking === desk.id}
							onClick={() => void act(desk.id, async () => {
								await linkDesk(desk.id, confirming.key, confirming.expected);
								if (kind === "server" && confirming.key && confirming.expected.local) {
									setNewServer({ id: desk.id, key: confirming.key, space: confirming.expected.local, expires: Date.now() + 30000 });
								}
								setAdded(`${desk.name} is now in ${space}. It will connect to the other desks by itself.`);
							})}>
							Add
						</PrimaryButton>
					</span>
				</div>
				{kind === "desktop" && <Footnote>{OWNER_NOTICE}</Footnote>}
				{kind === "server" && <Footnote>{SERVER_REACH}</Footnote>}
			</section>
		);
	};
	/** The same question for a computer that is asked in, which joins when it can. */
	const bringAsk = (): ReactNode => {
		if (confirming?.action !== "bring" || home?.id !== confirming.space) return null;
		const desk = desks.find((one) => one.id === confirming.deskId && one.key === confirming.key);
		const kind = desk && remoteKind(desk.id);
		if (!desk || !kind) return null;
		return (
			<section className="set-callout" aria-label={`Add ${desk.name} to ${home.name}`}>
				<div className="set-row set-ask">
					<Glyph state="warn" />
					<RowText title={`Add ${desk.name} to ${home.name} as a ${kind}?`} detail={grantWords(kind, home.name)} />
					<span className="set-end">
						<TextKey onClick={() => setConfirming(null)}>Cancel</TextKey>
						<PrimaryButton disabled={linking === desk.id}
							onClick={() => void act(desk.id, () => bring(home.id, [
								...coming.filter((one) => desks.some((other) => sameComputer(one, other))),
								{ deskId: desk.id, key: confirming.key, kind },
							]))}>
							Add
						</PrimaryButton>
					</span>
				</div>
				<Footnote>{kind === "desktop" ? OWNER_NOTICE : SERVER_REACH}</Footnote>
			</section>
		);
	};
	const phones = (members?: SpacePhones) => <Phones key={grouped ? home.id : ""} remote={remote} space={grouped ? home : undefined} members={members} onOpen={setPhone} />;
	const add = <TextKey onClick={() => onAddDesk()}>Add desk</TextKey>;
	const otherDesks = other.length + remaining.length > 0 && <Group title="Other desks">
		{renderList(other, remaining)}
	</Group>;
	const problem = refusal !== null && <Refusal message={refusal} />;
	const back = () => {
		setConfirming(null);
		setAdvanced(false);
		if (advanced) onMain?.();
	};
	const advancedPage = (sharing?: ReactNode, history?: ReactNode) => <Advanced
		name={grouped ? home.name : "Space"} remote={remote} onBack={back} sharing={sharing}
		history={history} leave={leave || undefined} problem={problem} />;
	if (showAdvanced && !list) return advancedPage();
	const main = (rows: ReactNode, members?: SpacePhones) => phone !== null ? (
		<PhoneDetail key={phone} id={phone} remote={remote} space={grouped ? home : undefined} joinable={joinable} members={members} onBack={() => setPhone(null)} back={grouped ? home.name : "Space"} />
	) : (
		<SettingsPage title={grouped ? home.name : "Space"} meta={meta} onBack={onBack}
			rename={grouped ? { label: "Space name", maxLength: 48, busy: linking === LOCAL_DESK,
				onRename: (name) => void act(LOCAL_DESK, async () => { await wireFor(LOCAL_DESK).command("spaces.rename", { name }); }) } : undefined}>
			<Group title="Desks" action={add}>
				{addAsk()}
				{bringAsk()}
				{rows}
				{grouped && <ComingRows space={home.id} coming={coming} desks={desks} />}
				{added && <Footnote tone="accent">{added}</Footnote>}
			</Group>
			{phones(members)}
			{otherDesks}
			{problem}
			<Group label="Advanced">
				<OpenRow glyph={<span className="set-device" aria-hidden="true"><SettingsIcon /></span>} title="Advanced" detail="Network, cross-desk sharing, history" onOpen={() => setAdvanced(true)} />
			</Group>
		</SettingsPage>
	);
	return list ? <SpaceMembers key={list.space.id} list={list} desks={desks} links={links} main={main}
		newServer={remote.status?.relay === null ? newServer : null} advanced={showAdvanced ? advancedPage : undefined} />
		: main(renderList(here, linkedHere));
}

function Advanced({ name, remote, onBack, sharing, history, leave, problem }: {
	name: string; remote: ReturnType<typeof useRemoteAccess>; onBack(): void; sharing?: ReactNode; history?: ReactNode; leave?: ReactNode; problem?: ReactNode;
}) {
	const [panel, setPanel] = useState<"addresses" | "relay" | null>(null);
	const { status, wire, run, busy, setStatus } = remote;
	if (panel && wire) return <ConnectionSection panel={panel} back={{ label: "Advanced", onBack: () => setPanel(null) }} />;
	return <SettingsPage title="Advanced" back={{ label: name, onBack }}>
		{sharing && <Group title="Sharing">{sharing}</Group>}
		{wire && <Group title="Network">
			<SwitchRow title="Allow phone & desk connections" detail="Turning this off disconnects phones and other desks from this computer"
				checked={status?.enabled ?? false} disabled={!status || busy}
				onChange={(enabled) => void run("Couldn’t change connections", async () => {
					setStatus(await wire.command("remote.configure", { enabled, host: status?.host ?? "all" }));
				})} />
			<OpenRow title="Away-from-home relay" value={status?.relay?.name ?? "None"} onOpen={() => setPanel("relay")} />
			<OpenRow title="Addresses & proxy" value={status?.publicUrl ?? (status?.host === "all" ? "All networks" : status?.host)} onOpen={() => setPanel("addresses")} />
			<PairedDesktops remote={remote} />
			{remote.problem && <Refusal {...remote.problem} />}
		</Group>}
		{history && <Group title="History">{history}</Group>}
		{problem}
		{leave && <Group removal label={`Leave ${name}`}>{leave}</Group>}
	</SettingsPage>;
}

/** Where a desk stands as the row shows it: its raw state read calmly (calm.ts). */
type Shown = "local" | "connected" | "connecting" | "reconnecting" | "away" | "waiting" | "revoked" | "outdated";

function shownState(desk: Desk, calm: Calm): Shown {
	if (desk.kind === "local") return "local";
	if (desk.state === "revoked") return "revoked";
	// A member desk of this Space that has not accepted this computer yet: it is asked again until it has.
	if (desk.state === "notAdmitted") return "waiting";
	// On 0.52 or older, or below the soft version floor (M2).
	if (desk.state === "outdated" || desk.outdated || desk.needsUpdate) return "outdated";
	if (desk.state === "open" || desk.state === undefined) return "connected";
	if (calm === "up") return "connected";
	if (calm === "starting") return "connecting";
	return calm;
}

/** A desk out of reach for a while, no longer paired, or too old to open, needs the person. */
function needsYou(shown: Shown): boolean {
	return shown === "away" || shown === "revoked" || shown === "outdated";
}

function glyphOf(shown: Shown): GlyphState {
	switch (shown) {
		case "reconnecting":
		case "away":
		case "outdated":
			return "warn";
		case "connecting":
		case "waiting":
			return "off";
		case "revoked":
			return "broken";
		default:
			return "on";
	}
}

/** One or two words for where a desk stands, one per state; the whole of it is the row's tooltip. */
function stateWords(shown: Shown): string {
	switch (shown) {
		case "local":
			return "Local desk";
		case "connecting":
			return "Connecting…";
		case "reconnecting":
			return "Reconnecting";
		case "away":
			return "Can't reach";
		case "waiting":
			return "Waiting";
		case "revoked":
			return "Unpaired";
		case "outdated":
			return "Needs update";
		default:
			return "Connected";
	}
}

/**
 * A link in a word or two, read calmly: a channel that dropped a moment ago is still "Linked",
 * and so is one whose desk's own word already says it is down ("Reconnecting · Linked").
 */
function spaceProblem(link: DeskLink) {
	return link.error?.includes("Space") && link.state !== "connected" ? link.error : undefined;
}

function linkState(link: DeskLink, calm: Calm, desk?: Shown): string {
	// Said once on the row: a desk too old to open says it already.
	const problem = spaceProblem(link);
	if (problem) return problem;
	if (link.state === "outdated") return desk === "outdated" ? "Linked" : "Linked · needs update";
	if (link.state === "connected" || calm === "up" || calm === "starting") return "Linked";
	if (desk === "reconnecting" || desk === "away") return "Linked";
	return link.dials ? "Linked · reconnecting" : "Linked · asleep";
}

function detail(desk: Desk, shown: Shown): string {
	switch (shown) {
		case "local":
			return "Local desk on this computer";
		case "connected":
			return "Connected, as owner";
		case "connecting":
			return "Connecting…";
		case "reconnecting":
			return "Reconnecting";
		case "away":
			return desk.error ? `Can't reach it: ${desk.error}` : "Can't reach it right now";
		case "waiting":
			return "It hasn't accepted this computer yet. Hotline keeps trying";
		case "revoked":
			// Either it turned this computer away, or this computer lost its pairing with it.
			return "Needs pairing again";
		case "outdated":
			return OUTDATED;
	}
}
