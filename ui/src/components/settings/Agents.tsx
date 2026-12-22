import { Fragment, useEffect, useState } from "react";
import { type Agent, canonicalAgent, FIRST_CLASS, HOTLINE, missingWords, SETUP_DOCS } from "../../agents";
import { activeDeskId } from "../../desks";
import type { HarnessUpdate } from "../../generated/contract";
import { openLink } from "../../native";
import { refreshRoomRead } from "../../roomReads";
import { Refusal, refused, type Refused } from "../../ui/Refusal";
import { cancelHarnessWait, checkHarnesses, readHarnesses, requestHarnessUpdate, useHarnesses, usersOf, whenIdle, workingNames } from "../../updates";
import { wire } from "../../wire";
import { useAgentSignIn } from "../AgentRowSignIn";
import { AgentMark, NeedKey, useDeskAgents } from "../AgentSwitcher";
import { clockTime } from "./format";
import { Group, type Scope } from "./Group";
import { AgentPage, type NewTeammates, NewTeammatesGroup, useAgentChoices } from "./NewTeammates";
import { SettingsPage } from "./Page";
import { Footnote, OpenRow, Row, TextKey, Value } from "./Rows";

/**
 * The agents on the desk chosen in the rail, whichever computer it is: which
 * are there, whether each is signed in, its version and who uses it, and
 * the one thing it needs next (a sign-in, an update, setting up). Then the
 * agent and model a new teammate starts with there.
 *
 * A sign-in is the agent's own, on that desk; its page opens in this
 * computer's browser (AgentRowSignIn.tsx).
 */
export function AgentsSection({
	defaultBackendId,
	defaultModelId,
	onBack,
	scope,
}: {
	/** The agent and model a new teammate starts with on this desk. */
	defaultBackendId: string;
	defaultModelId: string | null;
	onBack?: (() => void) | undefined;
	scope?: Scope;
}) {
	const [refusal, setRefusal] = useState<Refused | null>(null);
	const [choosing, setChoosing] = useState(false);
	const { backends, models } = useAgentChoices();
	const setting = (words: string, patch: Record<string, unknown>) => {
		setRefusal(null);
		void wire.command("settings.update", { patch }).catch((error: unknown) => setRefusal(refused(words, error)));
	};
	const teammates: NewTeammates = {
		backendId: defaultBackendId,
		modelId: defaultModelId,
		onBackend: (id) => setting("Couldn't change the agent", { defaultBackendId: id }),
		onModel: (id) => setting("Couldn't change the model", { defaultModelId: id }),
	};
	if (choosing) {
		return (
			<AgentPage teammates={teammates} backends={backends} back={{ label: "Agents", onBack: () => setChoosing(false) }} scope={scope?.desk}>
				{refusal !== null && <Refusal {...refusal} />}
			</AgentPage>
		);
	}
	return (
		<SettingsPage title="Agents" scope={scope?.desk} onBack={onBack}>
			<DeskAgents />
			<NewTeammatesGroup teammates={teammates} backends={backends} models={models} onAgent={() => setChoosing(true)} />
			{refusal !== null && <Refusal {...refusal} />}
		</SettingsPage>
	);
}

/** Where the versions stand: whether they have been read. Each agent's own state is the desk's (`HarnessUpdate.state`). */
type Listing = { k: "loading" } | { k: "ready" } | { k: "refused"; refusal: Refused };

const VERSIONS_UNREAD = "Couldn't check agent versions";

/**
 * The desk's agents in two groups: the ones there, one row each, and the
 * ones Hotline knows best that are not, each with Set up. The versions are
 * the rail's too (updates.ts), so an update started there shows here.
 */
