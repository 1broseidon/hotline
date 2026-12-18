import { type CSSProperties, type ReactNode, useEffect, useState, type KeyboardEvent } from "react";
import { type Capacity, CPU_STEP, MEMORY_STEP_MB, capacityNote, cpuCeiling, cpuLabel, memoryCeilingMb, memoryLabel, memoryMb, memorySpelling, snap } from "../../computer-limits";
import type { ComputerMount, ComputerStatus, PersonaComputer, SnapshotAnswer } from "../../generated/contract";
import { CloseIcon, PlayIcon, PlusIcon, StopIcon } from "../../icons";
import { COMPUTER_STATUS_EVERY_MS, computerMoved } from "../../computer";
import { wire } from "../../wire";
import { PathField } from "../PathField";
import { COMPUTER_ABOUT, InfoKey, NESTED, RowText, SwitchRow } from "./rows";

const STATE_WORDS: Record<ComputerStatus["state"], { value: string; action: string }> = {
	running: { value: "Running", action: "Stopping keeps the container for the next start." },
	stopped: { value: "Stopped", action: "Kept for the next start. Removing it starts over." },
	absent: { value: "No container yet", action: "Built the first time this teammate starts." },
};

const UPDATE_ABOUT =
	"Updating recreates the computer on the newer release. The workspace, prepared environments, job history and browser profile live on volumes and come back with it; anything installed into the container itself outside them is gone, and running jobs stop.";

const LIMITS_ABOUT = "Blank is 1024 processes; 0 is unlimited. A parallel build needs more.";

/** The settings without one of them, so blank means absent on the wire rather than an empty string. */
/** Whether a release splits its users, as the desk's `splits_users` reads it: 0.13 and on. */
function splitsUsers(release: string | undefined): boolean {
	const [major, minor] = (release ?? "").split(/[.-]/).map((part) => Number.parseInt(part, 10));
	if (major === undefined || minor === undefined || Number.isNaN(major) || Number.isNaN(minor)) return false;
	return major > 0 || minor >= 13;
}

function without(computer: PersonaComputer, key: "image" | "memory" | "cpus" | "pids" | "mounts"): PersonaComputer {
	const next = { ...computer };
	delete next[key];
	return next;
}

/**
 * The teammate's computer, its Settings' Computer page: the switch, and
 * under it, while there is a desktop to speak of, the Desktop row with its
 * state and its Start or Stop key, what is done with it (Remove, Update),
 * then what the container is built with under Size (image, memory, CPUs,
 * process limit) and the host folders bound in under Mounted folders. The
 * page is what a press opens, so none of it folds. Memory and CPUs reach a
 * computer when it is made, so the page says so, and offers a restart
 * while the running one has others. What its browser signs in with
 * (secrets, passkeys and the person's shared cookies) is the teammate's, on
 * its Secrets page. Every change spreads the settings it does not touch, so
 * flipping the switch never drops a mount. Blank fields are absent on the
 * wire, which is the default; a value the runtime rejects surfaces as a
 * start failure, not here. The status is a peek every few seconds while
 * the page is open — asking never wakes anything, so the row can be honest
 * about a desktop that stopped on its own. Opening the desktop lives in
 * the conversation's band, which is on screen whenever it runs.
 */
