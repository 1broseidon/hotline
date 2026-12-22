import { useEffect, useRef, useState } from "react";
import type { AlwaysGrant, McpPolicy, Persona, WebSearchProviderStatus } from "../../generated/contract";
import { openLink } from "../../native";
import { envToLines, linesToEnv } from "../../envLines";
import type { McpHttpAuth, McpServer } from "../../mcp";
import type { McpOAuthStatus } from "../../wire";
import { HoldButton } from "../../ui/HoldButton";
import { Refusal } from "../../ui/Refusal";
import { Segmented } from "../../ui/Segmented";
import { wire } from "../../wire";
import { McpPasteBack } from "../McpPasteBack";
import { namesSaid } from "../teammate/Always";
import { onServer } from "../../serverFiles";
import { activeDeskId, wireFor } from "../../desks";
import { beginReturn, cancelReturn, waitForReturn } from "../../signinReturn";
import { hostOf } from "./format";
import { Group, type Scope } from "./Group";
import { SpaceToolsGroups } from "./SpaceTools";
import { type Back, SettingsPage } from "./Page";
import { EmptyRow, Footnote, FormFoot, FormRow, Glyph, MoreKey, OpenRow, PrimaryButton, RemoveFoot, Row, SplitRow, Switch, SwitchRow, TextKey } from "./Rows";

type AuthMode = "none" | "oauth" | "bearer" | "header";

type ServerDraft = {
	name: string;
	kind: "stdio" | "http";
	command: string;
	url: string;
	authMode: AuthMode;
	/** The header a custom-header server sends its token in. */
	headerName: string;
	/** A token to save; empty on an edit keeps the one already saved. Never part of the server. */
	secret: string;
};

const EMPTY_DRAFT: ServerDraft = { name: "", kind: "stdio", command: "", url: "", authMode: "none", headerName: "", secret: "" };

function authModeOf(auth: McpHttpAuth): AuthMode {
	return auth.mode === "oauth" || auth.mode === "bearer" || auth.mode === "header" ? auth.mode : "none";
}

function headerNameOf(auth: McpHttpAuth): string {
	const name = (auth as { name?: unknown }).name;
	return typeof name === "string" ? name : "";
}

/** A server that sends a pasted token, kept in the vault rather than in the server. */
function holdsToken(auth: McpHttpAuth): boolean {
	return auth.mode === "bearer" || auth.mode === "header";
}

/** A teammate as settings name it, with what a new tool server reaches of it. */
export type TeamMember = {
	id: string;
	name: string;
	avatar?: Persona["avatar"];
	mcpPolicy?: McpPolicy;
	always?: AlwaysGrant[];
};

/**
 * A server added to the desk reaches every teammate granted all of them:
 * the one line saying which of those take work from colleagues without
 * asking, whose work now reaches it too. Null when none does.
 */
export function newServerLine(team: readonly TeamMember[]): string | null {
	const reached = team.filter((one) => one.mcpPolicy?.mode === "all" && (one.always ?? []).some((grant) => grant.inForce));
	if (reached.length === 0) return null;
	return `Also reached unasked via ${namesSaid(reached.map((one) => one.name))}`;
}

/** A server's line: where it runs and how it signs in, never its command line or its URL. */
function serverLine(server: McpServer): string {
	if (server.type === "stdio") return `Command · ${server.command.split("/").pop() ?? server.command}`;
	if (server.urlNeedsRepair) return "Re-enter its URL";
	return hostOf(server.url);
}

/**
 * Where each signing-in server's sign-in stands, read once as the list
 * opens (`mcp.auth_status`, as its page reads it): the list's glyphs say
 * only what the desk said. A server that signs in with nothing has none.
 */
function useSignIns(servers: McpServer[]): Record<string, McpOAuthStatus["status"]> {
	const [states, setStates] = useState<Record<string, McpOAuthStatus["status"]>>({});
	const ids = servers
		.filter((one) => one.type === "http" && one.auth.mode !== "none" && !one.urlNeedsRepair)
		.map((one) => one.id)
		.join("\n");
	useEffect(() => {
		let gone = false;
		for (const id of ids === "" ? [] : ids.split("\n")) {
			void wire
				.command("mcp.auth_status", { serverId: id })
				.then((status) => !gone && status?.status !== undefined && setStates((was) => ({ ...was, [id]: status.status })))
				.catch(() => {});
		}
		return () => {
			gone = true;
		};
	}, [ids]);
	return states;
}

function signInGlyph(state: McpOAuthStatus["status"] | undefined, server: McpServer) {
	if (state === undefined) return undefined;
	const words = signInWords(state, server);
	return <Glyph state={state === "signed_in" ? "on" : state === "failed" ? "broken" : state === "pending" ? "warn" : "off"} label={words} />;
}