export function DeskAgents() {
	const deskId = activeDeskId() ?? "";
	const { agents } = useDeskAgents([]);
	const { updates } = useHarnesses(deskId);
	const [listing, setListing] = useState<Listing>({ k: "loading" });
	const [checking, setChecking] = useState(false);

	const check = async () => {
		setChecking(true);
		try {
			await checkHarnesses(deskId);
			setListing({ k: "ready" });
		} catch (error) {
			setListing({ k: "refused", refusal: refused(VERSIONS_UNREAD, error) });
		} finally {
			setChecking(false);
		}
	};

	// biome-ignore lint/correctness/useExhaustiveDependencies: read once, when the page opens.
	useEffect(() => {
		let gone = false;
		void readHarnesses(deskId)
			.then((read) => {
				if (gone) return;
				setListing({ k: "ready" });
				// Never looked at yet: look now rather than show no versions.
				if (read.checkedAt === undefined) void check();
			})
			.catch((error) => !gone && setListing({ k: "refused", refusal: refused(VERSIONS_UNREAD, error) }));
		return () => {
			gone = true;
		};
	}, []);

	const shown = listing.k === "ready" ? updates : null;
	const busy = checking || shown?.harnesses.some((one) => one.state === "updating" || one.state === "checking") === true;
	const checked = checking || listing.k === "loading" ? "checking…" : shown?.checkedAt !== undefined ? clockTime(shown.checkedAt) : "not checked";
	const { here, missing } = arrange(agents, shown?.harnesses ?? []);
	return (
		<>
			<Group
				title="Agents"
				label="Agents on this desk"
				aside={checked}
				action={
					<TextKey disabled={busy || listing.k === "loading"} onClick={() => void check()}>
						Check now
					</TextKey>
				}
			>
				{here.map(({ agent, version }) => (
					<AgentRow key={agent.id} deskId={deskId} agent={agent} version={version} busy={busy} />
				))}
				{listing.k === "refused" && <Refusal {...listing.refusal} />}
			</Group>
			<Group title="Not installed">
				{missing.map((agent) => (
					<Row key={agent.id} glyph={<Face id={agent.id} />} title={agent.name}>
						<NeedKey which="set-up" onPress={() => void openLink(SETUP_DOCS).catch(() => {})} />
					</Row>
				))}
				<OpenRow external title="Other agents" onOpen={() => void openLink(SETUP_DOCS).catch(() => {})} />
			</Group>
		</>
	);
}

/**
 * The agents here and the ones missing, the first-class ones first in their
 * fixed order. Hotline Agent has nothing to install or sign in to: what it
 * runs on is Providers'. One the desk has a version of is here whatever
 * else the list says; one past the first-class that is not here is not
 * named, since the desk's catalogue holds dozens.
 */
function arrange(agents: Agent[], harnesses: HarnessUpdate[]): { here: { agent: Agent; version: HarnessUpdate | undefined }[]; missing: Agent[] } {
	const versions = new Map(harnesses.map((one) => [canonicalAgent(one.backendId), one]));
	const listed = agents.filter((agent) => agent.id !== HOTLINE && canonicalAgent(agent.id) === agent.id);
	const known = new Set(listed.map((agent) => agent.id));
	for (const [id, one] of versions) if (!known.has(id)) listed.push({ id, name: one.name, models: [] });
	const rank = (agent: Agent) => (FIRST_CLASS.includes(agent.id) ? FIRST_CLASS.indexOf(agent.id) : FIRST_CLASS.length);
	listed.sort((a, b) => rank(a) - rank(b) || a.name.localeCompare(b.name));
	const isHere = (agent: Agent) => agent.installed === true || versions.has(agent.id) || agent.signIn === true || (agent.unavailable !== undefined && missingWords(agent.unavailable).startsWith("Needs "));
	return {
		here: listed.filter(isHere).map((agent) => ({ agent, version: versions.get(agent.id) })),
		missing: listed.filter((agent) => !isHere(agent) && FIRST_CLASS.includes(agent.id)),
	};
}

function Face({ id }: { id: string }) {
	return (
		<span className="set-face">
			<AgentMark id={id} />
		</span>
	);
}

/** What an agent's version says of where it stands, from the desk's one state. */
export function harnessValue(harness: HarnessUpdate): string {
	switch (harness.state) {
		case "checking":
			return "Checking…";
		case "upToDate":
			return "Up to date";
		case "available":
			// Another program with its own sign-in, not a newer version: a switch.
			if (harness.switchTo) return `Switch to ${harness.switchTo}`;
			// Behind, with no way to update it here: it is updated outside Hotline.
			if (!harness.canUpdate) return harness.latest ? `Update to ${harness.latest} outside Hotline` : "Update outside Hotline";
			return harness.latest ? `${harness.latest} is available` : "Update available";
		case "unknown":
			return "Can't tell if it's current";
		case "updating":
			return "Updating…";
		case "updated":
			return "Updated";
		case "failed":
			return "Update failed";
	}
}

