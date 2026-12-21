import { useEffect, useRef, useState } from "react";
import { useCommitOnLeave } from "../../commitOnLeave";
import { openLink } from "../../native";
import type { BudgetKind, CapabilityOptions, CatalogModel, Credential, Provider } from "../../generated/contract";
import { useModelsRevision, useRawSetting } from "../../room";
import type { MenuEntry } from "../../ui/Menu";
import { Refusal, refused, type Refused } from "../../ui/Refusal";
import { Segmented } from "../../ui/Segmented";
import { wire } from "../../wire";
import { accountName, nextAccountLabel } from "../../accounts";
import { ConnectProvider, connectionMethod, jobsOf } from "../ConnectProvider";
import { UseFor } from "../UseFor";
import { BudgetPage, BudgetRows } from "../Budgets";
import { tagsFor } from "../../useFor";
import { count, hostOf } from "./format";
import { Group, type Scope } from "./Group";
import { AgentPage, type NewTeammates, NewTeammatesGroup, useAgentChoices } from "./NewTeammates";
import { type Back, SettingsPage } from "./Page";
import { ConfirmRow, EmptyRow, Footnote, FormFoot, FormRow, Glyph, MoreKey, OpenRow, PrimaryButton, RemoveFoot, Row, SwitchRow, TextKey, Value } from "./Rows";

function byName(a: { name: string }, b: { name: string }) {
	return a.name.localeCompare(b.name);
}

/**
 * Providers: one list of what this desk can run a model on. A row is a
 * connected provider, however it was connected — a pasted key or a login
 * is a detail of the row, not a heading — and pressing it opens that
 * provider's own page. Adding is a page of its own: every provider, since a
 * provider can hold several accounts, and choosing one asks for a key or
 * starts a sign-in on the page under it. With two or more accounts of a
 * provider each row and the model picker name the account ("Anthropic ·
 * Work"); its page renames it. Below the list, the agent and model a new
 * teammate starts with on this desk, which provider makes images and what
 * paid use has cost; how calls run, and the desk's own speech models, are
 * Voice's.
 */