function signInWords(state: McpOAuthStatus["status"] | undefined, server: McpServer): string | undefined {
	if (state === undefined) return undefined;
	// A token server's "signed in" is the vault holding its token.
	if (server.type === "http" && holdsToken(server.auth)) return state === "signed_in" ? "token saved" : "no token";
	return state === "signed_in" ? "signed in" : state === "pending" ? "signing in" : state === "failed" ? "sign-in failed" : "signed out";
}

/** A server the person has to see to: its URL needs entering again. */
function needsYou(server: McpServer): boolean {
	return server.type === "http" && server.urlNeedsRepair === true;
}

/**
 * Tools: the MCP servers the room has, drawn the way Providers is: a row
 * per server opens its page, where it is edited and, at the foot, removed;
 * adding is a page of its own. Then web search, a switch per provider, and
 * a page per provider for its key. Which teammate may use a server is a
 * different question, answered on that teammate. In a Space, which servers
 * are shared and with whom on other desks (`SpaceToolsGroups`).
 */
export function ToolsSection({
	servers,
	linkPreviews,
	team = [],
	onBack,
	scope,
}: {
	servers: McpServer[];
	/** Whether the desk reads the pages agents link to, for a card, its picture and the site's icon. */
	linkPreviews: boolean;
	team?: readonly TeamMember[];
	onBack?: (() => void) | undefined;
	scope?: Scope;
}) {
	const [refusal, setRefusal] = useState<string | null>(null);
	const [adding, setAdding] = useState(false);
	// Said once a server is added, under the list.
	const [added, setAdded] = useState<string | null>(null);
	const [open, setOpen] = useState<string | null>(null);
	const [search, setSearch] = useState<string | null>(null);
	const [writing, setWriting] = useState(false);
	const where = scope?.desk;
	const web = useWebSearch();
	const signIns = useSignIns(servers);

	const persist = async (next: McpServer[]): Promise<boolean> => {
		setWriting(true);
		setRefusal(null);
		try {
			await wire.command("settings.update", { patch: { mcpServers: next } });
			return true;
		} catch (error) {
			setRefusal(error instanceof Error ? error.message : String(error));
			return false;
		} finally {
			setWriting(false);
		}
	};
	const back: Back = { label: "Tools", onBack: () => {
		setOpen(null);
		setAdding(false);
		setSearch(null);
		setRefusal(null);
	} };

	const opened = servers.find((one) => one.id === open);
	if (opened !== undefined) {
		return (
			<ServerPage
				server={opened}
				writing={writing}
				back={back}
				onSave={(next) => void persist(servers.map((one) => (one.id === opened.id ? next : one))).then((ok) => ok && setOpen(null))}
				onRemove={() => void persist(servers.filter((one) => one.id !== opened.id)).then((ok) => ok && setOpen(null))}
				refusal={refusal}
				where={where}
			/>
		);
	}
	if (adding) {
		return (
			<SettingsPage title="Add server" back={back} scope={where}>
				<ServerForm
					submit="Add server"
					writing={writing}
					onSubmit={(next) =>
						void persist([...servers, next]).then((ok) => {
							if (!ok) return;
							setAdding(false);
							setAdded(newServerLine(team));
						})
					}
					onCancel={() => setAdding(false)}
				/>
				{refusal !== null && <Refusal message={refusal} />}
			</SettingsPage>
		);
	}
	const searching = web.providers?.find((one) => one.provider === search);
	if (searching !== undefined) {
		return <WebSearchPage provider={searching} web={web} back={back} where={where} />;
	}

	const ordered = [...servers].sort((a, b) => Number(needsYou(b)) - Number(needsYou(a)));
	// The servers and link previews are the room's (`settings.update` on the
	// active desk), and web search is the desk's (`websearch.*`).
	return (
		<SettingsPage
			title="Tools"
			scope={where}
			docs="setup/tools/#web-search"
			onBack={onBack}
		>
			<Group title="MCP servers" action={<TextKey onClick={() => setAdding(true)}>Add server</TextKey>}>
				{servers.length === 0 ? (
					<EmptyRow>No servers yet</EmptyRow>
				) : (
					ordered.map((server) => (
						<OpenRow
							key={server.id}
							glyph={needsYou(server) ? <Glyph state="warn" label="Needs its URL" /> : signInGlyph(signIns[server.id], server)}
							title={server.name}
							detail={[serverLine(server), signInWords(signIns[server.id], server)].filter(Boolean).join(" · ")}
							tone={needsYou(server) ? "warn" : undefined}
							onOpen={() => setOpen(server.id)}
						/>
					))
				)}
				<Footnote>Allowed per teammate</Footnote>
				{added !== null && <Footnote tone="accent">{added}</Footnote>}
			</Group>
			<SpaceToolsGroups servers={servers} />
			<WebSearchGroup web={web} onOpen={setSearch} />
			{/* Off, the desk contacts no site an agent linked to: no card, picture or icon. Each desk's own (Shield), as it is the desk that reaches out. */}
			<Group title="Links">
				<SwitchRow
					title="Link previews"
					checked={linkPreviews}
					switchTip="Cards, pictures, icons"
					onChange={(on) => {
						setRefusal(null);
						wire.command("settings.update", { patch: { linkPreviews: on ? null : false } }).catch((error: unknown) => setRefusal(error instanceof Error ? error.message : String(error)));
					}}
				/>
			</Group>
			{refusal !== null && <Refusal message={refusal} />}
		</SettingsPage>
	);
}

