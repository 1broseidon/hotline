import { Fragment, type ReactNode, useCallback, useEffect, useState } from "react";
import type { GrantPlace, Persona, SecretGrant, SecretService, SecretUse, SharedSecret, SharedSecretKind, UsedWith, VariableUse } from "../generated/contract";
import { Picker } from "../ui/Menu";
import { Refusal, refused, type Refused } from "../ui/Refusal";
import { Segmented } from "../ui/Segmented";
import { wire } from "../wire";
import { CookieSourcesGroup, CookiesInUse } from "./settings/CookieSettings";
import { count, hostOf, shortDate } from "./settings/format";
import { Group, type Scope } from "./settings/Group";
import { type Back, SettingsPage } from "./settings/Page";
import { EmptyRow, Footnote, FormFoot, FormRow, OpenRow, PrimaryButton, RemoveFoot, Row, TextKey, Value } from "./settings/Rows";

/** What the desk asks of a value, said here before the desk has to. */
const MIN_VALUE_CHARS = 8;

const UNREAD = "Couldn't read the keychain";
const UNSAVED = "Couldn't store secret";

/** The label a readable grant carries, and the line that confirms one. */
export const READABLE = "Readable by this teammate's programs";
/** The same, short enough to stand as a checked row's one second line at the pane's narrowest. */
const READABLE_SHORT = "Readable by its programs";

/**
 * Said before a login or passkey is given to a computer that has not shown
 * it runs its programs apart from what it is handed: such a computer hands
 * them over where those programs can read them.
 */
const TRUSTS =
	"Granting a secret to this computer trusts the teammate and its programs: they can read and send out granted variables, passwords, sign-in codes and sessions, and can use a granted passkey to sign in.";

/**
 * Whether a site is this machine (`localhost`, `*.localhost`, 127.0.0.0/8,
 * `::1`): a teammate's own program can serve a page there, so what is typed
 * or signed for it reaches that program.
 */
export function loopbackSite(site: string): boolean {
	let host: string;
	try {
		host = new URL(site.includes("://") ? site : `https://${site}`).hostname.toLowerCase();
	} catch {
		return false;
	}
	return host === "localhost" || host.endsWith(".localhost") || /^127\.\d+\.\d+\.\d+$/.test(host) || host === "[::1]" || host === "[::ffff:7f00:1]" || /^\[::ffff:7f[0-9a-f]{2}:[0-9a-f]{1,4}\]$/.test(host);
}

/**
 * Whether a secret reaches this teammate's programs readable whatever the
 * grant says: everything for a teammate that runs as the person; a plain
 * variable, or a key used with Other, whose replies nothing reviewed
 * checks; a login or passkey for a site on this machine, or going to a
 * computer that has not shown it keeps them from its programs.
 */
function readableAnyway(record: SharedSecret | undefined, asPerson: boolean, computerShown: boolean): boolean {
	if (asPerson) return true;
	switch (record?.kind) {
		case "variable":
			return record.usedWith === undefined || record.usedWith.service === "other";
		case "login":
			return !computerShown || (record.sites ?? []).some(loopbackSite);
		case "passkey":
			return !computerShown || loopbackSite(record.rpId ?? "");
		default:
			return false;
	}
}

/**
 * What the list says of a secret on its own, wherever it goes: a key used
 * with Other, or a login or passkey for a site on this machine. A plain
 * variable says it where it is granted.
 */
function readableWherever(record: SharedSecret): boolean {
	return record.kind !== "variable" || record.usedWith !== undefined ? readableAnyway(record, false, true) : false;
}

/** The services a key can be used with, from the desk's `services.json`. */
function useServices(): SecretService[] {
	const [services, setServices] = useState<SecretService[]>([]);
	useEffect(() => {
		let gone = false;
		wire
			.command("secrets.services", {})
			.then((list) => !gone && setServices(list))
			.catch(() => {});
		return () => {
			gone = true;
		};
	}, []);
	return services;
}