/**
 * One agent: its name over where it stands (signed out, or what it needs to
 * run), its version and who uses it; at the right the one thing to do: its
 * sign-in while it wants one, else its update. A sign-in that went wrong
 * offers both, since an agent too old for its provider's login needs the
 * update first. Update runs on the desk once the teammates on it are idle;
 * a teammate on it gets it at its next start.
 */
function AgentRow({ deskId, agent, version, busy }: { deskId: string; agent: Agent; version: HarnessUpdate | undefined; busy: boolean }) {
	const { waiting, roster, outcomes } = useHarnesses(deskId);
	const signIn = useAgentSignIn({ backendId: agent.id, name: agent.name, onLanded: () => refreshRoomRead("backends.list") });
	const wantsSignIn = agent.unavailable === undefined && agent.signIn === true;
	const line = wantsSignIn ? signIn.line : null;
	const stands = agent.unavailable !== undefined ? missingWords(agent.unavailable) : line !== null ? line.text : agent.checking === true ? "Checking" : wantsSignIn ? "Signed out" : undefined;
	const on = usersOf(roster, agent.id);
	const users = on.length > 0 ? `Used by ${on.map((entry) => entry.persona.name).join(", ")}` : undefined;
	const versions = version === undefined ? undefined : version.state === "available" && version.latest && version.version ? `${version.version} → ${version.latest}` : version.version;
	const parts = [
		{ key: "stands", words: stands, mono: false },
		{ key: "version", words: versions, mono: true },
		{ key: "users", words: users, mono: false },
	].filter((part) => part.words !== undefined && part.words !== "");

	const outcome = outcomes[agent.id];
	const stale = outcome?.kind === "stale" ? outcome.before : null;
	// Update is offered only where there is one to have: behind, failed, unknown, or still stale after one.
	const offered = version?.canUpdate === true && (version.state === "available" || version.state === "failed" || version.state === "unknown" || stale !== null);
	const signInKey = wantsSignIn && signIn.key !== null ? (
		<TextKey label={signIn.key.label} onClick={signIn.key.press}>
			{signIn.key.text}
		</TextKey>
	) : null;
	return (
		<section className="set-unit" aria-label={agent.name}>
			<Row
				glyph={<Face id={agent.id} />}
				title={agent.name}
				tone={line?.tone === "danger" ? "danger" : undefined}
				tip={line?.said ?? parts.map((part) => part.words).join(" · ")}
				detail={parts.map((part, at) => (
					<Fragment key={part.key}>
						{at > 0 && " · "}
						{part.mono ? <span className="set-mono">{part.words}</span> : part.words}
					</Fragment>
				))}
			>
				{version === undefined || (signInKey !== null && line?.tone !== "danger") ? (
					signInKey
				) : waiting.includes(agent.id) ? (
					<>
						<Value tone="quiet">{whenIdle("Updates", workingNames(on))}</Value>
						<TextKey onClick={() => cancelHarnessWait(deskId, version.backendId)}>Cancel</TextKey>
					</>
				) : (
					<>
						{offered ? (
							<>
								{stale !== null && <Value tone="warn">{`Still ${stale} after updating`}</Value>}
								<TextKey disabled={busy} onClick={() => requestHarnessUpdate(deskId, version)}>
									{stale !== null ? "Retry" : version.switchTo ? "Switch" : "Update"}
								</TextKey>
							</>
						) : (
							signInKey === null && <Value tone="quiet">{harnessValue(version)}</Value>
						)}
						{signInKey}
					</>
				)}
			</Row>
			{version?.state === "failed" && version.detail && <Refusal message="Update failed" detail={version.detail} />}
			{version?.state === "updated" && stale === null && version.detail && <Footnote tone="accent">{version.detail}</Footnote>}
			{signIn.sheet}
		</section>
	);
}
