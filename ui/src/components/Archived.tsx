import { type MutableRefObject, type ReactNode, useEffect, useRef, useState } from "react";
import { popupArchivedMenu } from "../native";
import { ArchiveIcon, ChevronDownIcon, ChevronRightIcon, WarningIcon } from "../icons";
import { archivedAgo, type ArchivedTeammate } from "../room";
import type { AvatarRead } from "../avatars";
import { glowOf } from "../bubbles";
import { usePeople } from "../avatars";
import { dmOf, notUpdating, useThread } from "../tape";
import { Avatar } from "../ui/Avatar";
import { Band } from "../ui/Band";
import type { RosterEntry } from "../wire";
import { PillRow } from "./NamePill";
import { Transcript } from "./Transcript";

/**
 * The archived teammates, folded at the foot of the team (owner's early
 * adopter, 2026-12: a teammate for each task, and a rail too full to read).
 * An archived teammate is kept whole and is off the team, so this is the one
 * place the window names it: a quiet row with a count, there only while
 * somebody is archived, closed until it is pressed. Open, each is its face
 * dimmed, its name and how long ago it was archived; a press opens its
 * conversation to read, with Restore where the message box was. No unread
 * mark, no vital and no shortcut: nothing here asks for attention.
 *
 * Where it stands is the rail's (Rail.tsx): closed, it is a row of its own
 * under the list, so teammates scroll above it and it covers none; open, it
 * is the list's last part and scrolls with the teammates as one list.
 */
export function ArchivedFold({
	archived,
	open,
	deskNamed,
	pictureRead,
	unfolded,
	pressed,
	onToggle,
	compact,
	face: size,
	onOpen,
	onRestore,
	onDelete,
	onTip,
}: {
	archived: ArchivedTeammate[];
	/** The one whose conversation is on screen, if one is. */
	open: ArchivedTeammate | null;
	/** Its desk's name, where that is not the desk on screen, as a teammate's row says it. */
	deskNamed(one: ArchivedTeammate): string | undefined;
	/** How its picture is read, where it is another desk's. */
	pictureRead(one: ArchivedTeammate): AvatarRead | undefined;
	unfolded: boolean;
	/** Set while a press on the fold is being answered (useArchivedFold). */
	pressed: MutableRefObject<boolean>;
	onToggle(): void;
	/** From a row's menu: back on the team, without opening it. */
	onRestore(one: ArchivedTeammate): void;
	/** From a row's menu: removed for good, once the person has said so. */
	onDelete(one: ArchivedTeammate): void;
	/** Faces only: the fold is a mark, and each name waits on the rail's hover card. */
	compact: boolean;
	/** The face's size: a row's, or the faces-only rail's, where the hover card draws it again over the row's. */
	face: number;
	onOpen(one: ArchivedTeammate): void;
	/** The rail's hover card, for a face in the faces-only rail. */
	onTip(row: HTMLElement | null, name?: string, line?: string, face?: ReactNode): void;
}) {
	// A press moves the fold between the list and the row under it, which
	// draws it anew: the press is the hook's to remember, so the key that
	// was pressed keeps the keyboard, and a fold opened in a list longer
	// than the rail comes up to the middle, its first rows under it and the
	// team still over it.
	const head = useRef<HTMLButtonElement>(null);
	useEffect(() => {
		if (!pressed.current) return;
		pressed.current = false;
		head.current?.focus({ preventScroll: true });
		if (unfolded) head.current?.scrollIntoView?.({ block: "center" });
	}, [unfolded, pressed]);
	if (archived.length === 0) return null;
	return (
		<section className="rail-archived" aria-label="Archived">
			<button
				ref={head}
				type="button"
				className="rail-fold"
				aria-expanded={unfolded}
				aria-label={`Archived, ${archived.length}`}
				title={compact ? `Archived · ${archived.length}` : undefined}
				onClick={onToggle}
			>
				{compact ? (
					<ArchiveIcon />
				) : (
					<>
						<span className="rail-fold-mark">{unfolded ? <ChevronDownIcon /> : <ChevronRightIcon />}</span>
						<span className="min-w-0 flex-1 truncate">
							Archived<span className="list-count"> · {archived.length}</span>
						</span>
					</>
				)}
			</button>
			{unfolded &&
				archived.map((one) => {
					const { persona, archivedAt, deskId } = one;
					const desk = deskNamed(one);
					const named = desk === undefined ? persona.name : `${persona.name} · ${desk}`;
					const line = `Archived ${archivedAgo(archivedAt)}`;
					const face = (
						<span className="rail-archived-face">
							<Avatar id={persona.id} name={persona.name} size={size} hash={persona.avatar?.hash} read={pictureRead(one)} />
						</span>
					);
					return (
						<button
							key={`${deskId}/${persona.id}`}
							type="button"
							className="rail-row"
							data-archived
							aria-current={one === open ? "true" : undefined}
							aria-label={`${named}, archived ${archivedAgo(archivedAt)}`}
							onClick={() => onOpen(one)}
							onContextMenu={(event) => {
								event.preventDefault();
								void popupArchivedMenu({ onRestore: () => onRestore(one), onDelete: () => onDelete(one) });
							}}
							{...(compact
								? {
										onMouseEnter: (event) => onTip(event.currentTarget, named, line, face),
										onFocus: (event) => onTip(event.currentTarget, named, line, face),
										onMouseLeave: () => onTip(null),
										onBlur: () => onTip(null),
									}
								: {})}
						>
							{face}
							{!compact && (
								<span className="min-w-0 flex-1">
									<span className="block h-[18px] truncate font-medium text-ink-2">
										{persona.name}
										{desk !== undefined && <span className="rail-desk">{desk}</span>}
									</span>
									<span className="block h-4 truncate text-sm text-ink-3">{line}</span>
								</span>
							)}
						</button>
					);
				})}
		</section>
	);
}

