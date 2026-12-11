import { useState } from "react";
import type { ConnectFoot } from "./ConnectProvider";
import type { Credential, OpenAiApi } from "../generated/contract";
import { Refusal } from "../ui/Refusal";
import { wire } from "../wire";
import { Chips } from "../ui/Chips";
import { Segmented } from "../ui/Segmented";
import { Group } from "./settings/Group";
import { FormFoot, FormRow, PrimaryButton, TextKey } from "./settings/Rows";

export function CustomProviderForm({ credential, flat = false, foot, onSaved, onCancel }: {
	credential: Credential | undefined;
	/** Flat only: the holder's own foot in place of Cancel and Save (the setup wizard's), under the form and what was said. */
	foot?: ConnectFoot | undefined;
	/** Drawn on a settings page: its groups and form rows, segmented choices rather than chips. */
	flat?: boolean;
	onSaved(credential: Credential): void;
	onCancel(): void;
}) {
	const [name, setName] = useState(credential?.label ?? "");
	const [baseUrl, setBaseUrl] = useState(credential?.baseUrl ?? "");
	const [api, setApi] = useState<OpenAiApi>(credential?.custom?.api ?? "responses");
	const [useKey, setUseKey] = useState(credential?.credentialKind === "api_key");
	const [secret, setSecret] = useState("");
	const [models, setModels] = useState(credential?.custom?.models.join("\n") ?? "");
	const [busy, setBusy] = useState(false);
	const [refusal, setRefusal] = useState<string | null>(null);
	const [discovered, setDiscovered] = useState<number | null>(null);

	const keyInput = (): string | undefined => {
		if (!useKey) return "";
		if (secret.trim()) return secret.trim();
		if (credential?.credentialKind === "api_key") return undefined;
		throw new Error("API key required");
	};

	const run = async (work: () => Promise<void>) => {
		if (busy) return;
		setBusy(true);
		setRefusal(null);
		try { await work(); }
		catch (error) { setRefusal(error instanceof Error ? error.message : String(error)); }
		finally { setBusy(false); }
	};

	const discover = () => run(async () => {
		const key = keyInput();
		const ids = await wire.command("credential.custom_models", {
			...(credential ? { id: credential.id } : {}), baseUrl, ...(key === undefined ? {} : { secret: key }),
		});
		setModels(ids.join("\n"));
		setDiscovered(ids.length);
	});

	const save = () => run(async () => {
		const key = keyInput();
		const saved = await wire.command("credential.custom_save", {
			...(credential ? { id: credential.id } : {}),
			draft: { name, baseUrl, api, models: models.split("\n"), ...(key === undefined ? {} : { secret: key }) },
		});
		onSaved(saved);
	});

	if (flat)
		return (
			<form onSubmit={(event) => { event.preventDefault(); void save(); }}>
				<fieldset disabled={busy} className="m-0 min-w-0 border-0 p-0">
					<Group title="Connection">
						<FormRow label="Name" htmlFor="custom-name">
							<input id="custom-name" className="field" value={name} onChange={(event) => setName(event.target.value)} placeholder="LM Studio" required />
						</FormRow>
						<FormRow wide label="Base URL" htmlFor="custom-url">
							<input id="custom-url" type="url" className="field font-mono text-sm" value={baseUrl} onChange={(event) => setBaseUrl(event.target.value)} placeholder="http://localhost:1234/v1" spellCheck={false} autoComplete="off" required />
						</FormRow>
						<FormRow label="API">
							<Segmented value={api} choices={[{ id: "responses" as OpenAiApi, name: "Responses" }, { id: "chat_completions" as OpenAiApi, name: "Chat Completions" }]} label="API" onChange={(id) => setApi(id)} />
						</FormRow>
						<FormRow label="Key">
							<Segmented value={useKey ? "key" : "none"} choices={[{ id: "none", name: "No key" }, { id: "key", name: "API key" }]} label="Server key" onChange={(id) => { setUseKey(id === "key"); setSecret(""); }} />
						</FormRow>
						{useKey && (
							<FormRow wide label="API key" htmlFor="custom-key">
								<input id="custom-key" type="password" className="field font-mono text-sm" value={secret} onChange={(event) => setSecret(event.target.value)} placeholder={credential?.credentialKind === "api_key" ? "Blank keeps the saved key" : "API key"} autoComplete="off" spellCheck={false} />
								{credential?.credentialKind === "api_key" && <span className="set-hint">New URL needs the key again</span>}
							</FormRow>
						)}
					</Group>
					<Group title="Models" action={<TextKey disabled={!baseUrl.trim()} onClick={() => void discover()}>Discover</TextKey>}>
						<FormRow wide label="Model IDs" htmlFor="custom-models">
							<textarea id="custom-models" className="field min-h-32 w-full font-mono text-sm" rows={5} value={models} onChange={(event) => setModels(event.target.value)} placeholder="One model ID per line" spellCheck={false} required />
							<span className="set-hint" role={discovered === null ? undefined : "status"}>
								{discovered === null ? "Models must support tools" : discovered === 0 ? "No models found" : `Found ${discovered} models`}
							</span>
						</FormRow>
					</Group>
					{foot === undefined && (
						<FormFoot>
							<TextKey onClick={onCancel}>Cancel</TextKey>
							<PrimaryButton type="submit" disabled={!name.trim() || !baseUrl.trim() || !models.trim()}>
								{busy ? "Working…" : "Save connection"}
							</PrimaryButton>
						</FormFoot>
					)}
				</fieldset>
				{refusal !== null && <Refusal message={refusal} />}
				{foot?.({ label: busy ? "Working…" : "Save connection", disabled: busy || !name.trim() || !baseUrl.trim() || !models.trim() })}
			</form>
		);
	return (
		<form onSubmit={(event) => { event.preventDefault(); void save(); }}>
			<h3 className="group-title">{credential ? "Edit connection" : "OpenAI-compatible connection"}</h3>
			<fieldset disabled={busy} className="grouped min-w-0">
				<div className="group-row">
					<label className="w-24 shrink-0 text-sm text-ink-2" htmlFor="custom-name">Name</label>
					<input id="custom-name" className="field min-w-0 flex-1" value={name} onChange={(event) => setName(event.target.value)} placeholder="LM Studio or Together AI" required />
				</div>
				<div className="group-row">
					<label className="w-24 shrink-0 text-sm text-ink-2" htmlFor="custom-url">Base URL</label>
					<input id="custom-url" type="url" className="field min-w-0 flex-1 font-mono text-sm" value={baseUrl} onChange={(event) => setBaseUrl(event.target.value)} placeholder="http://localhost:1234/v1" spellCheck={false} autoComplete="off" required />
				</div>
				<div className="group-row">
					<span className="w-24 shrink-0 text-sm text-ink-2">API</span>
					<Chips
						value={api}
						choices={[
							{ id: "responses" as OpenAiApi, name: "Responses" },
							{ id: "chat_completions" as OpenAiApi, name: "Chat Completions" },
						]}
						label="API"
						onChange={(id) => setApi(id as OpenAiApi)}
					/>
				</div>
				<div className="group-row">
					<span className="w-24 shrink-0 text-sm text-ink-2">Key</span>
					<Chips
						value={useKey ? "key" : "none"}
						choices={[
							{ id: "none", name: "No key" },
							{ id: "key", name: "API key" },
						]}
						label="Server key"
						onChange={(id) => {
							setUseKey(id === "key");
							setSecret("");
						}}
					/>
				</div>
				{useKey && <div className="group-row flex-wrap">
					<label className="w-24 shrink-0 text-sm text-ink-2" htmlFor="custom-key">API key</label>
					<input id="custom-key" type="password" className="field min-w-0 flex-1 font-mono text-sm" value={secret} onChange={(event) => setSecret(event.target.value)} placeholder={credential?.credentialKind === "api_key" ? "Blank keeps the saved key" : "API key"} autoComplete="off" spellCheck={false} />
					{credential?.credentialKind === "api_key" && <p className="w-full text-sm text-ink-3">New URL needs the key again</p>}
				</div>}
				<div className="group-row flex-col items-stretch gap-2">
					<div className="flex items-center justify-between gap-2">
						<label className="text-sm text-ink-2" htmlFor="custom-models">Model IDs</label>
						<button type="button" className="control btn-quiet" disabled={!baseUrl.trim()} onClick={() => void discover()}>Discover models</button>
					</div>
					<textarea id="custom-models" className="field min-h-32 w-full font-mono text-sm" rows={5} value={models} onChange={(event) => setModels(event.target.value)} placeholder="One model ID per line" spellCheck={false} required />
					<p className="text-sm text-ink-3">Models must support tools</p>
					{discovered !== null && <p className="text-sm text-ink-3" role="status">{discovered === 0 ? "No models found" : `Found ${discovered} models`}</p>}
				</div>
				<div className="group-row justify-end">
					<button type="button" className="control btn-quiet" onClick={onCancel}>Cancel</button>
					<button type="submit" className="control btn-primary" disabled={!name.trim() || !baseUrl.trim() || !models.trim()}>{busy ? "Working…" : "Save connection"}</button>
				</div>
			</fieldset>
			{refusal !== null && <Refusal message={refusal} />}
		</form>
	);
}