/** The service a key's "Used with" names, or the host the person gave. */
function usedWithName(use: VariableUse, services: readonly SecretService[]): string {
	const known = services.find((service) => service.id !== "other" && service.origins.length === use.origins.length && service.origins.every((origin) => use.origins.includes(origin)));
	return known?.name ?? use.origins.map((origin) => origin.replace(/^https:\/\//, "")).join(", ");
}

/** The service a key's start suggests: the longest prefix any service lists. */
function suggestedService(value: string, services: readonly SecretService[]): string | null {
	let best: { id: string; length: number } | null = null;
	for (const service of services)
		for (const prefix of service.prefixes)
			if (value.startsWith(prefix) && (best === null || prefix.length > best.length)) best = { id: service.id, length: prefix.length };
	return best?.id ?? null;
}

/** What a secret is for, as its row says it: never a value. */
function describe(secret: SharedSecret, services: readonly SecretService[]): string {
	switch (secret.kind) {
		case "login":
			return `Login for ${(secret.sites ?? []).join(", ")} as ${secret.username ?? "?"}${secret.totp === true ? ", with a code" : ""}`;
		case "passkey":
			return `Passkey for ${secret.rpId ?? "?"}${secret.userName !== undefined ? ` as ${secret.userName}` : ""}`;
		default:
			return secret.usedWith !== undefined ? `Key used with ${usedWithName(secret.usedWith, services)}` : "Variable";
	}
}

/** What a secret is, in four words or fewer, as its row says it: "Login · linear.app", "Key · GitHub". */
function kindLine(secret: SharedSecret, services: readonly SecretService[]): string {
	switch (secret.kind) {
		case "login": {
			const sites = (secret.sites ?? []).map(hostOf);
			return `Login · ${sites[0] ?? "?"}${sites.length > 1 ? ` +${sites.length - 1}` : ""}`;
		}
		case "passkey":
			return `Passkey · ${secret.rpId ?? "?"}`;
		default:
			return secret.usedWith !== undefined ? `Key · ${usedWithName(secret.usedWith, services)}` : "Variable";
	}
}

/** The same, short, beside a tick. */
function describeShort(secret: SharedSecret, services: readonly SecretService[], capital = false): string {
	const said = (() => {
		switch (secret.kind) {
			case "login":
				return `login for ${(secret.sites ?? []).map((site) => site.replace(/^https?:\/\//, "")).join(", ")}`;
			case "passkey":
				return `passkey for ${secret.rpId ?? "?"}`;
			default:
				return secret.usedWith !== undefined ? `key used with ${usedWithName(secret.usedWith, services)}` : "variable";
		}
	})();
	return capital ? said.charAt(0).toUpperCase() + said.slice(1) : said;
}

/**
 * The "Used with" choice for a key: none, one of the desk's services, or
 * Other with the host the key is sent to. A key's start may suggest one;
 * the person sees it picked and stores it, or picks another.
 */
function UsedWithRow({
	services,
	choice,
	host,
	suggested,
	busy,
	onChoice,
	onHost,
}: {
	services: readonly SecretService[];
	choice: string;
	host: string;
	suggested: boolean;
	busy: boolean;
	onChoice(choice: string): void;
	onHost(host: string): void;
}) {
	return (
		<>
			<FormRow label="Used with">
				<span className="set-form-inline">
					<Picker
						updown
						label="Used with"
						value={choice}
						placeholder="None"
						choices={[{ id: "none", name: "None" }, ...services.map((service) => ({ id: service.id, name: service.name }))]}
						disabled={busy}
						onChange={onChoice}
					/>
					{suggested && choice !== "none" && <span className="set-hint">Guessed from the key</span>}
				</span>
			</FormRow>
			{choice === "other" && (
				<FormRow label="Host" htmlFor="secret-host">
					<input
						id="secret-host"
						className="field font-mono text-sm"
						placeholder="api.example.com"
						autoComplete="off"
						spellCheck={false}
						value={host}
						onChange={(event) => onHost(event.target.value)}
					/>
				</FormRow>
			)}
		</>
	);
}

/** A "Used with" choice as the desk takes it, or none. */
function chosen(choice: string, host: string): UsedWith | undefined {
	if (choice === "none") return undefined;
	return choice === "other" ? { service: "other", host: host.trim() } : { service: choice };
}

/**
 * Settings → Secrets: what the operator keeps for teammates' computers to
 * use without ever seeing. A variable is a key or token under the name that
 * becomes an environment variable. A login is a username and password, with
 * a code seed when the site asks for one, typed by the computer only on the
 * login's own sites. A passkey is the teammate's own, made by its computer's
 * browser under an arming the operator starts in that teammate's pane (see
 * `PasskeyArm`), listed here once made, and revoked by unticking it on the
 * teammate, removing it here, or deleting it at the site. Every value is
 * written once and never shown again, here or to a teammate. Which teammate
 * gets which is decided on that teammate, under its computer, one tick per
 * name. Under them, the browsers Hotline may read cookies from, and who
 * holds the person's cookies now. Every command here is desk-seat only.
 */
export function SecretsSection({
	onBack,
	team = [],
	onOpenTeammate,
	scope,
}: {
	onBack?: (() => void) | undefined;
	team?: readonly { id: string; avatar?: Persona["avatar"] }[];
	onOpenTeammate?: ((personaId: string) => void) | undefined;
	scope?: Scope;
}) {
	const [stored, setStored] = useState<SharedSecret[] | null>(null);
	const [refusal, setRefusal] = useState<Refused | null>(null);
	// Which kind is being added, if one is.
	const [adding, setAdding] = useState<SharedSecretKind | null>(null);
	// The name being replaced, if one is.
	const [editing, setEditing] = useState<string | null>(null);
	// The key whose "Used with" is being changed, if one is.
	const [using, setUsing] = useState<string | null>(null);
	// The secret whose page is open.
	const [open, setOpen] = useState<string | null>(null);
	const [busy, setBusy] = useState(false);
	const services = useServices();

	const refresh = useCallback(() => {
		void wire
			.command("secrets.list", {})
			.then(setStored)
			.catch((error: unknown) => setRefusal(refused(UNREAD, error)));
	}, []);

	useEffect(() => {
		refresh();
	}, [refresh]);

	const close = () => {
		setAdding(null);
		setEditing(null);
		setUsing(null);
	};

	const storeVariable = async (name: string, value: string, usedWith?: UsedWith) => {
		setBusy(true);
		setRefusal(null);
		try {
			await wire.command("secrets.set", { name, value, ...(usedWith !== undefined ? { usedWith } : {}) });
			close();
			refresh();
		} catch (error) {
			setRefusal(refused(UNSAVED, error));
		} finally {
			setBusy(false);
		}
	};

	const storeLogin = async (name: string, sites: string[], username: string, password: string, totp: string | null, use: SecretUse) => {
		setBusy(true);
		setRefusal(null);
		try {
			await wire.command("secrets.login.set", { name, sites, username, password, use, ...(totp !== null ? { totp } : {}) });
			close();
			refresh();
		} catch (error) {
			setRefusal(refused(UNSAVED, error));
		} finally {
			setBusy(false);
		}
	};

	const changeUse = async (name: string, use: SecretUse) => {
		setBusy(true);
		setRefusal(null);
		try {
			const secret = await wire.command("secrets.use.set", { name, use });
			setStored((was) => was?.map((one) => one.name === name ? secret : one) ?? null);
		} catch (error) {
			setRefusal(refused("Couldn't change use", error));
		} finally {
			setBusy(false);
		}
	};

	const changeUsedWith = async (name: string, usedWith?: UsedWith) => {
		setBusy(true);
		setRefusal(null);
		try {
			const secret = await wire.command("secrets.used_with.set", { name, ...(usedWith !== undefined ? { usedWith } : {}) });
			setStored((was) => was?.map((one) => one.name === name ? secret : one) ?? null);
			setUsing(null);
		} catch (error) {
			setRefusal(refused("Couldn't change Used with", error));
		} finally {
			setBusy(false);
		}
	};

	const remove = async (name: string) => {
		setBusy(true);
		setRefusal(null);
		try {
			await wire.command("secrets.delete", { name });
			close();
			refresh();
		} catch (error) {
			setRefusal(refused("Couldn't remove secret", error));
		} finally {
			setBusy(false);
		}
	};


	const where = scope?.desk;
	const toList = () => {
		close();
		setOpen(null);
	};
	const back: Back = { label: "Secrets", onBack: toList };
	const opened = stored?.find((one) => one.name === open);

	if (adding !== null) {
		const kindRow = (
			<FormRow label="Kind">
				<Segmented
					value={adding === "login" ? "login" : "variable"}
					choices={[
						{ id: "variable", name: "Variable", title: "Environment variable" },
						{ id: "login", name: "Login", title: "Username and password" },
					]}
					label="Kind of secret"
					disabled={busy}
					onChange={(kind) => setAdding(kind as SharedSecretKind)}
				/>
			</FormRow>
		);
		return (
			<SettingsPage title="Add a secret" back={back} scope={where}>
				{adding === "login" ? (
					<LoginForm key="login" title="Secret" lead={kindRow} busy={busy} onStore={storeLogin} onCancel={close} />
				) : (
					<VariableForm key="variable" title="Secret" lead={kindRow} services={services} busy={busy} onStore={storeVariable} onCancel={close} />
				)}
				{refusal !== null && <Refusal {...refusal} />}
			</SettingsPage>
		);
	}

	if (opened !== undefined) {
		const toSecret: Back = { label: opened.name, onBack: () => close() };
		if (editing === opened.name && opened.kind !== "passkey") {
			return (
				<SettingsPage title="Replace" back={toSecret} scope={where}>
					{opened.kind === "login" ? (
						<LoginForm title="Login" name={opened.name} usage={opened.use} sites={opened.sites ?? []} username={opened.username ?? ""} busy={busy} onStore={storeLogin} onCancel={close} />
					) : (
						<VariableForm title="Value" name={opened.name} services={services} busy={busy} onStore={storeVariable} onCancel={close} />
					)}
					{refusal !== null && <Refusal {...refusal} />}
				</SettingsPage>
			);
		}
		if (using === opened.name) {
			return (
				<SettingsPage title="Used with" back={toSecret} scope={where}>
					<UsedWithForm title="Service" secret={opened} services={services} busy={busy} onSave={(usedWith) => void changeUsedWith(opened.name, usedWith)} onCancel={close} />
					{refusal !== null && <Refusal {...refusal} />}
				</SettingsPage>
			);
		}
		return (
			<SettingsPage title={opened.name} back={back} meta={`${kindLine(opened, services)} · ${shortDate(opened.updatedAt)}`} scope={where}>
				<Group title="Use">
					{readableWherever(opened) && <Row title="Readable by its programs" detail="Wherever it is granted" />}
					{opened.kind === "variable" && (
						<OpenRow title="Used with" value={opened.usedWith === undefined ? "None" : usedWithName(opened.usedWith, services)} onOpen={() => setUsing(opened.name)} />
					)}
					{opened.kind !== "variable" && (
						<Row title="When used" detail={opened.use === "ask" ? "Asks you each time" : "Typed when needed"}>
							<Picker
								updown
								label={`Use ${opened.name}`}
								value={opened.use ?? "auto"}
								placeholder="Automatic"
								disabled={busy}
								choices={[
									{ id: "auto", name: "Automatic" },
									{ id: "ask", name: "Ask me" },
								]}
								onChange={(use) => void changeUse(opened.name, use as SecretUse)}
							/>
						</Row>
					)}
				</Group>
				{opened.kind !== "variable" && (
					// Facts of the login or passkey: each its name at the left and its value on the right, as every detail page says them.
					<Group title={opened.kind === "login" ? "Login" : "Passkey"}>
						{opened.kind === "login" && (
							<Row title={(opened.sites ?? []).length === 1 ? "Site" : "Sites"}>
								<Value mono>{(opened.sites ?? []).map(hostOf).join(", ")}</Value>
							</Row>
						)}
						{opened.kind === "passkey" && opened.rpId !== undefined && (
							<Row title="Site">
								<Value mono>{opened.rpId}</Value>
							</Row>
						)}
						{opened.kind === "login" && opened.username !== undefined && (
							<Row title="Username">
								<Value>{opened.username}</Value>
							</Row>
						)}
						{opened.kind === "passkey" && opened.userName !== undefined && (
							<Row title="Account">
								<Value>{opened.userName}</Value>
							</Row>
						)}
						{opened.kind === "login" && opened.totp === true && (
							<Row title="One-time code">
								<Value>Saved</Value>
							</Row>
						)}
					</Group>
				)}
				<Group title="Value">
					<Row title="Stored" detail="Never shown again">
						<Value mono>{shortDate(opened.updatedAt)}</Value>
						{opened.kind !== "passkey" && (
							<TextKey disabled={busy} onClick={() => setEditing(opened.name)}>
								Replace
							</TextKey>
						)}
					</Row>
				</Group>
				{refusal !== null && <Refusal {...refusal} />}
				<RemoveFoot
					label="Remove"
					question={`Remove ${opened.name}?`}
					detail={opened.kind === "passkey" ? "Also delete it on the site" : "Gone from every teammate"}
					note="Gone from every teammate"
					busy={busy}
					onRemove={() => void remove(opened.name).then(() => setOpen(null))}
				/>
			</SettingsPage>
		);
	}

	// The keychain and the cookies are the desk's (`secrets.*`, `computer.cookies.*` on the active desk).
	return (
		<SettingsPage
			title="Secrets"
			meta={stored === null ? undefined : `${count(stored.length, "secret")} stored`}
			scope={where}
			docs="setup/sign-ins/#logins-and-passkeys"
			onBack={onBack}
		>
			<Group title="Stored" action={<TextKey disabled={busy} onClick={() => { close(); setAdding("variable"); }}>Add a secret</TextKey>}>
				{stored === null ? (
					<EmptyRow>Reading the keychain…</EmptyRow>
				) : stored.length === 0 ? (
					<EmptyRow>Nothing stored yet</EmptyRow>
				) : (
					stored.map((secret) => {
						const words = {
							mono: true,
							title: secret.name,
							detail: (
								<>
									{kindLine(secret, services)} · <span className="set-mono">{shortDate(secret.updatedAt)}</span>
									{readableWherever(secret) && " · readable"}
								</>
							),
							tip: `${describe(secret, services)} · stored ${shortDate(secret.updatedAt)}${readableWherever(secret) ? ` · ${READABLE}` : ""}`,
						};
						// One shape for every secret: its words, how it is used when that is a choice, and ›.
						return (
							<OpenRow
								key={secret.name}
								{...words}
								value={secret.kind === "variable" ? undefined : secret.use === "ask" ? "Ask me" : "Automatic"}
								label={`${secret.name} details`}
								onOpen={() => setOpen(secret.name)}
							/>
						);
					})
				)}
				<Footnote>Allowed per teammate</Footnote>
			</Group>
			<CookieSourcesGroup />
			<CookiesInUse team={team} onOpenTeammate={onOpenTeammate} />
			{refusal !== null && <Refusal {...refusal} />}
		</SettingsPage>
	);
}

/** The form's foot: a few words about where the value goes, then Cancel and the one that stores it. */
function SecretFoot({ note, busy, ready, label, onCancel, onSubmit }: { note: string; busy: boolean; ready: boolean; label: string; onCancel(): void; onSubmit(): void }) {
	return (
		<FormFoot note={note}>
			<TextKey disabled={busy} onClick={onCancel}>
				Cancel
			</TextKey>
			<PrimaryButton disabled={busy || !ready} onClick={onSubmit}>
				{busy ? "Storing…" : label}
			</PrimaryButton>
		</FormFoot>
	);
}

/** A variable: a name, unless replacing, and a value that is typed once and never read back. */
function VariableForm({
	title,
	lead,
	name: fixed,
	services,
	busy,
	onStore,
	onCancel,
}: {
	title: string;
	lead?: ReactNode;
	name?: string;
	services: readonly SecretService[];
	busy: boolean;
	onStore(name: string, value: string, usedWith?: UsedWith): Promise<void>;
	onCancel(): void;
}) {
	const [name, setName] = useState(fixed ?? "");
	const [value, setValue] = useState("");
	// Replacing keeps the "Used with" the key has; only a new key asks.
	const [choice, setChoice] = useState("none");
	const [host, setHost] = useState("");
	const [picked, setPicked] = useState(false);
	const ready = name.trim() !== "" && value.length >= MIN_VALUE_CHARS && (choice !== "other" || host.trim() !== "");
	const submit = () => {
		if (!ready || busy) return;
		void onStore(name.trim(), value, chosen(choice, host));
	};
	const typed = (next: string) => {
		setValue(next);
		if (fixed !== undefined || picked) return;
		setChoice(suggestedService(next, services) ?? "none");
	};

	return (
		<>
			<Group title={title}>
				{lead}
				{fixed === undefined && (
					<FormRow label="Name" htmlFor="secret-name">
						<input
							id="secret-name"
							className="field font-mono text-sm"
							placeholder="MY_SERVICE_KEY"
							autoComplete="off"
							// biome-ignore lint/a11y/noAutofocus: the form opens on a press of Add a secret, and the name comes first.
							autoFocus
							spellCheck={false}
							value={name}
							onChange={(event) => setName(event.target.value.toUpperCase())}
						/>
					</FormRow>
				)}
				<FormRow wide label={fixed === undefined ? "Value" : `New value`} htmlFor="secret-value">
					<input
						id="secret-value"
						type="password"
						className="field text-sm"
						autoComplete="new-password"
						// biome-ignore lint/a11y/noAutofocus: on a press of Replace the name is fixed, so the new value is the field to type in.
						autoFocus={fixed !== undefined}
						spellCheck={false}
						placeholder="At least eight characters"
						value={value}
						onChange={(event) => typed(event.target.value)}
						onKeyDown={(event) => {
							if (event.key !== "Enter") return;
							event.preventDefault();
							submit();
						}}
					/>
				</FormRow>
				{fixed === undefined && (
					<UsedWithRow
						services={services}
						choice={choice}
						host={host}
						suggested={!picked}
						busy={busy}
						onChoice={(next) => {
							setPicked(true);
							setChoice(next);
						}}
						onHost={setHost}
					/>
				)}
			</Group>
			<SecretFoot note="Not shown again" busy={busy} ready={ready} label={fixed === undefined ? "Store" : "Replace"} onCancel={onCancel} onSubmit={submit} />
		</>
	);
}

/** A stored key's "Used with", changed without its value typed again. */
function UsedWithForm({
	title,
	secret,
	services,
	busy,
	onSave,
	onCancel,
}: {
	title: string;
	secret: SharedSecret;
	services: readonly SecretService[];
	busy: boolean;
	onSave(usedWith?: UsedWith): void;
	onCancel(): void;
}) {
	const current = secret.usedWith;
	const known = current === undefined ? "none" : (services.find((service) => service.id !== "other" && usedWithName(current, [service]) === service.name)?.id ?? "other");
	const [choice, setChoice] = useState(known);
	const [host, setHost] = useState(known === "other" && current !== undefined ? (current.origins[0] ?? "").replace(/^https:\/\//, "") : "");
	const ready = choice !== "other" || host.trim() !== "";
	return (
		<>
			<Group title={title}>
				<UsedWithRow services={services} choice={choice} host={host} suggested={false} busy={busy} onChoice={setChoice} onHost={setHost} />
			</Group>
			<SecretFoot
				note={choice === "none" || choice === "other" ? READABLE : "Programs see a stand-in"}
				busy={busy}
				ready={ready}
				label="Save"
				onCancel={onCancel}
				onSubmit={() => onSave(chosen(choice, host))}
			/>
		</>
	);
}

/**
 * A login: the sites it is for, one per line, a username, a password, and
 * the code seed when the site asks for six digits. Replacing keeps the name
 * and asks for everything else again, since the password is never read back.
 */
function LoginForm({
	title,
	lead,
	name: fixed,
	sites: knownSites,
	username: knownUsername,
	usage = "auto",
	busy,
	onStore,
	onCancel,
}: {
	title: string;
	lead?: ReactNode;
	name?: string;
	sites?: string[];
	username?: string;
	usage?: SecretUse;
	busy: boolean;
	onStore(name: string, sites: string[], username: string, password: string, totp: string | null, use: SecretUse): Promise<void>;
	onCancel(): void;
}) {
	const [name, setName] = useState(fixed ?? "");
	const [sites, setSites] = useState((knownSites ?? []).join("\n"));
	const [username, setUsername] = useState(knownUsername ?? "");
	const [password, setPassword] = useState("");
	const [totp, setTotp] = useState("");
	const [use, setUse] = useState<SecretUse>(usage);
	const siteList = sites
		.split(/\s+/)
		.map((site) => site.trim())
		.filter((site) => site !== "");
	const ready = name.trim() !== "" && siteList.length > 0 && username.trim() !== "" && password.length >= MIN_VALUE_CHARS;
	const submit = () => {
		if (!ready || busy) return;
		void onStore(name.trim(), siteList, username.trim(), password, totp.trim() === "" ? null : totp.replace(/\s+/g, ""), use);
	};

	return (
		<>
			<Group title={title}>
				{lead}
				{fixed === undefined && (
					<FormRow label="Name" htmlFor="login-name">
						<input
							id="login-name"
							className="field font-mono text-sm"
							placeholder="MY_SITE_LOGIN"
							autoComplete="off"
							// biome-ignore lint/a11y/noAutofocus: the form opens when Login is picked under Add a secret, and the name comes first.
							autoFocus
							spellCheck={false}
							value={name}
							onChange={(event) => setName(event.target.value.toUpperCase())}
						/>
					</FormRow>
				)}
				<FormRow wide label="Sites" htmlFor="login-sites">
					<textarea
						id="login-sites"
						className="field min-h-16 w-full font-mono text-sm"
						rows={2}
						placeholder={"https://github.com\nhttps://gist.github.com"}
						spellCheck={false}
						value={sites}
						onChange={(event) => setSites(event.target.value)}
					/>
				</FormRow>
				<FormRow label="Username" htmlFor="login-username">
					<input
						id="login-username"
						className="field text-sm"
						autoComplete="off"
						spellCheck={false}
						value={username}
						onChange={(event) => setUsername(event.target.value)}
					/>
				</FormRow>
				<FormRow label="Password" htmlFor="login-password">
					<input
						id="login-password"
						type="password"
						className="field text-sm"
						autoComplete="new-password"
						spellCheck={false}
						value={password}
						onChange={(event) => setPassword(event.target.value)}
					/>
				</FormRow>
				<FormRow label="2-step code" htmlFor="login-totp">
					<input
						id="login-totp"
						type="password"
						aria-label="Code seed"
						className="field font-mono text-sm"
						autoComplete="off"
						spellCheck={false}
						placeholder="Optional · from the QR code"
						value={totp}
						onChange={(event) => setTotp(event.target.value)}
						onKeyDown={(event) => {
							if (event.key !== "Enter") return;
							event.preventDefault();
							submit();
						}}
					/>
				</FormRow>
				<FormRow label="When used">
					<Segmented label="Login use" value={use} choices={[{ id: "auto", name: "Automatic" }, { id: "ask", name: "Ask me" }]} disabled={busy} onChange={(value) => setUse(value as SecretUse)} />
				</FormRow>
			</Group>
			<SecretFoot note="Typed only on these sites" busy={busy} ready={ready} label={fixed === undefined ? "Store" : "Replace"} onCancel={onCancel} onSubmit={submit} />
		</>
	);
}

/**
 * On a teammate, under its own Secrets: the stored names, one tick each. A
 * tick is the grant — nothing is ticked until the person ticks it — and a
 * name the keychain no longer has stays in the list with a warning until
 * it is unticked, so a stale grant is seen rather than silently dropped.
 * Unticking a passkey is one of the three ways to take it back. A plain
 * variable can only be given readable, so its tick asks first, and a
 * readable grant says so. A teammate that runs as the person (the whole
 * machine, or an ACP harness) can read whatever it is given, its own
 * computer's included, so every key it gets is readable and every grant
 * says so. So does a key used with Other, whose replies no reviewed rule
 * checks, and a login or passkey for a site on this machine, which the
 * teammate's own program can serve. `computerShown` is whether its
 * computer showed, at its last handing over, that it runs its programs
 * apart from what it is handed; until it has, a login or passkey given to
 * it is readable, and the list says so before the tick and on the row.
 * `computerReadable` is what that computer said, at the same handing over,
 * it holds but cannot keep from its programs; its row says readable too,
 * so the list and the computer never disagree. `places` is where this teammate's variables can go: with both a
 * computer and a desk shell, a variable's grant says which of them it
 * reaches, its computer alone until the person adds the shell; with only a
 * desk shell, a variable ticked here goes there. A login or a passkey goes
 * to whichever browser the teammate has.
 */
export function TeammateSecrets({
	grants,
	places,
	asPerson,
	computerShown = false,
	computerReadable = [],
	disabled,
	onChange,
}: {
	grants: SecretGrant[];
	places: GrantPlace[];
	asPerson: boolean;
	computerShown?: boolean;
	computerReadable?: string[];
	disabled: boolean;
	onChange(grants: SecretGrant[]): void;
}) {
	const [stored, setStored] = useState<SharedSecret[] | null>(null);
	const [note, setNote] = useState<Refused | null>(null);
	// The plain variable whose tick waits for the person to say yes.
	const [asking, setAsking] = useState<string | null>(null);
	const services = useServices();
	const granted = grants.map((grant) => grant.name);

	// Re-read whenever the ticks change from elsewhere — a passkey the room
	// just stored and ticked shows as what it is, not as "not stored".
	const grantedKey = granted.join("\n");
	// biome-ignore lint/correctness/useExhaustiveDependencies: ticks changed elsewhere are what re-read the list.
	useEffect(() => {
		let gone = false;
		wire
			.command("secrets.list", {})
			.then((list) => !gone && setStored(list))
			.catch((error: unknown) => !gone && setNote(refused(UNREAD, error)));
		return () => {
			gone = true;
		};
	}, [grantedKey]);

	const storedNames = stored === null ? null : stored.map((one) => one.name);
	const names = storedNames === null ? granted : [...storedNames, ...granted.filter((name) => !storedNames.includes(name))];
	const sorted = (next: SecretGrant[]) => [...next].sort((left, right) => left.name.localeCompare(right.name));
	// Where a login or passkey goes: its computer when it has one.
	const toComputer = places.includes("computer");
	const readable = (record: SharedSecret | undefined) =>
		readableAnyway(record, asPerson, computerShown || !toComputer) || (toComputer && record !== undefined && computerReadable.includes(record.name));
	// Only a variable's grant carries `readable`; a key used with Other stays
	// a key its programs get a stand-in for, and says it is readable anyway.
	const readableGrant = (record: SharedSecret | undefined) => record?.kind === "variable" && (record.usedWith === undefined || asPerson);
	const unshown = toComputer && !computerShown && !asPerson && (stored ?? []).some((one) => one.kind !== "variable");
	const give = (grant: SecretGrant, record: SharedSecret | undefined) => {
		setAsking(null);
		// A grant without `on` is its computer's; a teammate whose only shell
		// is the desk's is given a variable there.
		const deskOnly = places.length === 1 && places[0] === "desk" && record?.kind === "variable";
		onChange(sorted([...grants, deskOnly ? { ...grant, on: ["desk"] } : grant]));
	};
	const toggle = (name: string, record: SharedSecret | undefined) => {
		if (granted.includes(name)) {
			onChange(grants.filter((grant) => grant.name !== name));
			return;
		}
		// Asked once for a secret that is readable wherever it goes. One that is
		// readable only because this computer is an older one is given on the
		// tick, as it always was: the line above the list and its label say so.
		if (readableAnyway(record, asPerson, true)) {
			setAsking((was) => (was === name ? null : name));
			return;
		}
		give({ name }, record);
	};
	const reached = (grant: SecretGrant): GrantPlace[] => grant.on ?? ["computer"];
	const place = (grant: SecretGrant, where: GrantPlace) => {
		const on = reached(grant);
		const next = on.includes(where) ? on.filter((one) => one !== where) : [...on, where];
		// A grant reaches somewhere; untick it to take it away.
		if (next.length === 0) return;
		const { on: _was, ...rest } = grant;
		const computerOnly = next.length === 1 && next[0] === "computer";
		onChange(grants.map((one) => (one.name === grant.name ? (computerOnly ? rest : { ...rest, on: next }) : one)));
	};

	return (
		<>
			{stored === null && note === null && <p className="group-hint">Reading the keychain…</p>}
			{note !== null && <Refusal {...note} />}
			{stored !== null && names.length === 0 && <p className="menu-empty">None stored yet</p>}
			{unshown && <p className="group-hint">{TRUSTS}</p>}
			{names.map((name) => {
				const record = stored?.find((one) => one.name === name);
				const missing = stored !== null && record === undefined;
				const grant = grants.find((one) => one.name === name);
				const readableHere = grant !== undefined && (grant.readable === true || readable(record));
				return (
					<Fragment key={name}>
						{/* A checked row: the tick in the icon column, the name on the text edge. */}
						<label className="group-row group-row-choice check-row">
							<input type="checkbox" className="check" checked={grant !== undefined} disabled={disabled} onChange={() => toggle(name, record)} />
							<span className="group-row-text">
								<span className="group-row-title truncate">{name}</span>
								{/* One line under its name: what is wrong, else that its programs read the value itself, else what it is. */}
								{missing ? (
									<span className="group-row-detail check-row-status truncate" title="Store it in Secrets">
										Not stored
									</span>
								) : readableHere ? (
									<span className="group-row-detail truncate" title={READABLE}>
										{READABLE_SHORT}
									</span>
								) : (
									record !== undefined && <span className="group-row-detail truncate">{describeShort(record, services, true)}</span>
								)}
							</span>
						</label>
						{asking === name && (
							<div className="group-row group-row-kid">
								<span className="min-w-0 flex-1 text-sm text-ink-2">{READABLE}</span>
								<button type="button" className="control btn-quiet btn-sm" disabled={disabled} onClick={() => setAsking(null)}>
									Cancel
								</button>
								<button type="button" className="control btn btn-sm" disabled={disabled} onClick={() => give(readableGrant(record) ? { name, readable: true } : { name }, record)}>
									Give
								</button>
							</div>
						)}
						{grant !== undefined && places.length === 2 && record?.kind === "variable" && (
							<fieldset className="chips group-row group-row-kid min-w-0" aria-label={`Where ${name} goes`}>
								{([["computer", "Computer"], ["desk", "Shell"]] as const).map(([where, label]) => {
									const on = reached(grant).includes(where);
									return (
										<button key={where} type="button" aria-pressed={on} className="nt-chip" data-on={on ? "" : undefined} disabled={disabled} onClick={() => place(grant, where)}>
											{label}
										</button>
									);
								})}
							</fieldset>
						)}
					</Fragment>
				);
			})}
		</>
	);
}