type WebSearch = {
	providers: WebSearchProviderStatus[] | null;
	busy: boolean;
	refusal: string | null;
	apply(run: () => Promise<{ providers: WebSearchProviderStatus[] }>): Promise<boolean>;
};

/** The desk's web search providers, read once, and the way to change one. */
function useWebSearch(): WebSearch {
	const [providers, setProviders] = useState<WebSearchProviderStatus[] | null>(null);
	const [busy, setBusy] = useState(false);
	const [refusal, setRefusal] = useState<string | null>(null);

	useEffect(() => {
		void wire
			.command("websearch.status", {})
			.then((status) => setProviders(status.providers))
			.catch((error: Error) => setRefusal(error.message));
	}, []);

	const apply = async (run: () => Promise<{ providers: WebSearchProviderStatus[] }>): Promise<boolean> => {
		setBusy(true);
		setRefusal(null);
		try {
			setProviders((await run()).providers);
			return true;
		} catch (error) {
			setRefusal(error instanceof Error ? error.message : String(error));
			return false;
		} finally {
			setBusy(false);
		}
	};
	return { providers, busy, refusal, apply };
}

/**
 * Web search: every teammate has it, keyless. A row per provider, tried in
 * this order, its switch the desk's (off stays off for every teammate). A
 * key is optional and changed on the provider's page, which the row's words
 * open; the key goes to the keychain, never shown again. A provider with a
 * key is tried first. SearXNG is the person's own instance: until the desk
 * holds its URL its row offers Set up, not a switch.
 */
function WebSearchGroup({ web, onOpen }: { web: WebSearch; onOpen(provider: string): void }) {
	const { providers, busy, refusal, apply } = web;
	return (
		<Group title="Web search" aside={providers === null ? undefined : `${providers.filter((one) => one.enabled).length} on`}>
			{providers === null ? (
				<EmptyRow>{refusal === null ? "Reading…" : "Not available"}</EmptyRow>
			) : (
				providers.map((one) => {
					const unset = one.takesUrl === true && one.url === undefined;
					return (
						<SplitRow
							key={one.provider}
							title={one.name}
							detail={providerDetail(one)}
							label={`${one.name} settings`}
							onOpen={() => onOpen(one.provider)}
						>
							{unset ? (
								// Not set up: its page is the one thing to do, said as the row's value.
								<span className="set-value set-value-slotted">Set up</span>
							) : (
								<Switch
									label={`Search with ${one.name}`}
									checked={one.enabled}
									disabled={busy}
									onChange={(on) => void apply(() => wire.command("websearch.set_enabled", { provider: one.provider, enabled: on }))}
								/>
							)}
						</SplitRow>
					);
				})
			)}
			<Footnote>Switches apply to every teammate</Footnote>
			{refusal !== null && <Refusal message={refusal} />}
		</Group>
	);
}

/** What a provider's row says under its name: the instance it searches, or whose key it uses. */
function providerDetail(provider: WebSearchProviderStatus): string {
	if (!provider.takesUrl) return provider.hasKey ? "Your key" : "Works without a key";
	if (provider.url === undefined) return "Needs its URL";
	return hostOf(provider.url);
}

/**
 * One search provider's page: its switch, and its key; SearXNG's instance
 * URL too. A key is saved once and never shown again; a blank URL takes the
 * instance away and switches it off.
 */
