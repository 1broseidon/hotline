import { useState } from "react";
import { forgetDesk } from "../native";
import { useDesks, type Desk } from "../desks";
import { linkDesk, linkWords, renameDesk, takeMessages, unlinkDesk, useDeskLinks } from "../deskLinks";
import type { DeskLink } from "../generated/contract";
import { PlusIcon } from "../icons";
import { Refusal } from "../ui/Refusal";

/**
 * The desks this window reaches (BRO-145): this computer's, and the servers
 * it is paired with as owner. Forgetting a server stops reaching it from
 * here; the server still lists this computer until it is revoked there.
 *
 * Linking a server (ADR 0003) is a separate, deliberate step: it lets this
 * computer's teammates and the server's see and message each other, each
 * under its own grants. Either side can end it, and ending it ends it on
 * both. A linked desk goes by a short form of its own name, or by the one
 * the person gives it here, which this computer's desk says everywhere it
 * names that desk: the rail, the cards, the lines. Its own full name is
 * the first thing under it whenever it goes by another, so the real name is
 * always here to read; a name another desk goes by is refused by the desk.
 */
export function DesksSection({ onAddDesk }: { onAddDesk(): void }) {
	const desks = useDesks();
	const links = useDeskLinks();
	const [refusal, setRefusal] = useState<string | null>(null);
	const [confirming, setConfirming] = useState<{ deskId: string; action: "forget" | "unlink" } | null>(null);
	const [linking, setLinking] = useState<string | null>(null);
	const [renaming, setRenaming] = useState<string | null>(null);
	const local = desks.some((desk) => desk.kind === "local");

	const act = async (deskId: string, action: () => Promise<void>) => {
		setRefusal(null);
		setLinking(deskId);
		try {
			await action();
			setConfirming(null);
			setRenaming(null);
		} catch (error) {
			setRefusal(error instanceof Error ? error.message : String(error));
		} finally {
			setLinking(null);
		}
	};
	const linkOf = (desk: Desk) => links.find((link) => link.deskId === desk.id);
	// A link to a desk this window no longer shows is still a link, and still ends here.
	const elsewhere = links.filter((link) => !desks.some((desk) => desk.id === link.deskId));

	return (
		<>
			<section>
				<h3 className="group-title">Desks in this window</h3>
				<div className="grouped">
					<button type="button" className="group-row group-row-add" onClick={onAddDesk}>
						<PlusIcon />
						Add a server
					</button>
					{desks.map((desk) => {
						const link = linkOf(desk);
						const asking = confirming?.deskId === desk.id ? confirming.action : null;
						if (link !== undefined && renaming === desk.id)
							return (
								<RenameRow
									key={desk.id}
									link={link}
									busy={linking === desk.id}
									onSave={(name) => void act(desk.id, () => renameDesk(desk.id, name))}
									onCancel={() => setRenaming(null)}
								/>
							);
						return [
							<div key={desk.id} className="group-row">
								<span className="group-row-text min-w-0">
									<span className="group-row-title">{link?.name ?? desk.name}</span>
									<span className="group-row-detail">
										{[link?.ownName, detail(desk), link === undefined ? undefined : linkWords(link)].filter(Boolean).join(" · ")}
									</span>
								</span>
								{desk.kind === "remote" &&
									(asking !== null ? (
										<span className="flex shrink-0 items-center gap-2">
											<button type="button" className="control btn-quiet btn-sm" onClick={() => setConfirming(null)}>
												Keep
											</button>
											<button
												type="button"
												className="control btn btn-sm text-danger"
												disabled={linking === desk.id}
												onClick={() => void act(desk.id, asking === "forget" ? () => forgetDesk(desk.id) : () => unlinkDesk(desk.id))}
											>
												{asking === "forget" ? "Forget" : "Unlink"}
											</button>
										</span>
									) : (
										<span className="flex shrink-0 items-center gap-2">
											{local && link === undefined && desk.state === "open" && (
												<button
													type="button"
													className="control btn-quiet btn-sm"
													disabled={linking === desk.id}
													title="Link both desks' teams"
													onClick={() => void act(desk.id, () => linkDesk(desk.id))}
												>
													{linking === desk.id ? "Linking…" : "Link teammates"}
												</button>
											)}
											{link !== undefined && (
												<button type="button" className="control btn-quiet btn-sm" onClick={() => setRenaming(desk.id)}>
													Rename…
												</button>
											)}
											{link !== undefined && (
												<button type="button" className="control btn-quiet btn-sm" onClick={() => setConfirming({ deskId: desk.id, action: "unlink" })}>
													Unlink…
												</button>
											)}
											<button type="button" className="control btn-quiet btn-sm" onClick={() => setConfirming({ deskId: desk.id, action: "forget" })}>
												Forget…
											</button>
										</span>
									))}
							</div>,
							link !== undefined && <MessagesRow key={`${desk.id}-messages`} link={link} onSet={(on) => void act(link.deskId, () => takeMessages(link.deskId, on))} />,
						];
					})}
					{elsewhere.map((link) => [
						renaming === link.deskId ? (
							<RenameRow
								key={link.deskId}
								link={link}
								busy={linking === link.deskId}
								onSave={(name) => void act(link.deskId, () => renameDesk(link.deskId, name))}
								onCancel={() => setRenaming(null)}
							/>
						) : (
							<LinkRow
								key={link.deskId}
								link={link}
								busy={linking === link.deskId}
								onRename={() => setRenaming(link.deskId)}
								onUnlink={() => void act(link.deskId, () => unlinkDesk(link.deskId))}
							/>
						),
						<MessagesRow key={`${link.deskId}-messages`} link={link} onSet={(on) => void act(link.deskId, () => takeMessages(link.deskId, on))} />,
					])}
				</div>
				<p className="group-hint">
					Linked desks' teammates see each other and message each other the way teammates on one desk do, each
					under its own grants: the first message to a teammate still asks the person on that teammate's desk.
					Nothing else crosses a link. To also remove this computer from a server, run <code>hotline revoke</code>{" "}
					there.
				</p>
			</section>
			{refusal !== null && <Refusal message={refusal} />}
		</>
	);
}

