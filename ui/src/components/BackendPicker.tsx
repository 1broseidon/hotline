import { useEffect, useState, type KeyboardEvent } from "react";
import type { BackendChoice } from "../generated/contract";
import { wire } from "../wire";
import { ChevronDownIcon, ChevronRightIcon } from "../icons";
import { Group } from "./settings/Group";
import { Footnote, RowText, Value } from "./settings/Rows";

/** Hotline Agent's stored backend id. The picker puts this row first even if
 *  the caller hands the array in another order. */
const HOTLINE_AGENT = "hotline";

/**
 * The harnesses shown above the fold, beside Hotline Agent: the ones with a
 * flagship model of their own, so choosing one is choosing a lab. The
 * rest of the catalogue is mostly multi-provider harnesses, which would
 * only compete with Hotline Agent for the same keys, so they wait behind
 * the disclosure — still there, still startable.
 */
const FEATURED = new Set(["claude-acp", "codex-acp", "grok-build"]);

/**
 * Hotline Agent first, then the featured harnesses by name, each greyed with
 * the sentence that names what is missing when this machine cannot start
 * it. Everything else sits behind a disclosure, the startable ones first.
 *
 * Settings › Providers › New teammates › Agent draws it, as two groups of radio rows.
 */
export function BackendPicker({
	backends,
	selected,
	name,
	label,
	onSelect,
}: {
	backends: BackendChoice[];
	selected: string;
	name: string;
	/** What the choice is, said to a screen reader for both groups. */
	label: string;
	onSelect(id: string): void;
}) {
	const connected = useConnectedProviders();
	const { ready, more } = arrange(backends);
	const selectedIsMore = more.some((one) => one.id === selected);
	const [open, setOpen] = useState(selectedIsMore);

	useEffect(() => {
		if (selectedIsMore) setOpen(true);
	}, [selectedIsMore]);

	const stop =
		ready.some((one) => one.id === selected) || (open && more.some((one) => one.id === selected))
			? selected
			: (ready[0]?.id ?? "");

	const onKey = (event: KeyboardEvent<HTMLDivElement>) => {
		if (event.key !== "ArrowDown" && event.key !== "ArrowUp" && event.key !== "ArrowRight" && event.key !== "ArrowLeft") {
			return;
		}
		// Native radios skip anything that is not a radio, so the disclosure
		// would be unreachable and hidden rows would still take an arrow.
		const rows = Array.from(event.currentTarget.querySelectorAll<HTMLElement>("[data-picker-row]"));
		if (rows.length === 0) return;
		const target = event.target as Node;
		const from = rows.findIndex((row) => row === target || row.contains(target) || target.contains(row));
		if (from < 0) return;
		event.preventDefault();
		const step = event.key === "ArrowUp" || event.key === "ArrowLeft" ? -1 : 1;
		const next = rows[(from + step + rows.length) % rows.length];
		if (next === undefined) return;
		next.focus();
		if (next.dataset["off"] === undefined && next.dataset["backendId"] !== undefined) {
			onSelect(next.dataset["backendId"]);
		}
	};

	const choice = (backend: BackendChoice) => (
		<Choice
			key={backend.id}
			backend={backend}
			{...(backend.id === HOTLINE_AGENT ? hotlineAgentDetail(connected) : { detail: backend.unavailable ?? backend.description })}
			off={backend.unavailable !== undefined}
			name={name}
			selected={selected}
			tabIndex={stop === backend.id ? 0 : -1}
			onSelect={onSelect}
		/>
	);
	const builtIn = ready.filter((one) => one.id === HOTLINE_AGENT);
	const external = ready.filter((one) => one.id !== HOTLINE_AGENT);

	// Two groups, not one: Hotline Agent is the agent and any model, the rest
	// are someone else's agent with its own login. In one list the two read
	// as the same kind of choice. One radio group holds both, so the arrows
	// walk from one to the other.
	return (
		<div role="radiogroup" aria-label={label} onKeyDown={onKey}>
			{builtIn.length > 0 && <Group title="Built in">{builtIn.map(choice)}</Group>}
			{(external.length > 0 || more.length > 0) && (
				<Group title="Agents you already use">
					{external.map(choice)}
					{more.length > 0 && (
						<button
							type="button"
							data-picker-row=""
							tabIndex={stop === "" ? 0 : -1}
							className="set-row set-open"
							aria-expanded={open}
							onClick={() => setOpen((was) => !was)}
						>
							<RowText title="More agents" detail={open ? undefined : more.map((one) => one.name).join(", ")} />
							<span className="set-end">
								<Value>{more.length}</Value>
								{open ? <ChevronDownIcon className="set-slot" /> : <ChevronRightIcon className="set-slot" />}
							</span>
						</button>
					)}
					{open && more.map(choice)}
					<Footnote>Own sign-in, models and tools</Footnote>
				</Group>
			)}
		</div>
	);
}

function arrange(backends: BackendChoice[]): { ready: BackendChoice[]; more: BackendChoice[] } {
	const byName = (a: BackendChoice, b: BackendChoice) => a.name.localeCompare(b.name);
	const hotline = backends.filter((one) => one.id === HOTLINE_AGENT);
	const featured = backends.filter((one) => FEATURED.has(one.id)).sort(byName);
	const rest = backends.filter((one) => one.id !== HOTLINE_AGENT && !FEATURED.has(one.id));
	const startable = rest.filter((one) => one.unavailable === undefined).sort(byName);
	const missing = rest.filter((one) => one.unavailable !== undefined).sort(byName);
	return { ready: [...hotline, ...featured], more: [...startable, ...missing] };
}

/**
 * The names of the providers connected now, live ones only, said under
 * Hotline Agent: it runs on these, and nothing else in the list does.
 */
function useConnectedProviders(): string[] | null {
	const [names, setNames] = useState<string[] | null>(null);
	useEffect(() => {
		let current = true;
		void Promise.all([wire.command("credential.list", {}), wire.command("providers.list", {})])
			.then(([credentials, providers]) => {
				if (!current) return;
				const live = credentials
					.filter((one) => !one.revoked)
					.map((one) => providers.find((provider) => provider.id === one.providerId)?.name ?? one.label);
				setNames([...new Set(live)].sort((a, b) => a.localeCompare(b)));
			})
			.catch(() => {
				if (current) setNames([]);
			});
		return () => {
			current = false;
		};
	}, []);
	return names;
}

/** What Hotline Agent runs on: the providers connected now, or a word that none are. */
function hotlineAgentDetail(connected: string[] | null): { detail: string; tone?: "warn" } {
	if (connected === null) return { detail: "Any model from your providers" };
	if (connected.length === 0) return { detail: "No provider connected yet", tone: "warn" };
	return { detail: `Any model from ${connected.join(", ")}` };
}

function Choice({
	backend,
	detail,
	tone,
	off,
	name,
	selected,
	tabIndex,
	onSelect,
}: {
	backend: BackendChoice;
	detail: string;
	tone?: "warn" | undefined;
	off: boolean;
	name: string;
	selected: string;
	tabIndex: number;
	onSelect(id: string): void;
}) {
	return (
		<label className="set-row set-choice set-radio-row" data-dim={off || undefined}>
			<input
				type="radio"
				className="radio"
				data-picker-row=""
				data-backend-id={backend.id}
				data-off={off ? "true" : undefined}
				name={name}
				checked={selected === backend.id}
				tabIndex={tabIndex}
				aria-disabled={off ? true : undefined}
				onChange={() => {
					if (off) return;
					onSelect(backend.id);
				}}
			/>
			<RowText title={backend.name} detail={detail} tone={tone} />
		</label>
	);
}
