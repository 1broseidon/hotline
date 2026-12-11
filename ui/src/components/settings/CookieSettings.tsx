import { useEffect, useState } from "react";
import type { CookieHolder, CookieSources, Persona } from "../../generated/contract";

/** Who is on the team, as much as a row needs: its picture. */
type Member = { id: string; avatar?: Persona["avatar"] };
import { useActiveDesk } from "../../desks";
import { useRemoteKind } from "../../deskWords";
import { useCookiesRevision } from "../../room";
import { Avatar } from "../../ui/Avatar";
import { wire } from "../../wire";
import { Group } from "./Group";
import { EmptyRow, Footnote, OpenRow, SwitchRow } from "./Rows";

function reason(error: unknown): string {
	return error instanceof Error ? error.message : String(error);
}

/**
 * Settings › Secrets › Cookie Sources: each browser and profile on this
 * machine, a switch each. Off, the desk reads it for nothing, not even its
 * site names; the core holds that, this only says so. Listing them opens no
 * cookie store. A server shares no cookies, so it has no group at all, nor
 * a "Looking for browsers…" line before it says so; a desktop app on
 * another computer has its own browsers, and looks for them as this one
 * does. A desk elsewhere that has not said which it is waits quietly.
 */
export function CookieSourcesGroup() {
	const [sources, setSources] = useState<CookieSources | null>(null);
	const [busy, setBusy] = useState<string | null>(null);
	const [error, setError] = useState<string | null>(null);
	const here = useActiveDesk();
	const remote = here?.kind === "remote";
	const kind = useRemoteKind(here?.id);
	useEffect(() => {
		let gone = false;
		void wire
			.command("computer.cookies.sources", {})
			.then((found) => !gone && setSources(found))
			.catch((failed: unknown) => !gone && setError(reason(failed)));
		return () => {
			gone = true;
		};
	}, []);
	const set = async (browserId: string, profileId: string, on: boolean) => {
		setBusy(`${browserId}/${profileId}`);
		setError(null);
		try {
			setSources(await wire.command("computer.cookies.source.set", { browserId, profileId, on }));
		} catch (failed) {
			setError(reason(failed));
		} finally {
			setBusy(null);
		}
	};
	if (sources?.off === true || (remote && kind !== "desktop" && sources === null)) return null;
	return (
		<Group title="Cookie sources" count={sources === null ? undefined : `${sources.sources.filter((one) => one.on).length} on`}>
			{sources === null ? (
				<EmptyRow>{error === null ? "Looking for browsers…" : "Couldn't look for browsers"}</EmptyRow>
			) : sources.sources.length === 0 ? (
				<EmptyRow>No browsers found</EmptyRow>
			) : (
				sources.sources.map((source) => (
					<SwitchRow
						key={`${source.browserId}/${source.profileId}`}
						title={source.browserName}
						tag={source.profileName}
						label={`${source.browserName} · ${source.profileName}`}
						checked={source.on}
						disabled={busy !== null}
						onChange={(on) => void set(source.browserId, source.profileId, on)}
					/>
				))
			)}
			<Footnote>Only read when sharing</Footnote>
			{sources?.blocked.map((line) => (
				<Footnote key={line}>{line}</Footnote>
			))}
			{error !== null && sources !== null && <Footnote tone="danger">{error}</Footnote>}
		</Group>
	);
}

/**
 * Settings › Secrets › In Use: every teammate holding the person's cookies,
 * a row each with its sites, opening that teammate's pane. Absent while
 * nobody holds any.
 */
export function CookiesInUse({
	team,
	onOpenTeammate,
}: {
	team: readonly Member[];
	onOpenTeammate?: ((personaId: string) => void) | undefined;
}) {
	const [holders, setHolders] = useState<CookieHolder[]>([]);
	const revision = useCookiesRevision();
	// biome-ignore lint/correctness/useExhaustiveDependencies: revision is a count the room bumps to ask for a re-read.
	useEffect(() => {
		let gone = false;
		void wire
			.command("computer.cookies.holders", {})
			.then((found) => !gone && setHolders(found))
			.catch(() => !gone && setHolders([]));
		return () => {
			gone = true;
		};
	}, [revision]);
	if (holders.length === 0) return null;
	return (
		<Group title="Holding your cookies" count={holders.length}>
			{holders.map((holder) => (
				<OpenRow
					key={holder.teammate}
					glyph={
						<span className="set-face">
							<Avatar id={holder.teammate} name={holder.name} size={16} hash={team.find((persona) => persona.id === holder.teammate)?.avatar?.hash} />
						</span>
					}
					title={holder.name}
					detail={holder.sites.join(", ")}
					label={`Shared with ${holder.name}`}
					disabled={onOpenTeammate === undefined}
					onOpen={() => onOpenTeammate?.(holder.teammate)}
				/>
			))}
		</Group>
	);
}
