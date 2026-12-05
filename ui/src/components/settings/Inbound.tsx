import { useCallback, useEffect, useState } from "react";
import type { AsideLevel, InboundKind, InboundSource } from "../../generated/contract";
import { Refusal, refused, type Refused } from "../../ui/Refusal";
import { wire } from "../../wire";
import { count } from "./format";
import { Group, type Scope } from "./Group";
import { SettingsPage } from "./Page";
import { EmptyRow, Footnote, Glyph, RemoveFoot, Row, SplitRow, Switch, SwitchRow, Value } from "./Rows";

/** How loud a source may be, in the person's words: the level's own name is the desk's. */
const LEVEL_WORDS: Record<AsideLevel, string> = { note: "notes", nudge: "nudges", person: "to you" };

/** The same, as its page says it. */
const LOUD_WORDS: Record<AsideLevel, string> = { note: "Notes only", nudge: "Nudges", person: "To you" };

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
 * whether it carries files, with its switch (off is muted); it opens the
 * source's page, which says the same in rows and holds Remove. There
 * is no add form: a source comes from a teammate's proposal card, which the
 * person answers, or from `inbound.add`; and no transport delivers through
 * one yet.
 */
export function InboundSection({ team, scope, onBack }: { team: readonly Teammate[]; scope?: Scope; onBack?: (() => void) | undefined }) {
	const [sources, setSources] = useState<InboundSource[] | null>(null);
	const [refusal, setRefusal] = useState<Refused | null>(null);
	// The source whose page is open.
	const [open, setOpen] = useState<string | null>(null);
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
			refresh();
		} catch (error) {
			setRefusal(refused(UNSAVED, error));
		} finally {
			setBusy(false);
		}
	};

	const where = scope?.desk;
	const opened = sources?.find((one) => one.id === open);
	if (opened !== undefined) {
		const hear = (on: boolean) => void apply(() => wire.command("inbound.update", { id: opened.id, muted: !on }));
		return (
			<SettingsPage
				title={opened.name}
				back={{ label: "Inbound", onBack: () => setOpen(null) }}
				meta={`${KIND_WORDS[opened.type]} · ${opened.muted === true ? "muted" : "heard"}`}
				scope={where}
			>
				<Group title="Source">
					<SwitchRow
						glyph={<Glyph state={opened.muted === true ? "off" : "on"} label={opened.muted === true ? "Muted" : "Heard"} />}
						title="Hear it"
						detail={opened.muted === true ? "Muted · nothing reaches them" : "Notes reach its teammates"}
						label={`Hear ${opened.name}`}
						checked={opened.muted !== true}
						disabled={busy}
						onChange={hear}
					/>
					<Row title="Kind">
						<Value>{KIND_WORDS[opened.type]}</Value>
					</Row>
					<Row title="Reaches">
						<Value>{whom(opened.teammates, team)}</Value>
					</Row>
					<Row title="How loud" detail="The most it may ask">
						<Value>{LOUD_WORDS[opened.maxLevel]}</Value>
					</Row>
					<Row title="At most">
						<Value mono>{`${opened.rate}/hr`}</Value>
					</Row>
					<Row title="Files">
						<Value>{opened.filesAllowed === true ? "Allowed" : "Not allowed"}</Value>
					</Row>
				</Group>
				{refusal !== null && <Refusal {...refusal} />}
				<RemoveFoot
					label="Remove source"
					question={`Remove ${opened.name}?`}
					detail="Its notes stop arriving"
					note="Teammates can propose it again"
					busy={busy}
					onRemove={() => void apply(() => wire.command("inbound.remove", { id: opened.id })).then(() => setOpen(null))}
				/>
			</SettingsPage>
		);
	}

	const muted = (sources ?? []).filter((one) => one.muted === true).length;
	return (
		<SettingsPage
			title="Inbound"
			meta={sources === null ? undefined : `${count(sources.length, "source")}${muted > 0 ? ` · ${muted} muted` : ""}`}
			scope={where}
			docs="use/teammates-together/#inbound-sources"
			onBack={onBack}
		>
			<Group title="Sources" count={sources?.length}>
				{sources === null ? (
					<EmptyRow>{refusal === null ? "Reading…" : "Not available"}</EmptyRow>
				) : sources.length === 0 ? (
					<EmptyRow>None yet</EmptyRow>
				) : (
					sources.map((source) => (
						<SplitRow
							key={source.id}
							glyph={<Glyph state={source.muted === true ? "off" : "on"} label={source.muted === true ? "Muted" : "Heard"} />}
							dim={source.muted === true}
							title={source.name}
							tag={LEVEL_WORDS[source.maxLevel]}
							detail={detail(source, team)}
							label={`${source.name} details`}
							onOpen={() => setOpen(source.id)}
						>
							<Switch label={`Hear ${source.name}`} checked={source.muted !== true} disabled={busy} onChange={(on) => void apply(() => wire.command("inbound.update", { id: source.id, muted: !on }))} />
						</SplitRow>
					))
				)}
				<Footnote>Proposed by teammates · never instructions</Footnote>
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