export function ProvidersSection({
	enabledModels,
	defaultBackendId,
	defaultModelId,
	onBack,
	scope,
}: {
	enabledModels: Record<string, string[]>;
	/** The agent and model a new teammate starts with on this desk. */
	defaultBackendId: string;
	defaultModelId: string | null;
	onBack?: (() => void) | undefined;
	scope?: Scope;
}) {
	const [refusal, setRefusal] = useState<Refused | null>(null);
	const [choosingAgent, setChoosingAgent] = useState(false);
	const agents = useAgentChoices();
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
	// A new account the desk would not give its own name: said on its page when it opens.
	const [unnamed, setUnnamed] = useState<Refused | null>(null);
	const [held, setHeld] = useState<Credential[] | null>(null);
	const [providers, setProviders] = useState<Provider[]>([]);
	/* Adding: the list of providers, then the provider chosen, and the
	 * connection it replaces when it was opened from a page's Sign in again. */
	const [choosing, setChoosing] = useState(false);
	const [adding, setAdding] = useState<{ provider: Provider; replacing: Credential | undefined; from: "add" | "account" } | null>(null);
	const [open, setOpen] = useState<string | null>(null);
	const [budget, setBudget] = useState<BudgetKind | null>(null);
	/* What each job can run on, for the tags on a connection and the Use for
	 * block. Null until it arrives, and for good on a desk too old to say. */
	const [capabilities, setCapabilities] = useState<CapabilityOptions | null>(null);
	const modelsRevision = useModelsRevision();
	const images = useRawSetting("images");
	const spending = useRawSetting("spending");

	const reloadCapabilities = () =>
		wire
			.command("capabilities.options", {})
			.then(setCapabilities)
			.catch(() => setCapabilities(null));

	// A connection coming or going, or any of the settings the block writes,
	// changes what it shows.
	// biome-ignore lint/correctness/useExhaustiveDependencies: these settings and modelsRevision are what change the answer; reloadCapabilities reads only a setter.
	useEffect(() => {
		void reloadCapabilities();
	}, [modelsRevision, JSON.stringify([images, spending])]);

	const reload = () =>
		wire
			.command("credential.list", {})
			.then(setHeld)
			.catch((error: unknown) => {
				setHeld([]);
				setRefusal(refused("Couldn't list accounts", error));
			});

	// biome-ignore lint/correctness/useExhaustiveDependencies: read once, on open; reload reads only setters.
	useEffect(() => {
		void reload();
		wire
			.command("providers.list", {})
			.then(setProviders)
			.catch((error: unknown) => setRefusal(refused("Couldn't list providers", error)));
	}, []);

	/* Connected: one row per credential, live ones first. A revoked login
	 * stays listed so it can be signed in again or removed. */
	const connected = (held ?? [])
		.map((credential) => ({ credential, provider: providers.find((one) => one.id === credential.providerId) }))
		.sort((a, b) => Number(a.credential.revoked) - Number(b.credential.revoked) || nameOf(a).localeCompare(nameOf(b)));
	// How many accounts each provider has: two or more and each is named.
	const accounts = new Map<string, number>();
	for (const one of connected) {
		if (!one.credential.revoked) accounts.set(one.credential.providerId, (accounts.get(one.credential.providerId) ?? 0) + 1);
	}
	const titleOf = (one: { credential: Credential; provider: Provider | undefined }) =>
		accountName(nameOf(one), one.credential.label, (accounts.get(one.credential.providerId) ?? 0) > 1);
	// Every provider can be added again: a second account of it is another row.
	const addable = providers.slice().sort(byName);

	const begin = (provider: Provider, replacing: Credential | undefined = undefined, from: "add" | "account" = "add") => {
		setRefusal(null);
		setUnnamed(null);
		setAdding({ provider, replacing, from });
	};

	// Keep the existing connection usable until its replacement has succeeded.
	const accept = async (made: Credential, notNamed: Refused | undefined) => {
		const previous = adding?.replacing?.id ?? null;
		setAdding(null);
		setChoosing(false);
		try {
			if (previous !== null && previous !== made.id) await wire.command("credential.delete", { id: previous });
			setHeld((known) => [...(known ?? []).filter((one) => one.id !== previous && one.id !== made.id), made]);
			setUnnamed(notNamed ?? null);
			setOpen(made.id);
		} catch (error) {
			setRefusal(refused("Couldn't remove the old account", error));
			await reload();
		}
	};

	const where = scope?.desk;

	if (choosingAgent) {
		return (
			<AgentPage teammates={teammates} backends={agents.backends} back={{ label: "Providers", onBack: () => setChoosingAgent(false) }} scope={where}>
				{refusal !== null && <Refusal {...refusal} />}
			</AgentPage>
		);
	}

	if (adding !== null) {
		const cancel = () => {
			const from = adding.from;
			setAdding(null);
			if (from === "account") setChoosing(false);
			// A sign-in cancelled late may still have landed.
			void reload();
		};
		const from = connected.find((one) => one.credential.id === open);
		const back: Back = adding.from === "account" && from !== undefined ? { label: titleOf(from), onBack: cancel } : { label: "Add provider", onBack: cancel };
		return (
			<SettingsPage
				title={adding.replacing === undefined ? `Connect ${adding.provider.name}` : adding.provider.name}
				back={back}
				meta={jobsOf(adding.provider)}
				scope={where}
			>
				<ConnectProvider
					key={adding.provider.id}
					flat
					provider={adding.provider}
					replacing={adding.replacing}
					label={adding.replacing === undefined ? nextAccountLabel(adding.provider.name, accounts.get(adding.provider.id) ?? 0) : undefined}
					onConnected={(made, notNamed) => void accept(made, notNamed)}
					onCancel={cancel}
				/>
				{refusal !== null && <Refusal {...refusal} />}
			</SettingsPage>
		);
	}

	if (choosing) {
		return (
			<SettingsPage title="Add provider" back={{ label: "Providers", onBack: () => setChoosing(false) }} scope={where}>
				{/* Settings lists every service by name; the welcome's cards are for someone choosing their first. */}
				<Group label="Providers">
					{addable.map((provider) => (
						<OpenRow
							key={provider.id}
							title={provider.name}
							detail={[jobsOf(provider), provider.credentialKinds.map(connectionMethod).join(" or ")].filter(Boolean).join(" · ")}
							onOpen={() => begin(provider)}
						/>
					))}
				</Group>
			</SettingsPage>
		);
	}

	const opened = connected.find((one) => one.credential.id === open);
	if (opened !== undefined) {
		return (
			<ProviderPage
				credential={opened.credential}
				name={titleOf(opened)}
				where={where}
				note={unnamed}
				onRenamed={(renamed) => setHeld((known) => (known ?? []).map((one) => (one.id === renamed.id ? renamed : one)))}
				onLeftRefused={setRefusal}
				discover={opened.provider?.modelDiscovery ?? false}
				enabledModels={enabledModels}
				onBack={() => {
					setUnnamed(null);
					setOpen(null);
				}}
				onSignIn={() => {
					const provider = opened.credential.custom ? providers.find((one) => one.id === "openai-compatible") : opened.provider;
					if (provider) begin(provider, opened.credential.custom && opened.credential.revoked ? undefined : opened.credential, "account");
				}}
				onRemoved={() => {
					setHeld((known) => (known ?? []).filter((one) => one.id !== opened.credential.id));
					setUnnamed(null);
					setOpen(null);
				}}
			/>
		);
	}

	const shown = capabilities?.spending.budgets.find((one) => one.kind === budget);
	if (budget !== null && capabilities !== null && shown !== undefined) {
		return <BudgetPage budget={shown} spending={capabilities.spending} where={where} onBack={() => setBudget(null)} onChanged={() => void reloadCapabilities()} />;
	}

	// Every connection, its models and its budgets are the desk's
	// (`credential.*`, `capabilities.options`, `settings.update` on the active desk).
	return (
		<SettingsPage
			title="Providers"
			scope={where}
			onBack={onBack}
		>
			<Group title="Accounts" action={<TextKey onClick={() => setChoosing(true)}>Add provider</TextKey>}>
				{held === null ? (
					<EmptyRow>Reading…</EmptyRow>
				) : connected.length === 0 ? (
					<EmptyRow>No providers yet</EmptyRow>
				) : (
					connected.map((one) => {
						const jobs = capabilities !== null && !one.credential.revoked ? tagsFor(capabilities, one.credential.providerId) : [];
						return (
							<OpenRow
								key={one.credential.id}
								glyph={<Glyph state={one.credential.revoked ? "off" : "on"} label={one.credential.revoked ? "Disconnected" : "Connected"} />}
								dim={one.credential.revoked}
								title={titleOf(one)}
								detail={
									one.credential.revoked ? (
										"Disconnected"
									) : (
										<>
											{hostShown(one.credential) ? <span className="set-mono">{howOf(one.credential)}</span> : howOf(one.credential)}
											{[modelsShownText(enabledModels[one.credential.providerId]), ...jobs].map((part) => ` · ${part}`).join("")}
										</>
									)
								}
								tip={one.credential.revoked ? undefined : [howOf(one.credential), modelsShownText(enabledModels[one.credential.providerId]), ...jobs].join(" · ")}
								onOpen={() => setOpen(one.credential.id)}
							/>
						);
					})
				)}
			</Group>
			<NewTeammatesGroup teammates={teammates} backends={agents.backends} models={agents.models} onAgent={() => setChoosingAgent(true)} />
			{capabilities !== null && (
				<Group title="Use and spending">
					<UseFor options={capabilities} onChanged={() => void reloadCapabilities()} />
					<BudgetRows spending={capabilities.spending} onOpen={setBudget} />
				</Group>
			)}
			{refusal !== null && <Refusal {...refusal} />}
		</SettingsPage>
	);
}

