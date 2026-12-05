import { useCallback, useEffect, useState } from "react";
import type { AsideLevel, InboundKind, InboundSource } from "../../generated/contract";
import { Refusal, refused, type Refused } from "../../ui/Refusal";
import { wire } from "../../wire";
import { count } from "./format";
import { Group, type Scope } from "./Group";
import { SettingsPage } from "./Page";
import { ConfirmRow, EmptyRow, Footnote, Glyph, Row, Switch, TextKey } from "./Rows";

/** How loud a source may be, in the person's words: the level's own name is the desk's. */
const LEVEL_WORDS: Record<AsideLevel, string> = { note: "notes", nudge: "nudges", person: "to you" };

const UNREAD = "Couldn't read sources";
const UNSAVED = "Couldn't change source";

const KIND_WORDS: Record<InboundKind, string> = {
	webhook: "Webhook",
	mail: "Mailbox",
	github: "GitHub",
	other: "Other",
};

/** A teammate as this section names one. */
type Teammate = { id: string; name: string };

/**
 * Settings → Inbound: the places outside Hotline the person lets leave
 * teammates asides (`docs/design/thread-awareness.md`, "Inbound sources").
 * Each row says what it is, whom it may aside, how loudly, how often and
 * whether it carries files, with its switch (off is muted) and Remove. There
 * is no add form: a source comes from a teammate's proposal card, which the
 * person answers, or from `inbound.add`; and no transport delivers through
 * one yet.
 */
export function InboundSection({ team, scope, onBack }: { team: readonly Teammate[]; scope?: Scope; onBack?: (() => void) | undefined }) {
	const [sources, setSources] = useState<InboundSource[] | null>(null);
	const [refusal, setRefusal] = useState<Refused | null>(null);
	const [removing, setRemoving] = useState<string | null>(null);
	const [busy, setBusy] = useState(false);

	const refresh = useCallback(() => {
		void wire
			.command("inbound.list", {})
			.then(setSources)
			.catch((error: unknown) => setRefusal(refused(UNREAD, error)));
	}, []);
	useEffect(() => {
		refresh();
	}, [refresh]);

	const apply = async (change: () => Promise<unknown>) => {
		setBusy(true);
		setRefusal(null);
		try {
			await change();
			setRemoving(null);
			refresh();
		} catch (error) {
			setRefusal(refused(UNSAVED, error));
		} finally {
			setBusy(false);
		}
	};

	const muted = (sources ?? []).filter((one) => one.muted === true).length;
	return (
		<SettingsPage
			title="Inbound"
			meta={sources === null ? undefined : `${count(sources.length, "source")}${muted > 0 ? ` · ${muted} muted` : ""}`}
			scope={scope?.desk}
			docs="use/teammates-together/#inbound-sources"
			onBack={onBack}
		>
			<Group title="Sources" count={sources?.length}>
				{sources === null ? (
					<EmptyRow>{refusal === null ? "Reading…" : "Not available"}</EmptyRow>
				) : sources.length === 0 ? (
					<EmptyRow>None yet</EmptyRow>
				) : (
					sources.map((source) =>
						removing === source.id ? (
							<ConfirmRow
								key={source.id}
								question={`Remove ${source.name}?`}
								detail="Its notes stop arriving"
								act="Remove"
								busy={busy}
								holdCancel={false}
								onCancel={() => setRemoving(null)}
								onAct={() => void apply(() => wire.command("inbound.remove", { id: source.id }))}
							/>
						) : (
							<Row
								key={source.id}
								glyph={<Glyph state={source.muted === true ? "off" : "on"} label={source.muted === true ? "Muted" : "Heard"} />}
								dim={source.muted === true}
								title={source.name}
								tag={LEVEL_WORDS[source.maxLevel]}
								detail={detail(source, team)}
							>
								<span className="set-hover">
									<TextKey danger disabled={busy} label={`Remove ${source.name}`} onClick={() => setRemoving(source.id)}>
										Remove
									</TextKey>
								</span>
								<Switch label={`Hear ${source.name}`} checked={source.muted !== true} disabled={busy} onChange={(on) => void apply(() => wire.command("inbound.update", { id: source.id, muted: !on }))} />
							</Row>
						),
					)
				)}
				<Footnote>Proposed by teammates · heard as notes</Footnote>
			</Group>
			{refusal !== null && <Refusal {...refusal} />}
		</SettingsPage>
	);
}

/** Whom a source reaches, by name; a teammate this window does not know is counted, not repeated. */
function whom(ids: readonly string[], team: readonly Teammate[]): string {
	const known = ids.map((id) => team.find((one) => one.id === id)?.name).filter((name): name is string => name !== undefined);
	const unknown = ids.length - known.length;
	if (known.length === 0) return count(unknown, "teammate");
	return unknown === 0 ? known.join(", ") : `${known.join(", ")} +${unknown}`;
}

/** What a source may do, in a line: "GitHub · to Quill · 10/hr · files". */
function detail(source: InboundSource, team: readonly Teammate[]): string {
	return [KIND_WORDS[source.type], `to ${whom(source.teammates, team)}`, `${source.rate}/hr`, source.filesAllowed === true ? "with files" : undefined]
		.filter((part) => part !== undefined)
		.join(" · ");
}