function WebSearchPage({ provider, web, back, where }: { provider: WebSearchProviderStatus; web: WebSearch; back: Back; where: string | undefined }) {
	const { busy, refusal, apply } = web;
	const [url, setUrl] = useState(provider.url ?? "");
	const [key, setKey] = useState("");
	const takesUrl = provider.takesUrl === true;
	const changed = (takesUrl && url.trim() !== (provider.url ?? "")) || key.trim() !== "";
	const save = async () => {
		const nextUrl = url.trim();
		const nextKey = key.trim();
		const saved =
			(!takesUrl || nextUrl === (provider.url ?? "") || (await apply(() => wire.command("websearch.set_url", nextUrl === "" ? { provider: provider.provider } : { provider: provider.provider, url: nextUrl })))) &&
			(nextKey === "" || (await apply(() => wire.command("websearch.set_key", { provider: provider.provider, key: nextKey }))));
		if (saved) {
			setKey("");
			back.onBack();
		}
	};
	return (
		<SettingsPage
			title={provider.name}
			back={back}
			meta={[provider.enabled ? "On" : "Off", provider.hasKey ? "your key" : "no key"].join(" · ")}
			scope={where}
		>
			<Group title="Search">
				<SwitchRow
					title={`Search with ${provider.name}`}
					detail={takesUrl && provider.url === undefined ? "Set its URL first" : "For every teammate"}
					checked={provider.enabled}
					disabled={busy || (takesUrl && provider.url === undefined)}
					onChange={(on) => void apply(() => wire.command("websearch.set_enabled", { provider: provider.provider, enabled: on }))}
				/>
			</Group>
			<form
				onSubmit={(event) => {
					event.preventDefault();
					if (changed) void save();
				}}
			>
				<Group title={takesUrl ? "Instance" : "Key"}>
					{takesUrl && (
						<FormRow wide label="URL" htmlFor={`${provider.provider}-url`}>
							<input
								id={`${provider.provider}-url`}
								className="field font-mono text-sm"
								placeholder="http://localhost:8888"
								spellCheck={false}
								value={url}
								disabled={busy}
								onChange={(event) => setUrl(event.target.value)}
							/>
						</FormRow>
					)}
					<FormRow label="API key" htmlFor={`${provider.provider}-key`}>
						<input
							id={`${provider.provider}-key`}
							type="password"
							className="field font-mono text-sm"
							aria-label={`${provider.name} API key`}
							placeholder={provider.hasKey ? "Saved · paste to replace" : "Optional"}
							autoComplete="new-password"
							spellCheck={false}
							value={key}
							disabled={busy}
							onChange={(event) => setKey(event.target.value)}
						/>
					</FormRow>
				</Group>
				<FormFoot note="Kept in the keychain">
					<PrimaryButton type="submit" disabled={busy || !changed}>
						Save
					</PrimaryButton>
				</FormFoot>
			</form>
			{refusal !== null && <Refusal message={refusal} />}
			{provider.hasKey && (
				<RemoveFoot
					label="Remove"
					question={`Remove the ${provider.name} key?`}
					detail="Search uses no key after this"
					note="Gone from the keychain"
					busy={busy}
					onRemove={() => void apply(() => wire.command("websearch.set_key", { provider: provider.provider }))}
				/>
			)}
		</SettingsPage>
	);
}

/** One server's page: its fields, how it signs in, and the way out at the foot. */
function ServerPage({
	server,
	writing,
	refusal,
	where,
	back,
	onSave,
	onRemove,
}: {
	server: McpServer;
	writing: boolean;
	refusal: string | null;
	where: string | undefined;
	back: Back;
	onSave(next: McpServer): void;
	onRemove(): void;
}) {
	return (
		<SettingsPage title={server.name} back={back} meta={serverLine(server)} scope={where}>
			<ServerForm submit="Save" server={server} writing={writing} onSubmit={onSave} />
			{server.type === "http" && server.auth.mode === "oauth" && <McpOAuthControls server={server} />}
			{server.type === "http" && holdsToken(server.auth) && <McpTokenControls server={server} />}
			{refusal !== null && <Refusal message={refusal} />}
			<RemoveFoot label="Remove" question={`Remove ${server.name}?`} detail="Teammates lose its tools" note="Gone at next start" busy={writing} onRemove={onRemove} />
		</SettingsPage>
	);
}

/**
 * How the browser's return comes back from a sign-in this page started on a
 * desk on a server: caught by the app (`listening`), or pasted because the
 * port is in use here (`taken`) or the app stopped listening (`ended`).
 */
type Returning = { loginId: string; port: string; way: "listening" | "taken" | "ended" };