/** Whether a connection's line leads with a host, which is set in mono. */
function hostShown(credential: Credential): boolean {
	return credential.credentialKind === "local" && !credential.custom && Boolean(credential.baseUrl);
}

/** How a connection is made, in a word or two: a host, never a URL. */
function howOf(credential: Credential): string {
	if (credential.custom) return `${credential.custom.api === "responses" ? "Responses" : "Chat Completions"} · ${hostOf(credential.baseUrl ?? "")}`;
	if (credential.credentialKind === "oauth") return "Signed in";
	if (credential.credentialKind === "local") return credential.baseUrl ? hostOf(credential.baseUrl) : "Server";
	return "API key";
}

/**
 * The account's own name, which the model picker shows once its provider has
 * another account. Saved when the field is left or Enter is pressed. A
 * rename refused after its page has closed is said where the person went
 * (`onLeftRefused`, the list), since the page that would say it is gone; the
 * list still shows the name the desk kept.
 */
function AccountName({
	credential,
	onRenamed,
	onRefused,
	onLeftRefused,
}: {
	credential: Credential;
	onRenamed(credential: Credential): void;
	onRefused(refusal: Refused | null): void;
	onLeftRefused(refusal: Refused): void;
}) {
	const [draft, setDraft] = useState(credential.label);
	useEffect(() => setDraft(credential.label), [credential.label]);
	const here = useRef(true);
	useEffect(() => {
		here.current = true;
		return () => {
			here.current = false;
		};
	}, []);
	const save = () => {
		const label = draft.trim();
		if (label === credential.label) return;
		if (label === "") {
			setDraft(credential.label);
			return;
		}
		onRefused(null);
		void wire.command("credential.rename", { id: credential.id, label }).then(onRenamed, (error: unknown) => {
			const refusal = refused("Couldn't rename the account", error);
			if (here.current) onRefused(refusal);
			else onLeftRefused(refusal);
			setDraft(credential.label);
		});
	};
	useCommitOnLeave(save);
	return (
		<Row title="Name" htmlFor={`account-name-${credential.id}`}>
			<input
				id={`account-name-${credential.id}`}
				className="field set-inline-field"
				value={draft}
				maxLength={80}
				aria-label="Account name"
				onChange={(event) => setDraft(event.target.value)}
				onBlur={save}
				onKeyDown={(event) => {
					if (event.key === "Enter") event.currentTarget.blur();
					if (event.key === "Escape") setDraft(credential.label);
				}}
			/>
		</Row>
	);
}