export function ComputerRows({
	personaId,
	computer,
	disabled,
	place,
	onChange,
}: {
	personaId: string;
	computer: PersonaComputer | undefined;
	disabled: boolean;
	/** The desk it runs on, in a Space where it could run on another: the row under the switch. */
	place?: ReactNode;
	/** Sends the change, answering whether the desk took it, so a field can put back what it drew. */
	onChange(computer: PersonaComputer): Promise<boolean>;
}) {
	const current: PersonaComputer = computer ?? { enabled: false };
	const enabled = current.enabled;
	const mounts = current.mounts ?? [];
	const [image, setImage] = useState(current.image ?? "");
	const [memory, setMemory] = useState(() => memoryMb(current.memory));
	const [cpus, setCpus] = useState<number | null>(current.cpus ?? null);
	const [capacity, setCapacity] = useState<Capacity | null>(null);
	const [pids, setPids] = useState(current.pids === undefined ? "" : String(current.pids));
	const [status, setStatus] = useState<ComputerStatus | null>(null);
	const [adding, setAdding] = useState(false);
	const [acting, setActing] = useState(false);
	// What the desktop row's key has asked for, until the status says it.
	const [asked, setAsked] = useState<"start" | "stop" | null>(null);
	const [refusal, setRefusal] = useState<string | null>(null);
	const [updateTold, setUpdateTold] = useState(false);
	const [checking, setChecking] = useState(false);
	const [checked, setChecked] = useState<string | null>(null);

	useEffect(() => {
		setImage(current.image ?? "");
	}, [current.image]);
	useEffect(() => {
		setMemory(memoryMb(current.memory));
	}, [current.memory]);
	useEffect(() => {
		setCpus(current.cpus ?? null);
	}, [current.cpus]);
	// What the machine has to give, so the sliders stop there. Asked when the
	// grant is on; the desk caches its answer, so asking again is cheap.
	useEffect(() => {
		if (!enabled) return;
		let gone = false;
		void wire
			.command("computer.capacity", {})
			.then((seen) => {
				if (!gone) setCapacity(seen);
			})
			.catch(() => {
				if (!gone) setCapacity(null);
			});
		return () => {
			gone = true;
		};
	}, [enabled]);
	useEffect(() => {
		setPids(current.pids === undefined ? "" : String(current.pids));
	}, [current.pids]);

	useEffect(() => {
		setAdding(false);
		let gone = false;
		const ask = () => {
			void wire
				.command("computer.status", { personaId })
				.then((seen) => {
					// The pane asks every few seconds; an answer that says what the
					// last one said keeps the status it has, so nothing draws again.
					if (!gone) setStatus((was) => (was !== null && JSON.stringify(was) === JSON.stringify(seen) ? was : seen));
				})
				.catch(() => {
					if (!gone) setStatus(null);
				});
		};
		ask();
		// Without the grant, one look is enough to find a computer left from
		// before it was turned off; every tick costs the desk a runtime probe.
		const timer = enabled ? setInterval(ask, COMPUTER_STATUS_EVERY_MS) : undefined;
		return () => {
			gone = true;
			clearInterval(timer);
		};
	}, [personaId, enabled]);

	// A field or slider draws its change before the desk answers. Refused,
	// it goes back to what the computer still has: the record did not move,
	// so its effect above never fires to put it back. The page says why.
	const send = (next: PersonaComputer, revert: () => void) => {
		void onChange(next).then((saved) => {
			if (!saved) revert();
		});
	};

	// A slider saves where it is let go, and only when it moved.
	const commitMemory = () => {
		if (memory === memoryMb(current.memory)) return;
		const was = current.memory;
		send({ ...current, memory: memorySpelling(memory) }, () => setMemory(memoryMb(was)));
	};
	const commitCpus = () => {
		if (cpus === (current.cpus ?? null)) return;
		const was = current.cpus ?? null;
		send(cpus === null ? without(current, "cpus") : { ...current, cpus }, () => setCpus(was));
	};

	// One step past the most CPUs the machine has is no cap at all.
	const cpuTop = capacity ? cpuCeiling(capacity) : Math.max(cpus ?? 0, 1);

	const commitText = (key: "image" | "memory", draft: string, setDraft: (value: string) => void) => {
		const trimmed = draft.trim();
		setDraft(trimmed);
		if (trimmed === (current[key] ?? "")) return;
		const was = current[key] ?? "";
		send(trimmed === "" ? without(current, key) : { ...current, [key]: trimmed }, () => setDraft(was));
	};

	const commitPids = () => {
		const trimmed = pids.trim();
		const was = current.pids === undefined ? "" : String(current.pids);
		if (trimmed === "") {
			setPids("");
			if (current.pids !== undefined) send(without(current, "pids"), () => setPids(was));
			return;
		}
		const count = Number(trimmed);
		if (!Number.isInteger(count) || count < 0) {
			setPids(was);
			return;
		}
		setPids(String(count));
		if (count !== current.pids) send({ ...current, pids: count }, () => setPids(was));
	};

	const setMounts = (next: ComputerMount[]) => {
		void onChange(next.length === 0 ? without(current, "mounts") : { ...current, mounts: next });
	};

	const act = async (cmd: "computer.start" | "computer.stop" | "computer.remove" | "computer.update" | "computer.restart") => {
		if (acting) return;
		setActing(true);
		setRefusal(null);
		setAsked(cmd === "computer.start" ? "start" : cmd === "computer.stop" ? "stop" : null);
		try {
			await wire.command(cmd, { personaId });
			setStatus(await wire.command("computer.status", { personaId }));
			computerMoved(personaId);
		} catch (error) {
			// A refusal says itself in the state's sentence, under the desktop's row.
			setRefusal(error instanceof Error ? error.message : String(error));
		} finally {
			setActing(false);
			setAsked(null);
		}
	};

	// The person's answer for the snapshots from before split mode.
	const answerSnapshots = async (snapshots: SnapshotAnswer) => {
		if (acting) return;
		setActing(true);
		setRefusal(null);
		try {
			await wire.command("computer.migration.answer", { personaId, snapshots });
			setStatus(await wire.command("computer.status", { personaId }));
		} catch (error) {
			setRefusal(error instanceof Error ? error.message : String(error));
		} finally {
			setActing(false);
		}
	};

	// The desk asks the release endpoint on its own every few hours; this
	// asks now, and re-reads the status so an offer to update appears at
	// once rather than on the next poll.
	const checkReleases = async () => {
		if (checking) return;
		setChecking(true);
		try {
			const releases = await wire.command("computer.releases.check", {});
			const seen = await wire.command("computer.status", { personaId });
			setStatus(seen);
			const when = new Date().toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
			setChecked(
				releases.error !== undefined
					? releases.error
					: seen.available !== undefined
						? `${seen.available} is available · checked ${when}`
						: `Up to date · checked ${when}`,
			);
		} catch (error) {
			setChecked(error instanceof Error ? error.message : String(error));
		} finally {
			setChecking(false);
		}
	};

	const state = status?.state ?? "absent";
	const words = STATE_WORDS[state];
	// There is a desktop to speak of while the grant is on, or one is left from before it was turned off.
	const desktop = current.enabled || state !== "absent";
	// The desktop row's key: Stop while it runs, Start while the grant is on
	// and it does not, each saying it at once while the desk works on it.
	const shown = asked === "start" ? "Starting…" : asked === "stop" ? "Stopping…" : words.value;
	// Stopped with nothing to tell, the desktop's state and Remove's warning are one row's.
	const lone = state === "stopped" && refusal === null;
	const desktopKey =
		state === "running" ? (
			<button type="button" className="control btn-icon" title="Stop" aria-label="Stop the computer" disabled={acting} onClick={() => void act("computer.stop")}>
				<StopIcon />
			</button>
		) : enabled ? (
			<button type="button" className="control btn-icon" title="Start" aria-label="Start the computer" disabled={acting || disabled} onClick={() => void act("computer.start")}>
				<PlayIcon />
			</button>
		) : null;
	const onEnter = (commit: () => void) => (event: KeyboardEvent<HTMLInputElement>) => {
		if (event.key !== "Enter") return;
		event.preventDefault();
		commit();
	};

	return (
		<>
			<div className="grouped">
				<SwitchRow title="A computer of its own" about={COMPUTER_ABOUT} checked={current.enabled} disabled={disabled} onChange={(on) => void onChange({ ...current, enabled: on })} />
				{place}
				{desktop && (
					<>
						{/* A stopped desktop is one row: what it is, what Remove does, and Remove. */}
						{lone ? (
							<div className="group-row">
								<span className="group-row-text">
									<span className="group-row-title">Desktop</span>
									<span className="group-row-detail">{asked === "start" ? "Starting…" : "Stopped. Removing it starts over."}</span>
								</span>
								<button type="button" className="control btn-quiet btn-sm" disabled={acting} onClick={() => void act("computer.remove")}>
									Remove
								</button>
								{desktopKey}
							</div>
						) : (
							<div className="group-row">
								<RowText title="Desktop" value={shown} />
								{desktopKey}
							</div>
						)}
						{/* The one notice a teammate gets when keys granted to it wait for a computer that runs its key proxy. One already on a release that splits, with nothing to update to, started before this desk took its boot's key: only a restart helps it. */}
						{state === "running" && status?.protection === "needsUpdate" && (
							<div className={NESTED}>
								<RowText title="Keys waiting" value={status.available !== undefined ? `until ${status.available}` : splitsUsers(status.release) ? "restart the computer" : "until a newer computer"} />
								{status.available !== undefined && (
									<button type="button" className="control btn-quiet btn-sm" disabled={acting || disabled} onClick={() => void act("computer.update")}>
										Update
									</button>
								)}
							</div>
						)}
						{/* The same notice after the update: what becomes of the snapshots from before it, asked once, and nothing erased until it is answered. */}
						{state === "running" && status?.migration !== undefined && (
							<div className={`${NESTED} flex-col items-stretch gap-1.5`}>
								<RowText title="Old snapshots" value={`${status.migration.snapshots.length} on hold`} />
								<span className="group-row-detail" style={{ whiteSpace: "normal" }}>
									Snapshots from before the update may hold old sign-ins, so none is restored until you choose. Passwords and keys this computer had before may have been read: change them.
								</span>
								<span className="flex flex-wrap gap-1.5">
									{(["clean", "delete", "keep"] as const).map((choice) => (
										<button key={choice} type="button" className="control btn-quiet btn-sm" disabled={acting || disabled} onClick={() => void answerSnapshots(choice)}>
											{choice === "clean" ? "Clean" : choice === "delete" ? "Delete" : "Keep for now"}
										</button>
									))}
								</span>
							</div>
						)}
						{!lone && (
							<div className={`group-hint${refusal !== null ? " text-danger" : ""}`}>
								<span>{refusal ?? words.action}</span>
								{state === "stopped" && (
									<button type="button" className="control btn-quiet btn-sm" disabled={acting} onClick={() => void act("computer.remove")}>
										Remove
									</button>
								)}
							</div>
						)}
						<div className="group-row">
							<span className="group-row-text">
								<span className="group-row-title">Updates</span>
								<span className="group-row-detail">{checking ? "Checking…" : (checked ?? `Running ${status?.release ?? "an unknown release"}`)}</span>
							</span>
							<button type="button" className="control btn-quiet btn-sm" disabled={checking || disabled} onClick={() => void checkReleases()}>
								{checking ? "Checking…" : "Check now"}
							</button>
						</div>
						{status?.available !== undefined && (
							<>
								<div className="group-row">
									<RowText title={`Running ${status.release ?? "an older release"}`} value={`${status.available} is available`} />
									<span className="-my-1 flex">
										<InfoKey about={UPDATE_ABOUT} label="About updating" open={updateTold} onToggle={() => setUpdateTold((was) => !was)} />
									</span>
									<button type="button" className="control btn-quiet btn-sm" disabled={acting || disabled} onClick={() => void act("computer.update")}>
										Update
									</button>
								</div>
								{status.updateFailed !== undefined && (
									<div className={NESTED}>
										<span className="group-row-text">
											<span className="group-row-detail text-danger" style={{ whiteSpace: "normal" }}>
												{`The update did not finish, so the computer keeps ${status.release ?? "the release it has"}: ${status.updateFailed}`}
											</span>
										</span>
									</div>
								)}
								{updateTold && (
									<div className={NESTED}>
										<span className="group-row-text">
											<span className="group-row-detail" style={{ whiteSpace: "normal" }}>
												{UPDATE_ABOUT}
											</span>
										</span>
									</div>
								)}
							</>
						)}
					</>
				)}
			</div>
			{desktop && (
				<>
					<h3 className="label">Size</h3>
					<div className="grouped">
						<div className="menu-field">
							<label htmlFor="edit-computer-image">Image</label>
							<input
								id="edit-computer-image"
								className="field font-mono text-sm"
								placeholder="Desk default"
								autoComplete="off"
								spellCheck={false}
								disabled={disabled}
								value={image}
								onChange={(event) => setImage(event.target.value)}
								onBlur={() => commitText("image", image, setImage)}
								onKeyDown={onEnter(() => commitText("image", image, setImage))}
							/>
						</div>
						<SliderRow
							id="edit-computer-memory"
							title="Memory"
							label={memoryLabel(memory)}
							min={MEMORY_STEP_MB}
							max={capacity ? Math.max(memoryCeilingMb(capacity), memory) : Math.max(16 * 1024, memory)}
							step={MEMORY_STEP_MB}
							value={memory}
							disabled={disabled}
							onChange={(value) => setMemory(snap(value, MEMORY_STEP_MB, MEMORY_STEP_MB, capacity ? Math.max(memoryCeilingMb(capacity), memory) : Math.max(16 * 1024, memory)))}
							onCommit={commitMemory}
						/>
						<SliderRow
							id="edit-computer-cpus"
							title="CPU"
							label={cpuLabel(cpus, capacity)}
							min={CPU_STEP}
							max={cpuTop + CPU_STEP}
							step={CPU_STEP}
							value={cpus ?? cpuTop + CPU_STEP}
							disabled={disabled || !capacity}
							onChange={(value) => {
								const at = snap(value, CPU_STEP, CPU_STEP, cpuTop + CPU_STEP);
								setCpus(at > cpuTop ? null : at);
							}}
							onCommit={commitCpus}
						/>
						<div className="group-hint">
							<span>Applies the next time the computer starts.</span>
							{state === "running" && status?.limitsChanged === true && (
								<button type="button" className="control btn-quiet btn-sm" disabled={acting || disabled} onClick={() => void act("computer.restart")}>
									Restart to apply
								</button>
							)}
						</div>
						{capacity && capacityNote(capacity) && <p className="group-hint">{capacityNote(capacity)}</p>}
						<LimitRow id="edit-computer-pids" title="Processes" about={LIMITS_ABOUT} placeholder="1024" numeric disabled={disabled} value={pids} onChange={setPids} onCommit={commitPids} />
					</div>
					<h3 className="label">Mounted folders</h3>
					<div className="grouped">
						{mounts.map((mount, index) => (
							<div key={`${mount.host}:${mount.path}`} className="group-row">
								<span className="group-row-text">
									<span className="group-row-title font-mono text-sm" title={mount.host}>
										{mount.host}
									</span>
									<span className="group-row-detail font-mono" title={mount.path}>
										{mount.path}
										{mount.readonly && <span className="font-sans"> · read-only</span>}
									</span>
								</span>
								<button
									type="button"
									className="control btn-icon -mr-1.5"
									aria-label="Remove this mount"
									title="Remove"
									disabled={disabled}
									onClick={() => setMounts(mounts.filter((_, at) => at !== index))}
								>
									<CloseIcon />
								</button>
							</div>
						))}
						{adding ? (
							<AddMount
								disabled={disabled}
								onAdd={(mount) => {
									setMounts([...mounts, mount]);
									setAdding(false);
								}}
								onCancel={() => setAdding(false)}
							/>
						) : (
							<button type="button" className="group-row group-row-add" disabled={disabled} onClick={() => setAdding(true)}>
								<PlusIcon />
								Mount a folder
							</button>
						)}
					</div>
				</>
			)}
		</>
	);
}