export function McpOAuthControls({ server }: { server: Extract<McpServer, { type: "http" }> }) {
	const [status, setStatus] = useState<McpOAuthStatus | null>(null);
	const [busy, setBusy] = useState(false);
	const [refusal, setRefusal] = useState<string | null>(null);
	const [returning, setReturning] = useState<Returning | null>(null);
	/** The person asked for the paste prompt while the app was still listening. */
	const [pasting, setPasting] = useState(false);
	/** What the desk said to a caught return it refused; it names no address. */
	const [caughtRefused, setCaughtRefused] = useState<string | null>(null);
	/** The sign-in the app is listening for, so leaving the page stops it. */
	const listeningFor = useRef<string | null>(null);

	const refresh = async () => {
		try {
			setStatus(await wire.command("mcp.auth_status", { serverId: server.id }));
		} catch (error) {
			setRefusal(error instanceof Error ? error.message : String(error));
		}
	};

	// biome-ignore lint/correctness/useExhaustiveDependencies: refresh reads only server.id, which is what restarts the poll.
	useEffect(() => {
		void refresh();
		const timer = window.setInterval(() => void refresh(), 2_000);
		return () => window.clearInterval(timer);
	}, [server.id]);

	const stopListening = () => {
		if (listeningFor.current !== null) cancelReturn(listeningFor.current);
		listeningFor.current = null;
	};
	// biome-ignore lint/correctness/useExhaustiveDependencies: stopping reads only the ref, and only leaving the page stops it here.
	useEffect(() => stopListening, []);
	// biome-ignore lint/correctness/useExhaustiveDependencies: only a sign-in that is no longer pending stops the app listening.
	useEffect(() => {
		if (status?.status !== "pending") stopListening();
	}, [status?.status]);

	/**
	 * Hands a caught return to the desk that started the sign-in, as a paste
	 * would be: on that desk's own wire, whichever desk is open by then.
	 */
	const handOn = async (deskId: string, loginId: string) => {
		const callbackUrl = await waitForReturn(loginId);
		// A return for a sign-in this page has since stopped or replaced is handed to no one.
		const current = listeningFor.current === loginId;
		if (current) listeningFor.current = null;
		if (callbackUrl === null || !current) {
			setReturning((now) => (now?.loginId === loginId ? { ...now, way: "ended" } : now));
			return;
		}
		try {
			setStatus(await wireFor(deskId).command("mcp.auth_callback", { loginId, callbackUrl }));
		} catch (error) {
			setCaughtRefused(error instanceof Error ? error.message : String(error));
			setReturning((now) => (now?.loginId === loginId ? { ...now, way: "ended" } : now));
		}
	};

	/** On a desk on a server, the app listens for the return before the browser opens. */
	const listen = async (next: McpOAuthStatus) => {
		const deskId = activeDeskId();
		if (!onServer() || deskId === null || next.loginId === undefined || next.authorizationUrl === undefined || next.redirectUri === undefined) return;
		stopListening();
		const loginId = next.loginId;
		const began = await beginReturn(deskId, loginId, next.authorizationUrl, { redirectUri: next.redirectUri });
		setPasting(false);
		setCaughtRefused(null);
		setReturning({ loginId, port: portOf(next.redirectUri), way: began === "ready" ? "listening" : began === "taken" ? "taken" : "ended" });
		if (began === "ready") {
			listeningFor.current = loginId;
			void handOn(deskId, loginId);
		}
	};

	const signIn = async () => {
		setBusy(true);
		setRefusal(null);
		try {
			const next = await wire.command("mcp.auth_start", { serverId: server.id });
			setStatus(next);
			await listen(next);
			if (next.authorizationUrl) await openLink(next.authorizationUrl);
		} catch (error) {
			setRefusal(error instanceof Error ? error.message : String(error));
		} finally {
			setBusy(false);
		}
	};

	const signOut = async () => {
		setBusy(true);
		setRefusal(null);
		try {
			await wire.command("mcp.auth_sign_out", { serverId: server.id });
			await refresh();
		} catch (error) {
			setRefusal(error instanceof Error ? error.message : String(error));
		} finally {
			setBusy(false);
		}
	};

	const state = status?.status ?? "signed_out";
	const title = state === "signed_in" ? "Signed in" : state === "pending" ? "Signing in…" : state === "failed" ? "Sign-in failed" : "Signed out";
	// One line, never the title again: what to do, or nothing.
	const detail = state === "pending" ? "Finish in your browser" : state === "failed" ? "Sign in again" : state === "signed_out" ? "No saved sign-in" : undefined;

	return (
		<Group title="Account">
			<Row
				glyph={<Glyph state={state === "signed_in" ? "on" : state === "failed" ? "broken" : state === "pending" ? "warn" : "off"} label={title} />}
				title={title}
				detail={detail}
				tone={state === "failed" ? "danger" : undefined}
			>
				{state === "signed_out" ? (
					<TextKey disabled={busy} onClick={() => void signIn()}>
						Sign in
					</TextKey>
				) : (
					<MoreKey
						label="Sign-in"
						entries={[
							{ kind: "item", id: "sign-in", text: state === "signed_in" ? "Reconnect" : "Sign in again", disabled: busy || state === "pending", onSelect: () => void signIn() },
							{ kind: "item", id: "sign-out", text: "Sign out", danger: true, disabled: busy, onSelect: () => void signOut() },
						]}
					/>
				)}
			</Row>
			{/* On a server's desk the provider's redirect lands on the wrong computer's loopback (BRO-154): the app catches it, or the person pastes it. */}
			{onServer() && state === "pending" && status?.loginId !== undefined && (
				<PasteOrCatch
					loginId={status.loginId}
					returning={returning?.loginId === status.loginId ? returning : null}
					pasting={pasting}
					onPaste={() => setPasting(true)}
					onStatus={setStatus}
				/>
			)}
			{caughtRefused !== null && state === "pending" && <Refusal message="Sign-in not finished" detail={caughtRefused} />}
			{state === "failed" && status?.error !== undefined && <Refusal message="Sign-in failed" detail={status.error} />}
			{refusal !== null && <Refusal message={refusal} />}
		</Group>
	);
}