/**
 * Whether the fold is open. Closed until pressed, and a row on screen is
 * never folded out of sight: it opens for the one whose conversation is open.
 */
export function useArchivedFold(count: number, shown: boolean): [boolean, () => void, MutableRefObject<boolean>] {
	const [unfolded, setUnfolded] = useState(false);
	const pressed = useRef(false);
	useEffect(() => {
		if (shown) setUnfolded(true);
	}, [shown]);
	const toggle = () => {
		pressed.current = true;
		setUnfolded((was) => !was);
	};
	return [unfolded && count > 0, toggle, pressed];
}

/**
 * An archived teammate's conversation, to read: its band, every line it
 * kept, and one bar where the message box would be, which says what was
 * kept and puts the teammate back. Nothing in it can be said, answered or
 * reacted to: the teammate is not there to hear it until it is restored.
 */
export function ArchivedConversation({
	teammate,
	roster,
	onRestore,
}: {
	teammate: ArchivedTeammate;
	/** The team, for the colleagues a line names. */
	roster: RosterEntry[];
	/** Puts the teammate back on the team; its refusal is said on the bar. */
	onRestore(): Promise<void>;
}) {
	const { persona, archivedAt } = teammate;
	const people = usePeople(roster);
	const { events, loaded, more, refused: unwatched, earlier } = useThread(dmOf(persona.id));
	const [busy, setBusy] = useState(false);
	const [refused, setRefused] = useState<string | null>(null);
	const restore = () => {
		setBusy(true);
		setRefused(null);
		onRestore().catch((error: unknown) => {
			setRefused(error instanceof Error ? error.message : String(error));
			setBusy(false);
		});
	};
	const notice = refused ?? notUpdating(unwatched);
	return (
		<section className="conversation pane" data-glow={glowOf(persona.bubble, persona.id)} aria-label={`Archived conversation with ${persona.name}`}>
			<div className="float-head">
				<Band floating>
					<PillRow
						pill={
							<div className="lifted name-pill">
								<span className="name-pill-face rail-archived-face">
									<Avatar id={persona.id} name={persona.name} size={20} hash={persona.avatar?.hash} />
								</span>
								<span className="name-pill-words">
									<span className="name-pill-title">{persona.name}</span>
									<span className="name-pill-line">Archived {archivedAgo(archivedAt)}</span>
								</span>
							</div>
						}
					/>
				</Band>
				{notice !== null && (
					<p role="status" className="flex shrink-0 items-center gap-2 bg-danger-soft px-4 py-1.5 text-sm text-ink">
						<WarningIcon className="shrink-0 text-danger" />
						<span className="min-w-0 flex-1 selectable">{notice}</span>
					</p>
				)}
			</div>
			<div className="relative flex min-h-0 flex-1 flex-col">
				<Transcript
					personaId={persona.id}
					name={persona.name}
					avatarHash={persona.avatar?.hash}
					goal={persona.goal}
					people={people}
					events={events}
					streaming={NO_STREAMING}
					live={false}
					focus={null}
					more={more}
					onEarlier={earlier}
					opener={!loaded}
					readOnly
				/>
				<div className="relative shrink-0 px-6 pb-4">
					<div className="restore-bar mx-auto w-full max-w-[43rem]">
						<p className="min-w-0 flex-1">
							<span className="block truncate text-ink">{persona.name} is archived</span>
							<span className="block truncate text-sm text-ink-3">Conversations, memory and files are kept.</span>
						</p>
						<button type="button" className="control btn-primary" disabled={busy} onClick={restore}>
							Restore
						</button>
					</div>
				</div>
			</div>
		</section>
	);
}

const NO_STREAMING: never[] = [];