function nameOf(one: { credential: Credential; provider: Provider | undefined }): string {
	return one.provider?.name ?? one.credential.label;
}

/** The row's own word for the filter: the count when there is one, else all. */
function modelsShownText(enabled: string[] | undefined): string {
	if (enabled === undefined) return "All models";
	return count(enabled.length, "model");
}

/**
 * One provider's page: the account, which of its models the pickers show,
 * the models added by id, and the way out at its foot. Every model checked
 * is the same as no filter, so Save removes the provider's entry rather
 * than writing a list that means "all".
 */
function ProviderPage({
	credential,
	name,
	note,
	discover,
	enabledModels,
	onBack,
	onSignIn,
	onRemoved,
	onRenamed,
	onLeftRefused,
	where,
}: {
	credential: Credential;
	name: string;
	/** What went wrong just before the page opened, said on it at first: a new account the desk would not name. */
	note: Refused | null;
	where: string | undefined;
	onRenamed(credential: Credential): void;
	/** A rename refused after the page has closed. */
	onLeftRefused(refusal: Refused): void;
	discover: boolean;
	enabledModels: Record<string, string[]>;
	onBack(): void;
	onSignIn(): void;
	onRemoved(): void;
}) {
	const providerId = credential.providerId;
	const oauth = credential.credentialKind === "oauth";
	const local = credential.credentialKind === "local";
	const custom = credential.custom;
	const [refusal, setRefusal] = useState<Refused | null>(note);
	const [catalog, setCatalog] = useState<CatalogModel[] | null>(null);
	const [manualId, setManualId] = useState("");
	const [notice, setNotice] = useState<string | null>(null);
	const [query, setQuery] = useState("");
	const [on, setOn] = useState<Set<string>>(new Set());
	const [busy, setBusy] = useState(false);
	// A filter is a choice of some models; no filter is every model.
	const [some, setSome] = useState(enabledModels[providerId] !== undefined);
	// Whether the switches hold a choice of the person's, saved or made here.
	// Without one, Chosen starts with every switch off.
	const [picked, setPicked] = useState(enabledModels[providerId] !== undefined);
	const [adding, setAdding] = useState(false);
	const [removing, setRemoving] = useState<string | null>(null);

	const applyCatalog = (list: CatalogModel[], preserveSelections = false) => {
		setCatalog(list);
		setOn((known) => {
			if (!preserveSelections) return new Set([...(enabledModels[providerId] ?? []), ...list.filter((model) => model.enabled).map((model) => model.id)]);
			const next = new Set(known);
			const previousIds = new Set(catalog?.map((model) => model.id));
			for (const model of list) {
				if (!previousIds.has(model.id) && model.enabled) next.add(model.id);
			}
			return next;
		});
	};

	// biome-ignore lint/correctness/useExhaustiveDependencies: the catalog is read once per provider, and applyCatalog reads that render's filter.
	useEffect(() => {
		if (credential.revoked) {
			setCatalog([]);
			return;
		}
		wire
			.command("models.catalog", { providerId })
			.then((list) => applyCatalog(list))
			.catch((error: unknown) => {
				setRefusal(refused("Couldn't read the models", error));
				setCatalog(null);
			});
	}, [providerId, credential.revoked]);

	/** One change at a time; answers whether it was made, so a control drawn ahead of it can put itself back. */
	const run = async (words: string, work: () => Promise<void>): Promise<boolean> => {
		if (busy) return false;
		setBusy(true);
		setRefusal(null);
		setNotice(null);
		try {
			await work();
			return true;
		} catch (error) {
			setRefusal(refused(words, error));
			return false;
		} finally {
			setBusy(false);
		}
	};

	const refresh = () =>
		run("Couldn't refresh the list", async () => {
			applyCatalog(await wire.command("credential.refresh_models", { providerId }), true);
			setNotice("Model list refreshed");
		});

	const setManualModels = async (modelIds: string[]) => {
		const list = await wire.command("models.manual_set", { providerId, modelIds });
		applyCatalog(list, true);
		return list;
	};

	const addManualModel = () =>
		run("Couldn't add the model", async () => {
			const id = manualId.trim();
			if (!id || catalog === null) return;
			const list = await setManualModels([...new Set([...catalog.filter((model) => model.manual).map((model) => model.id), id])]);
			setManualId("");
			setAdding(false);
			setNotice(list.find((model) => model.id === id)?.enabled ? "Model added" : "Added · off under Chosen");
		});

	const removeManualModel = (id: string) =>
		run("Couldn't remove the model", async () => {
			if (catalog === null) return;
			await setManualModels(catalog.filter((model) => model.manual && model.id !== id).map((model) => model.id));
			setRemoving(null);
		});

	/*
	 * Every change is written at once: no filter for every model, else the
	 * ones switched on. The picker and the switches move before the desk
	 * answers; refused, they go back to what they were, which is what the
	 * desk still has, so none reads as if it took.
	 */
	const write = (nextSome: boolean, nextOn: Set<string>) => {
		const was = { some, on, picked };
		void run("Couldn't save the models", async () => {
			if (catalog === null) return;
			const next: Record<string, string[]> = { ...enabledModels };
			if (!nextSome) delete next[providerId];
			else next[providerId] = [...nextOn];
			await wire.command("settings.update", { patch: { enabledModels: next } });
		}).then((taken) => {
			if (taken) return;
			setSome(was.some);
			setOn(was.on);
			setPicked(was.picked);
		});
	};

	const choose = (nextSome: boolean) => {
		const nextOn = nextSome && !picked ? new Set<string>() : on;
		setSome(nextSome);
		setOn(nextOn);
		if (nextSome) setPicked(true);
		write(nextSome, nextOn);
	};

	const flipAll = (ids: string[], value: boolean) => {
		const next = new Set(on);
		for (const id of ids) {
			if (value) next.add(id);
			else next.delete(id);
		}
		setOn(next);
		write(true, next);
	};

	const flip = (id: string, value: boolean) => flipAll([id], value);

	const remove = () =>
		run(oauth ? "Couldn't sign out" : "Couldn't remove it", async () => {
			await wire.command("credential.delete", { id: credential.id });
			onRemoved();
		});

	const needle = query.trim().toLowerCase();
	// The ones in the picker lead, in the order they were when the list came;
	// a switch flipped now does not move its row out from under the pointer.
	const [lead] = useState(() => new Set(enabledModels[providerId] ?? []));
	const listed = catalog === null ? [] : [...catalog].sort((a, b) => Number(lead.has(b.id)) - Number(lead.has(a.id)));
	const visible = needle === "" ? listed : listed.filter((model) => model.id.toLowerCase().includes(needle) || model.name.toLowerCase().includes(needle));
	const manual = catalog?.filter((model) => model.manual) ?? [];
	const back = { label: "Providers", onBack };

	if (adding) {
		return (
			<SettingsPage title="Add model ID" back={{ label: name, onBack: () => setAdding(false) }} scope={where}>
				<form
					onSubmit={(event) => {
						event.preventDefault();
						void addManualModel();
					}}
				>
					<Group title="Model">
						<FormRow wide label="Model ID" htmlFor="manual-model-id">
							<input
								id="manual-model-id"
								className="field font-mono text-sm"
								placeholder="Exact model ID"
								value={manualId}
								onChange={(event) => setManualId(event.target.value)}
								spellCheck={false}
								autoComplete="off"
								// biome-ignore lint/a11y/noAutofocus: the page opens to type the id.
								autoFocus
								disabled={busy || catalog === null}
							/>
						</FormRow>
					</Group>
					<FormFoot note={providerId === "github-copilot" ? "Copilot must offer it" : "Needs chat and tools"}>
						<TextKey onClick={() => setAdding(false)}>Cancel</TextKey>
						<PrimaryButton type="submit" disabled={busy || catalog === null || !manualId.trim()}>
							Add
						</PrimaryButton>
					</FormFoot>
				</form>
				{refusal !== null && <Refusal {...refusal} />}
			</SettingsPage>
		);
	}

	const shownCount = catalog === null ? undefined : some ? `${catalog.filter((model) => on.has(model.id)).length} of ${catalog.length}` : `All ${catalog.length}`;
	const state = credential.revoked ? (oauth ? "Signed out" : local ? "Disconnected" : "Key stopped working") : howOf(credential);
	const tools: MenuEntry[] = [
		...(discover ? [{ kind: "item" as const, id: "refresh", text: "Refresh list", disabled: busy, onSelect: () => void refresh() }] : []),
		...(some
			? [
					{ kind: "item" as const, id: "on", text: "Turn all on", disabled: busy || visible.every((model) => on.has(model.id)), onSelect: () => flipAll(visible.map((model) => model.id), true) },
					{ kind: "item" as const, id: "off", text: "Turn all off", disabled: busy || visible.every((model) => !on.has(model.id)), onSelect: () => flipAll(visible.map((model) => model.id), false) },
				]
			: []),
		// A model added by its id is taken away from the same menu, asked again on its row.
		...(!custom ? manual.map((model) => ({ kind: "item" as const, id: `remove-${model.id}`, text: `Remove ${model.id}…`, danger: true, disabled: busy, onSelect: () => setRemoving(model.id) })) : []),
	];
	const modelRow = (model: CatalogModel, control: boolean) =>
		removing === model.id ? (
			<ConfirmRow key={model.id} question={`Remove ${model.id}?`} act="Remove" busy={busy} onCancel={() => setRemoving(null)} onAct={() => void removeManualModel(model.id)} />
		) : control ? (
			<SwitchRow
				key={model.id}
				dim={!on.has(model.id)}
				title={model.name}
				tag={model.manual && modelLine(model) !== ADDED ? "added" : undefined}
				detail={modelLine(model) === ADDED ? ADDED : <span className="set-mono">{modelLine(model)}</span>}
				tip={modelLine(model)}
				label={model.name}
				checked={on.has(model.id)}
				disabled={busy}
				onChange={(value) => flip(model.id, value)}
			/>
		) : (
			<Row key={model.id} title={model.name} tag={modelLine(model) !== ADDED ? "added" : undefined} detail={modelLine(model) === ADDED ? ADDED : <span className="set-mono">{modelLine(model)}</span>} tip={modelLine(model)} />
		);
	return (
		<SettingsPage
			title={name}
			back={back}
			meta={
				credential.revoked || catalog === null
					? state
					: `${state.split(" · ")[0]} · ${some ? `${catalog.filter((model) => on.has(model.id)).length} of ${catalog.length} models` : count(catalog.length, "model")}`
			}
			scope={where}
		>
			<Group title="Account">
				<Row
					glyph={<Glyph state={credential.revoked ? "off" : "on"} />}
					title="Connection"
				>
					<Value tone={credential.revoked ? "quiet" : undefined}>{state}</Value>
					{credential.revoked && (oauth || custom) ? (
						<PrimaryButton disabled={busy} onClick={onSignIn}>
							{custom ? "Add again" : "Sign in again"}
						</PrimaryButton>
					) : (
						<TextKey disabled={busy} onClick={onSignIn}>
							{custom ? "Edit" : "Change"}
						</TextKey>
					)}
				</Row>
				<AccountName credential={credential} onRenamed={onRenamed} onRefused={setRefusal} onLeftRefused={onLeftRefused} />
				{oauth && providerId === "github-copilot" && (
					<OpenRow
						external
						title="Revoke at GitHub"
						detail="Access stays after sign out"
						onOpen={() => void openLink("https://github.com/settings/applications").catch((error: unknown) => setRefusal(refused("Couldn't open GitHub", error)))}
					/>
				)}
			</Group>
			{!credential.revoked && (
				<Group title="Models" aside={shownCount} action={(!custom || tools.length > 0) && <>
					{!custom && <TextKey disabled={busy || catalog === null} onClick={() => setAdding(true)}>Add model ID</TextKey>}
					{tools.length > 0 && <MoreKey label="Model list" entries={tools} />}
				</>}>
					<Row
						title={catalog === null ? (refusal ? "Model list unavailable" : "Reading…") : catalog.length === 0 && providerId === "ollama" ? "No models yet" : "Model picker"}
						detail={some ? "Only models switched on below" : "Every model it offers"}
					>
						<Segmented
							value={some ? "some" : "all"}
							choices={[
								{ id: "all", name: "All" },
								{ id: "some", name: "Chosen" },
							]}
							label="Models in the picker"
							disabled={busy || catalog === null}
							onChange={(id) => choose(id === "some")}
						/>
					</Row>
					{some && catalog !== null && catalog.length > 6 && (
						<div className="set-row set-search-row">
							<input
								type="search"
								className="field min-w-0 flex-1"
								placeholder="Search models"
								value={query}
								onChange={(event) => setQuery(event.target.value)}
								aria-label="Search models"
							/>
						</div>
					)}
					{some ? visible.map((model) => modelRow(model, true)) : manual.map((model) => modelRow(model, false))}
					{notice !== null && <Footnote tone="accent">{notice}</Footnote>}
				</Group>
			)}
			{credential.revoked && notice !== null && <Footnote>{notice}</Footnote>}
			{refusal !== null && <Refusal {...refusal} />}
			<RemoveFoot
				label={oauth ? "Sign out" : custom ? "Remove" : local ? "Disconnect" : "Remove"}
				question={oauth ? `Sign out of ${name}?` : `Remove ${name}?`}
				detail="Its teammates lose these models"
				note={oauth ? "Ends this sign-in" : "Removes it from this desk"}
				busy={busy}
				onRemove={() => void remove()}
			/>
		</SettingsPage>
	);
}

/** A model's line: its id when its name is another, then its limits; added by you when that is all there is. */
function modelLine(model: CatalogModel): string {
	const parts = [model.name !== model.id ? model.id : "", tokensText(model)].filter((part) => part !== "");
	return parts.length > 0 ? parts.join(" · ") : ADDED;
}

/** What a model added by its id says when nothing else is known of it. */
const ADDED = "Added by you";

/** A model's limits in a few characters: "1M · 128K". */
function tokensText(model: CatalogModel): string {
	const short = (n: number) => (n >= 1_000_000 ? `${+(n / 1_000_000).toFixed(1)}M` : n >= 1_000 ? `${Math.round(n / 1_000)}K` : String(n));
	return [model.contextLimit ? `${short(model.contextLimit)} in` : null, model.outputLimit ? `${short(model.outputLimit)} out` : null].filter(Boolean).join(" · ");
}