/** The port a redirect names, for the line that says it is in use here. */
function portOf(redirectUri: string): string {
	try {
		return new URL(redirectUri).port;
	} catch {
		return "";
	}
}

/**
 * The paste prompt, as before, unless the app is listening for the return:
 * then only the way to it, for a browser that did not come back.
 */
function PasteOrCatch({
	loginId,
	returning,
	pasting,
	onPaste,
	onStatus,
}: {
	loginId: string;
	returning: Returning | null;
	pasting: boolean;
	onPaste(): void;
	onStatus(status: McpOAuthStatus): void;
}) {
	if (returning?.way === "listening" && !pasting) {
		return (
			<>
				<p className="group-hint">Did not come back?</p>
				<div className="mt-3 flex justify-end">
					<TextKey onClick={onPaste}>Paste</TextKey>
				</div>
			</>
		);
	}
	return (
		<>
			{returning?.way === "taken" && <p className="group-hint">Port {returning.port} in use here</p>}
			<McpPasteBack loginId={loginId} onStatus={onStatus} />
		</>
	);
}

/** Whether the vault holds a token for this server, and the way to forget it. */
function McpTokenControls({ server }: { server: Extract<McpServer, { type: "http" }> }) {
	const [saved, setSaved] = useState<boolean | null>(null);
	const [busy, setBusy] = useState(false);
	const [refusal, setRefusal] = useState<string | null>(null);

	const refresh = async () => {
		try {
			const status = await wire.command("mcp.auth_status", { serverId: server.id });
			setSaved(status.status === "signed_in");
		} catch (error) {
			setRefusal(error instanceof Error ? error.message : String(error));
		}
	};

	// biome-ignore lint/correctness/useExhaustiveDependencies: refresh reads only server.id, which is what restarts the poll.
	useEffect(() => {
		void refresh();
		const timer = window.setInterval(() => void refresh(), 2_000);
		return () => window.clearInterval(timer);
	}, [server.id]);

	const forget = async () => {
		setBusy(true);
		setRefusal(null);
		try {
			await wire.command("mcp.auth_sign_out", { serverId: server.id });
			await refresh();
		} catch (error) {
			setRefusal(error instanceof Error ? error.message : String(error));
		} finally {
			setBusy(false);
		}
	};

	return (
		<Group title="Token">
			<Row
				glyph={saved === null ? undefined : <Glyph state={saved ? "on" : "off"} />}
				title={saved === true ? "Token saved" : saved === false ? "No token saved" : "Reading…"}
				detail={saved === true ? "Sent on every request" : "Not connected"}
			>
				{/* Nothing asked it before the hold either, so the keyboard's press forgets at once too. */}
				<HoldButton done="Forgotten" disabled={busy || saved !== true} onHeld={() => void forget()} onAsk={() => void forget()}>
					Forget
				</HoldButton>
			</Row>
			{refusal !== null && <Refusal message={refusal} />}
		</Group>
	);
}

