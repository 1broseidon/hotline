import { createContext, type ReactNode, useEffect, useRef, useState } from "react";
import { LOCAL_DESK, useDesks, wireFor } from "../desks";
import { linkDesk } from "../deskLinks";
import type { Space } from "../generated/contract";
import { refreshSpaces, useSpaces } from "../spaces";
import { platform } from "../native";
import { Refusal } from "../ui/Refusal";
import { Titlebar } from "../ui/Titlebar";
import { WindowEdges } from "../ui/WindowEdges";
import { AddDesk } from "./AddDesk";
import { ArrowRightIcon } from "../icons";
import { LiveMark } from "./Hello";
import { OWNER_NOTICE } from "./WorkConsent";
import { visibleWords } from "./deskWords";

export const JoinSpace = createContext<(() => void) | null>(null);

type Setup = { space: Space | null; upgraded: boolean };
type Step = "choose" | "start" | "invite" | "waiting" | { deskId: string; key?: string; id?: string };
const message = (error: unknown) => error instanceof Error ? error.message : String(error);

/** Keep the whole application, including its keyboard shortcuts, behind the
 * local desk's decision. A remote desk opening first cannot make it for us. */
export function SpaceSetup({ children }: { children: ReactNode }) {
	const desks = useDesks();
	const line = desks.some((d) => d.id === LOCAL_DESK) ? wireFor(LOCAL_DESK) : null;
	const spaces = useSpaces();
	const here = spaces.find((s) => s.deskIds.includes(LOCAL_DESK));
	const membership = here?.unverified ? undefined : here?.ungrouped ? null : here?.id;
	const [setup, setSetup] = useState<Setup | "legacy">();
	const [leaving, setLeaving] = useState<string>();
	const showOnce = useRef(false);
	const [step, setStep] = useState<Step>("choose");
	const [name, setName] = useState("Personal");
	const [busy, setBusy] = useState(false);
	const [problem, setProblem] = useState<string>();
	const request = useRef(0);
	const input = useRef<HTMLInputElement>(null);
	const peer = typeof step === "object" ? spaces.find((s) => s.deskIds.includes(step.deskId)) : undefined;
	useEffect(() => {
		if (typeof step !== "object" || step.id || !peer || peer.ungrouped || peer.unverified) return;
		const key = desks.find((d) => d.id === step.deskId)?.key;
		if (key) setStep({ ...step, id: peer.id, key });
	}, [step, peer, desks]);
	const waiting = setup !== "legacy" && setup?.space === null;
	useEffect(() => {
		if (!line) return;
		if (membership === null) setSetup((was) => was !== "legacy" && was?.space ? undefined : was);
		let timer: ReturnType<typeof setInterval> | undefined;
		const off = line.onConnection((state) => {
			clearInterval(timer);
			if (state !== "open") return;
			if (!line.can("spaceSetup")) {
				setSetup("legacy");
				return;
			}
			const read = () => {
				const current = ++request.current;
				line.command("spaces.setup", {}).then((status) => {
					if (request.current !== current) return;
					setSetup(status);
					if (status.space && membership !== status.space.id) refreshSpaces();
					if (status.space && !status.upgraded) {
						setStep("choose");
						setProblem(undefined);
					}
				}, (error) => {
					if (request.current === current) setProblem(message(error));
				});
			};
			if (!busy) {
				read();
				// Invitation codes may be accepted on the other desk after Done.
				if (waiting && step !== "choose" && step !== "start") timer = setInterval(read, 2000);
			}
		});
		return () => { ++request.current; clearInterval(timer); off(); };
	}, [line, busy, waiting, step, membership]);
	useEffect(() => { if (step === "start") input.current?.select(); }, [step]);

	if (!line || setup === "legacy") return children;
	if (setup?.space && !setup.upgraded && membership !== null) {
		const current = setup.space;
		if (leaving !== current.id) return <JoinSpace.Provider value={() => setLeaving(current.id)}>{children}</JoinSpace.Provider>;
		const join = async () => {
			setBusy(true);
			++request.current;
			try {
				await line.command("spaces.leave", { id: current.id });
				setSetup({ space: null, upgraded: false });
				showOnce.current = true;
				setStep("invite");
				setProblem(undefined);
				setLeaving(undefined);
				refreshSpaces();
			} catch (error) {
				setProblem(message(error));
			} finally { setBusy(false); }
		};
		return <div className="welcome"><div className="wz-stage">
			<h1 className="wz-title">Leave {current.name} to join another Space?</h1>
			<p className="wz-lead">This computer keeps its chats and teammates, disconnects from {current.name} and becomes visible on this network for two minutes.</p>
			<div className="wz-nav">
				<button type="button" className="set-key" disabled={busy} onClick={() => { setLeaving(undefined); setProblem(undefined); }}>Cancel</button>
				<button type="button" className="control wz-cta" disabled={busy} onClick={() => void join()}>Leave and join</button>
			</div>
			{problem && <Refusal message={problem} />}
		</div></div>;
	}
	const go = (next: Step) => { setProblem(undefined); setStep(next); };
	const submit = async (params: { name: string } | { ack: string } | { deskId: string; id: string; key: string }) => {
		setBusy(true);
		++request.current;
		setProblem(undefined);
		try {
			if ("deskId" in params) {
				await linkDesk(params.deskId, params.key, { local: null, peer: params.id });
				setStep("waiting");
			} else setSetup(await line.command("spaces.setup", params));
			refreshSpaces();
		} catch (error) {
			setProblem(message(error));
		} finally {
			setBusy(false);
		}
	};

	const ready = peer && !peer.ungrouped && !peer.unverified && typeof step === "object" && step.id === peer.id && !!step.key && desks.some((d) => d.id === step.deskId && d.key === step.key);
	const back = <button type="button" disabled={busy} className="set-key" onClick={() => go("choose")}>Back</button>;
	const content = () => {
		if (!setup || (setup.space && !setup.upgraded)) return <p className="wz-lead">Checking this desk’s Space…</p>;
		if (setup.space) {
			const space = setup.space;
			return <>
				<h1 className="wz-title">Your Space is ready</h1>
				<p className="wz-lead">Hotline made a Space called <bdi>{space.name}</bdi> for this desk. Your teammates and conversations are still here.</p>
				<button type="button" className="control wz-cta" disabled={busy} onClick={() => void submit({ ack: space.id })}>Got it</button>
			</>;
		}
		if (step === "start") return (
			<form className="flex flex-col gap-4" onSubmit={(event) => { event.preventDefault(); if (name.trim() && !busy) void submit({ name }); }}>
				<label className="wz-title" htmlFor="space-name">Name your Space</label>
				<input ref={input} className="field" id="space-name" value={name} maxLength={48} disabled={busy} onChange={(event) => setName(event.target.value)} />
				<div className="wz-nav">{back}<button type="submit" disabled={busy || !name.trim()} className="control wz-cta">Continue</button></div>
			</form>
		);
		if (typeof step === "object") return <>
			<h1 className="wz-title">{peer && !peer.ungrouped ? <>Join <bdi>{visibleWords(peer.name)}</bdi>?</> : "Checking the other desk’s Space…"}</h1>
			<p className="wz-lead">This computer joins as a desktop. It gets full access to the other desks, and they to it.</p>
			<p className="wz-lead">{OWNER_NOTICE}</p>
			<div className="wz-nav">{back}{ready && <button type="button" className="control wz-cta" disabled={busy} onClick={() => void submit({ deskId: step.deskId, key: step.key!, id: peer.id })}>Join Space</button>}</div>
		</>;
		if (step === "waiting") return <>
			<h1 className="wz-title">Waiting for the other desk</h1>
			<p className="wz-lead">Once the link is confirmed, this desk will open in its Space.</p>
			{back}
		</>;
		return <>
			<div className="wz-ground" aria-hidden="true" />
			<div className="wz-stage wz-hello">
				<LiveMark width={122} className="mb-8" />
				<h1 className="wz-title">This desk is outside a Space</h1>
				<p className="wz-lead">A Space keeps your desks and teammates together.</p>
				<button type="button" className="control wz-cta wz-key" onClick={() => go("start")}><span>Start a Space</span><span className="wz-key-arrow"><ArrowRightIcon /></span></button>
				<button type="button" className="set-key mt-4" onClick={() => { showOnce.current = false; go("invite"); }}>Join a Space</button>
			</div>
		</>;
	};

	return <div className="flex h-full flex-col">
		<Titlebar bare />
		{platform() === "linux" && <WindowEdges />}
		<div className="flex min-h-0 flex-1 p-2 pt-0">
			{waiting && step === "invite" ? <AddDesk back={{ label: "Space", onBack: () => go("choose") }}
				showOnce={showOnce} onLinked={() => go("waiting")} onOpen={(deskId) => go({ deskId })} /> :
				<div className="welcome">
					{waiting && step === "choose" ? content() : <div className="wz-stage">
						{content()}
						{problem && <Refusal message={problem} />}
					</div>}
				</div>}
		</div>
	</div>;
}