/**
 * A limit on a slider: its name, what it is set to, and the track. It saves
 * where it is let go, by pointer or by keyboard, so a drag is one change.
 */
function SliderRow({
	id,
	title,
	label,
	min,
	max,
	step,
	value,
	disabled,
	onChange,
	onCommit,
}: {
	id: string;
	title: string;
	label: string;
	min: number;
	max: number;
	step: number;
	value: number;
	disabled: boolean;
	onChange(value: number): void;
	onCommit(): void;
}) {
	return (
		<div className="slider-row">
			<label htmlFor={id}>{title}</label>
			<span className="slider-value" aria-hidden>
				{label}
			</span>
			<input
				id={id}
				type="range"
				className="menu-slider"
				style={{ "--at": `${max > min ? ((value - min) / (max - min)) * 100 : 0}%` } as CSSProperties}
				min={min}
				max={max}
				step={step}
				value={value}
				aria-valuetext={label}
				disabled={disabled}
				onChange={(event) => onChange(Number(event.target.value))}
				onPointerUp={onCommit}
				onKeyUp={onCommit}
				onBlur={onCommit}
			/>
		</div>
	);
}

/** A limit as one row: the title, and a short field at the right whose placeholder is the default. */
function LimitRow({
	id,
	title,
	about,
	placeholder,
	numeric = false,
	disabled,
	value,
	onChange,
	onCommit,
}: {
	id: string;
	title: string;
	about?: string;
	placeholder: string;
	numeric?: boolean;
	disabled: boolean;
	value: string;
	onChange(value: string): void;
	onCommit(): void;
}) {
	const [told, setTold] = useState(false);
	return (
		<>
			<div className="group-row">
				<label className="group-row-text" htmlFor={id}>
					<span className="group-row-title">{title}</span>
				</label>
				{about !== undefined && (
					<span className="-my-1 flex">
						<InfoKey about={about} label={`About ${title}`} open={told} onToggle={() => setTold((was) => !was)} />
					</span>
				)}
				<input
					id={id}
					className="field w-20 text-right font-mono text-sm"
					placeholder={placeholder}
					autoComplete="off"
					spellCheck={false}
					inputMode={numeric ? "numeric" : "text"}
					disabled={disabled}
					value={value}
					onChange={(event) => onChange(event.target.value)}
					onBlur={onCommit}
					onKeyDown={(event) => {
						if (event.key !== "Enter") return;
						event.preventDefault();
						onCommit();
					}}
				/>
			</div>
			{told && about !== undefined && (
				<div className={NESTED}>
					<span className="group-row-text">
						<span className="group-row-detail" style={{ whiteSpace: "normal" }}>
							{about}
						</span>
					</span>
				</div>
			)}
		</>
	);
}