/** The server's fields: one form for adding and for the page. */
function ServerForm({
	submit,
	server,
	writing,
	onSubmit,
	onCancel,
}: {
	submit: string;
	server?: McpServer;
	writing: boolean;
	onSubmit(next: McpServer): void;
	onCancel?: () => void;
}) {
	const [draft, setDraft] = useState<ServerDraft>(() =>
		server === undefined
			? EMPTY_DRAFT
			: server.type === "stdio"
				? { name: server.name, kind: "stdio", command: [server.command, ...server.args].join(" "), url: "", authMode: "none", headerName: "", secret: "" }
				: {
					name: server.name,
					kind: "http",
					command: "",
					url: server.url,
					authMode: authModeOf(server.auth),
					headerName: headerNameOf(server.auth),
					secret: "",
				},
	);
	const [refusal, setRefusal] = useState<string | null>(null);
	const savedLaunch = server?.type === "stdio" && (!!server.credentialRef || !!server.launchValuesPending);
	const [replaceLaunch, setReplaceLaunch] = useState(false);
	const [environment, setEnvironment] = useState(() => (server?.type === "stdio" ? envToLines(server.env) : ""));
	const keepLaunch = savedLaunch && !replaceLaunch;
	const nameField = useRef<HTMLInputElement>(null);
	useEffect(() => {
		if (server === undefined) nameField.current?.focus();
	}, [server]);

	const takesToken = draft.kind === "http" && (draft.authMode === "bearer" || draft.authMode === "header");
	/* A new token server needs its token now; an edit may keep the saved one. */
	const ready =
		draft.name.trim().length > 0 &&
		(draft.kind === "stdio" ? draft.command.trim().length > 0 : draft.url.trim().length > 0) &&
		(!takesToken || server !== undefined || draft.secret.length > 0) &&
		(draft.kind !== "http" || draft.authMode !== "header" || draft.headerName.trim().length > 0);

	const submitDraft = async () => {
		const name = draft.name.trim();
		let next = draft.kind === "stdio" ? stdioFromDraft(name, draft.command, server) : httpFromDraft(name, draft.url, draft, server);
		if (next.type === "stdio" && !keepLaunch) {
			const parsed = linesToEnv(environment);
			if ("error" in parsed) {
				setRefusal(parsed.error);
				return;
			}
			const { credentialRef: _savedReference, launchValuesPending: _pendingValues, ...launch } = next;
			next = { ...launch, env: parsed.env };
		}
		/* The token goes to the vault first, so the settings write that
		 * follows reattaches teammates with it in hand. */
		if (next.type === "http" && holdsToken(next.auth) && draft.secret.length > 0) {
			setRefusal(null);
			try {
				await wire.command("mcp.secret_set", { serverId: next.id, url: next.url, secret: draft.secret });
			} catch (error) {
				setRefusal(error instanceof Error ? error.message : String(error));
				return;
			}
			setDraft({ ...draft, secret: "" });
		}
		onSubmit(next);
	};

	// An edit saves only what changed: Save shows once the form differs from the server.
	const [first] = useState(() => JSON.stringify([draft, environment]));
	const dirty = server === undefined || replaceLaunch || JSON.stringify([draft, environment]) !== first;

	return (
		<form
			onSubmit={(event) => {
				event.preventDefault();
				if (!ready || writing) return;
				void submitDraft();
			}}
		>
			<Group title="Server">
				<FormRow label="Runs">
					<Segmented
						value={draft.kind}
						choices={[
							{ id: "stdio", name: "As a command", title: "Started over stdio" },
							{ id: "http", name: "At a URL", title: "Over HTTP" },
						]}
						label="Where the server runs"
						onChange={(kind) => setDraft({ ...draft, kind })}
					/>
				</FormRow>
				<FormRow label="Name" htmlFor="tool-name">
					<input id="tool-name" ref={nameField} className="field" value={draft.name} onChange={(event) => setDraft({ ...draft, name: event.target.value })} />
				</FormRow>
				{draft.kind === "stdio" ? (
					<FormRow wide label="Command" htmlFor="tool-command">
						<input
							id="tool-command"
							readOnly={keepLaunch}
							className="field font-mono text-sm"
							spellCheck={false}
							placeholder="npx -y @modelcontextprotocol/server-filesystem /some/path"
							value={draft.command}
							onChange={(event) => setDraft({ ...draft, command: event.target.value })}
						/>
					</FormRow>
				) : (
					<FormRow wide label="URL" htmlFor="tool-url">
						<input
							id="tool-url"
							className="field font-mono text-sm"
							spellCheck={false}
							placeholder="https://example.com/mcp"
							value={draft.url}
							onChange={(event) => setDraft({ ...draft, url: event.target.value })}
						/>
						{server?.type === "http" && server.urlNeedsRepair && <span className="set-hint">Re-enter a plain URL</span>}
					</FormRow>
				)}
				{draft.kind === "stdio" && savedLaunch && (
					<Row
						glyph={<Glyph state={server?.type === "stdio" && server.launchValuesPending ? "warn" : "on"} />}
						title={server?.type === "stdio" && server.launchValuesPending ? "Launch values need moving" : "Launch values kept safe"}
						detail={keepLaunch ? (server?.type === "stdio" && server.launchValuesPending ? "Unlock the keychain, retry" : "Kept on rename") : "Enter command and environment"}
					>
						<TextKey
							onClick={() => {
								setReplaceLaunch(!replaceLaunch);
								if (replaceLaunch && server?.type === "stdio") setDraft({ ...draft, command: server.command });
							}}
						>
							{keepLaunch ? "Replace" : "Keep saved"}
						</TextKey>
					</Row>
				)}
				{draft.kind === "stdio" && !keepLaunch && (
					<FormRow wide label="Environment" htmlFor="tool-environment">
						<textarea
							id="tool-environment"
							aria-label="Environment variables"
							className="field font-mono text-sm"
							rows={3}
							spellCheck={false}
							placeholder={"API_KEY=…\nROOT=/some/path"}
							value={environment}
							onChange={(event) => setEnvironment(event.target.value)}
						/>
						<span className="set-hint">One NAME=value per line</span>
					</FormRow>
				)}
				{draft.kind === "http" && (
					<FormRow label="Signs in">
						<Segmented
							value={draft.authMode}
							choices={[
								{ id: "none", name: "None", title: "Connect without credentials" },
								{ id: "oauth", name: "Account", title: "OAuth sign-in" },
								{ id: "bearer", name: "Token", title: "Bearer token" },
								{ id: "header", name: "Header", title: "Token in a header" },
							]}
							label="How the server signs in"
							onChange={(authMode) => setDraft({ ...draft, authMode })}
						/>
					</FormRow>
				)}
				{draft.kind === "http" && draft.authMode === "header" && (
					<FormRow label="Header" htmlFor="tool-header">
						<input
							id="tool-header"
							className="field font-mono text-sm"
							spellCheck={false}
							placeholder="X-API-Key"
							value={draft.headerName}
							onChange={(event) => setDraft({ ...draft, headerName: event.target.value })}
						/>
					</FormRow>
				)}
				{takesToken && (
					<FormRow label="Token" htmlFor="tool-token">
						<input
							id="tool-token"
							type="password"
							className="field font-mono text-sm"
							autoComplete="off"
							placeholder={server === undefined ? "Paste the token" : "Saved · paste to replace"}
							value={draft.secret}
							onChange={(event) => setDraft({ ...draft, secret: event.target.value })}
						/>
					</FormRow>
				)}
			</Group>
			{(dirty || onCancel !== undefined) && (
				<FormFoot>
					{onCancel !== undefined && (
						<TextKey disabled={writing} onClick={onCancel}>
							Cancel
						</TextKey>
					)}
					{dirty && (
						<PrimaryButton type="submit" disabled={writing || !ready}>
							{writing ? "Saving…" : submit}
						</PrimaryButton>
					)}
				</FormFoot>
			)}
			{refusal !== null && <Refusal message={refusal} />}
		</form>
	);
}

