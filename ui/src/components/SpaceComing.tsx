import { useEffect, useRef, useState } from "react";
import { answer, bring, sameComputer, useComing } from "../coming";
import { shortDeskName } from "../deskLinks";
import type { Desk } from "../desks";
import { remoteKind } from "../deskWords";
import type { SpaceComing as Coming } from "../generated/contract";
import { writeClipboard } from "../native";
import { refreshSpaces } from "../spaces";
import { Refusal } from "../ui/Refusal";
import { visibleWords } from "./deskWords";
import { DeviceMark, MoreKey, PrimaryButton, Row, RowText, TextKey } from "./settings/Rows";
import { Sheet } from "./SheetParts";
import { OWNER_NOTICE } from "./WorkConsent";

const message = (error: unknown) => (error instanceof Error ? error.message : String(error));

/** What a server's owner runs on it. It is the one update this window cannot do. */
const SERVER_UPDATE = "sudo hotline update";

/** How far a computer is, and what is needed for it to get in. */
function wordsFor(one: Coming, name: string): string {
	switch (one.state) {
		case "away":
			return "Joins when it’s back online";
		case "update":
			return `${one.version ? `On ${one.version}` : "On an older version"} · Joins once it’s updated`;
		case "asked":
			return `Say yes on ${name} to finish`;
		case "asDesktop":
			return "This is a desktop, which gets full access";
		case "joining":
			return "Joining…";
		case "elsewhere":
			return "Already in another Space. Leave that one on it first";
		case "refused":
			return one.problem ? `Couldn’t join: ${visibleWords(one.problem)}` : "Couldn’t join";
	}
}

/** The computers still to come, as rows under the ones that are in. */
export function ComingRows({ space, coming, desks }: { space: string; coming: readonly Coming[]; desks: readonly Desk[] }) {
	const [shown, setShown] = useState<string | null>(null);
	const [copied, setCopied] = useState(false);
	const [busy, setBusy] = useState(false);
	const [problem, setProblem] = useState<string | null>(null);
	useEffect(() => {
		if (!copied) return;
		const timer = window.setTimeout(() => setCopied(false), 1500);
		return () => window.clearTimeout(timer);
	}, [copied]);
	/** One no longer paired here cannot be asked, and would refuse the rest with it. */
	const choose = async (next: readonly Coming[]) => {
		setBusy(true);
		setProblem(null);
		try {
			await bring(space, next.filter((one) => desks.some((desk) => sameComputer(one, desk))));
		} catch (error) {
			setProblem(message(error));
		} finally {
			setBusy(false);
		}
	};
	return <>
		{coming.map((one) => {
			const name = shortDeskName(one.name);
			const server = one.kind === "server";
			const needsYou = one.state !== "joining" && one.state !== "away";
			const open = shown === one.key && server && one.state === "update";
			return [
				<Row key={one.key} title={name} detail={wordsFor(one, name)} tone={needsYou ? "warn" : undefined}
					glyph={<DeviceMark kind={one.kind} state={needsYou ? "warn" : "off"} label="Not in the Space yet" />}>
					{server && one.state === "update" && <TextKey expanded={open} onClick={() => setShown(open ? null : one.key)}>How to update</TextKey>}
					{one.state === "asDesktop" && <TextKey disabled={busy} onClick={() => void choose(coming.map((other) => (other === one ? { ...one, kind: "desktop" } : other)))}>Add as a desktop</TextKey>}
					<MoreKey label={`More for ${name}`} entries={[
						{ kind: "item", id: "stop", text: "Don’t add it", disabled: busy, onSelect: () => void choose(coming.filter((other) => other !== one)) },
					]} />
				</Row>,
				open && <Row key={`${one.key} update`} kid mono title={SERVER_UPDATE} detail={`Run this on ${name}`}>
					<TextKey onClick={() => void writeClipboard(SERVER_UPDATE).then(() => setCopied(true))}>{copied ? "Copied" : "Copy"}</TextKey>
				</Row>,
			];
		})}
		{problem && <Refusal message={problem} />}
	</>;
}

/** The computers this one is paired with, to bring along on the first start with Spaces. */
export function BringAlong({ computers, left, onLeft }: { computers: readonly Desk[]; left: ReadonlySet<string>; onLeft(left: ReadonlySet<string>): void }) {
	const detail = (desk: Desk) => {
		const kind = remoteKind(desk.id);
		const what = kind === "server" ? "Server" : kind === "desktop" ? "Desktop" : undefined;
		const when = desk.outdated ? "Joins once it’s updated" : desk.state !== "open" ? "Joins when it’s back online" : kind === "desktop" ? "Asks there first" : undefined;
		return [what, when].filter(Boolean).join(" · ");
	};
	return <div className="set-pane wz-bring"><div className="set-rows">
		{computers.map((desk) => {
			const name = shortDeskName(desk.name);
			return <label key={desk.id} className="set-row">
				<DeviceMark kind={remoteKind(desk.id) ?? "server"} state={desk.state === "open" ? "on" : "off"} label={desk.state === "open" ? "Online" : "Offline"} />
				<RowText title={name} detail={detail(desk)} />
				<span className="set-end">
					<input type="checkbox" className="check" aria-label={`Add ${name}`} checked={!left.has(desk.id)} onChange={(event) => {
						const next = new Set(left);
						if (event.target.checked) next.delete(desk.id);
						else next.add(desk.id);
						onLeft(next);
					}} />
				</span>
			</label>;
		})}
	</div></div>;
}

/**
 * Another of the person's desktops asks this one into its Space. It is asked
 * here, over whatever is open, because only the person at this computer may
 * say yes for it, and what they had open stays as it was.
 */
export function JoinAsk() {
	const { asks, coming } = useComing();
	const panel = useRef<HTMLDivElement>(null);
	const [busy, setBusy] = useState(false);
	const [problem, setProblem] = useState<string | null>(null);
	const ask = asks[0];
	const which = ask && `${ask.deskId} ${ask.space.id}`;
	// biome-ignore lint/correctness/useExhaustiveDependencies: another question starts afresh, and takes the keyboard.
	useEffect(() => {
		setProblem(null);
		panel.current?.focus();
	}, [which]);
	if (!ask) return null;
	const say = async (yes: boolean) => {
		setBusy(true);
		setProblem(null);
		try {
			await answer(ask, yes);
			refreshSpaces();
		} catch (error) {
			setProblem(message(error));
		} finally {
			setBusy(false);
		}
	};
	const space = visibleWords(ask.space.name);
	return <Sheet panelRef={panel} className="join-ask" label={`Join ${space}?`} lead={`${visibleWords(ask.name)} asks this computer into its Space`} onClose={() => {}}>
		<div className="wz-others-body join-ask-words">
			<p>Your teammates and chats stay on this computer. It gets full access to the other computers in {space}, and they to it.{coming.length > 0 && ` The computers you added here won’t come along. Add them to ${space} afterwards.`}</p>
			<p>{OWNER_NOTICE}</p>
			{problem && <Refusal message={problem} />}
		</div>
		<div className="wz-others-foot">
			<TextKey disabled={busy} onClick={() => void say(false)}>Don’t join</TextKey>
			<PrimaryButton disabled={busy} onClick={() => void say(true)}>Join</PrimaryButton>
		</div>
	</Sheet>;
}