/**
 * The person's switch for one link: whether its teammates' messages reach
 * this desk's teammates. Off turns them away and keeps what already waits,
 * and every Always.
 */
function MessagesRow({ link, onSet }: { link: DeskLink; onSet(on: boolean): void }) {
	return (
		<label className="group-row group-row-choice">
			<span className="group-row-text min-w-0">
				<span className="group-row-title">Take messages from {link.name}</span>
				{!link.takesMessages && <span className="group-row-detail">Turned away for now; waiting ones stay</span>}
			</span>
			<input
				type="checkbox"
				role="switch"
				className="switch"
				aria-label={`Take messages from ${link.name}`}
				aria-checked={link.takesMessages}
				checked={link.takesMessages}
				onChange={(event) => onSet(event.target.checked)}
			/>
		</label>
	);
}

/** A desk this computer's desk is linked with that this window does not show. */
function LinkRow({ link, busy, onRename, onUnlink }: { link: DeskLink; busy: boolean; onRename(): void; onUnlink(): void }) {
	return (
		<div className="group-row">
			<span className="group-row-text min-w-0">
				<span className="group-row-title">{link.name}</span>
				<span className="group-row-detail">{[link.ownName, linkWords(link), "not in this window"].filter(Boolean).join(" · ")}</span>
			</span>
			<span className="flex shrink-0 items-center gap-2">
				<button type="button" className="control btn-quiet btn-sm" onClick={onRename}>
					Rename…
				</button>
				<button type="button" className="control btn-quiet btn-sm" disabled={busy} onClick={onUnlink}>
					Unlink
				</button>
			</span>
		</div>
	);
}

/**
 * A linked desk's name, being changed: what this computer's desk calls it
 * everywhere. Saved empty, it goes by its own name again. Enter saves, Esc
 * keeps the name it had.
 */
function RenameRow({ link, busy, onSave, onCancel }: { link: DeskLink; busy: boolean; onSave(name: string): void; onCancel(): void }) {
	const [name, setName] = useState(link.name);
	return (
		<form
			className="group-row"
			onSubmit={(event) => {
				event.preventDefault();
				onSave(name);
			}}
		>
			<input
				className="field min-w-0 flex-1"
				aria-label={`Name for ${link.name}`}
				maxLength={40}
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
			<span className="flex shrink-0 items-center gap-2">
				<button type="button" className="control btn-quiet btn-sm" onClick={onCancel}>
					Keep
				</button>
				<button type="submit" className="control btn btn-sm" disabled={busy}>
					Save
				</button>
			</span>
		</form>
	);
}

function detail(desk: Desk): string {
	if (desk.kind === "local") return "Where this window runs";
	switch (desk.state) {
		case "open":
			return "Connected, as owner";
		case "connecting":
			return "Connecting…";
		case "unreachable":
			return desk.error ? `Can't reach it: ${desk.error}` : "Can't reach it right now";
		case "revoked":
			return "No longer recognises this computer";
		default:
			return "Remote";
	}
}