/** Renaming a source keeps its saved launch reference until explicitly replaced. */
function stdioFromDraft(name: string, commandLine: string, previous?: McpServer): McpServer {
	const [command, ...args] = commandLine.trim().split(/\s+/);
	const id = previous?.id ?? crypto.randomUUID();
	if (previous?.type === "stdio" && (previous.credentialRef || previous.launchValuesPending) && commandLine.trim() === previous.command) {
		return { ...previous, name };
	}
	const env = previous?.type === "stdio" ? previous.env : undefined;
	return env
		? { id, type: "stdio", name, command: command ?? "", args, env }
		: { id, type: "stdio", name, command: command ?? "", args };
}

/**
 * The server as settings hold it: the auth names a mode, never a token. An
 * edit that stays on OAuth keeps the scopes and client the server already
 * had; a pasted token lives in the vault and is not here to keep.
 */
function httpFromDraft(name: string, url: string, draft: ServerDraft, previous?: McpServer): McpServer {
	const auth: McpHttpAuth =
		draft.authMode === "oauth"
			? previous?.type === "http" && previous.auth.mode === "oauth"
				? previous.auth
				: { mode: "oauth" }
			: draft.authMode === "bearer"
				? { mode: "bearer" }
				: draft.authMode === "header"
					? { mode: "header", name: draft.headerName.trim() }
					: { mode: "none" };
	return { id: previous?.id ?? crypto.randomUUID(), type: "http", name, url: url.trim(), auth };
}