/**
 * A new mount: a host folder, where it lands inside, and whether the
 * teammate may write to it. Read-only is the default because a teammate
 * tests a checkout, it does not edit it in place. The container path must
 * be absolute; whether it exists or collides with one of Hotline's is the
 * core's call, at the next start.
 */
function AddMount({
	disabled,
	onAdd,
	onCancel,
}: {
	disabled: boolean;
	onAdd(mount: ComputerMount): void;
	onCancel(): void;
}) {
	const [host, setHost] = useState("");
	const [path, setPath] = useState("");
	const [readonly, setReadonly] = useState(true);
	const ready = host.trim() !== "" && path.trim().startsWith("/");

	return (
		<div className="group-row flex-col items-stretch gap-3 py-3">
			<div>
				<label className="label" htmlFor="mount-host">
					Host folder
				</label>
				<PathField id="mount-host" value={host} placeholder="~/Projects/checkout" onChange={setHost} />
			</div>
			<div>
				<label className="label" htmlFor="mount-path">
					Inside the desktop
				</label>
				<input
					id="mount-path"
					className="field font-mono text-sm"
					placeholder="/home/agent/checkout"
					autoComplete="off"
					spellCheck={false}
					value={path}
					onChange={(event) => setPath(event.target.value)}
				/>
			</div>
			<label className="flex items-center gap-2 text-sm text-ink-2">
				<input type="checkbox" className="check" checked={readonly} onChange={(event) => setReadonly(event.target.checked)} />
				Read-only
			</label>
			<div className="flex justify-end gap-2">
				<button type="button" className="control btn-quiet" onClick={onCancel}>
					Cancel
				</button>
				<button
					type="button"
					className="control btn"
					disabled={disabled || !ready}
					onClick={() => onAdd({ host: host.trim(), path: path.trim(), readonly })}
				>
					Mount
				</button>
			</div>
		</div>
	);
}
