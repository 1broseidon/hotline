import type { Terminal } from "@xterm/xterm";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { atTheDesk, isCodePage, linkHost, osc8Link, returnsHere, signInTerminal, wholeLink } from "../agents";
import { activeDeskId, useActiveDesk, wireFor } from "../desks";
import { CloseIcon } from "../icons";
import { openLink, writeClipboard } from "../native";
import { beginReturn, cancelReturn, waitForReturn } from "../signinReturn";
import { Refusal } from "../ui/Refusal";
import { type Wire, wire } from "../wire";
import { monoCell, monoFace, openPrivateTerminal } from "./AgentSignIn";

/*
 * Signing an agent in with no teammate on it (`backend.auth.*`), wherever
 * its row stands: the switcher, the new teammate's form, the welcome and
 * Settings' Agents page.
 *
 * On a desk on another computer an agent with a login by code shows it here,
 * to type on the provider's page in any browser. Another's still opens this one's
 * browser: the desk hands over the address the login asked a browser to
 * open (`open`), the app listens here for the return it names, and what it
 * catches goes back to the desk, which gives it to the login. When the app
 * cannot listen, the person pastes the address the browser ended on.
 */

/** A key on its own under the page's state line, flush left, or the quiet key at a row's right. */
export function placeKey(stand: boolean, key: ReactNode) {
	return stand ? <div className="agent-need-key">{key}</div> : key;
}

/**
 * Where an agent stands, in words: the line under its name on a row, or
 * the page's state line under the agent looked at (`stand`). A line that
 * says what went wrong is in the danger tone, the desk's words its tooltip.
 */
export function Line({ stand, text, tone, said, status = false }: { stand: boolean; text: string; tone?: "moving" | "danger" | undefined; said?: string | undefined; status?: boolean }) {
	const role = status ? "status" : undefined;
	if (stand)
		return (
			<p className="state-line" data-tone={tone} title={said} role={role}>
				{text}
			</p>
		);
	return (
		<span className="menu-row-under" data-tone={tone} title={said} role={role}>
			{tone === "danger" && <CloseIcon />}
			{tone === "danger" ? <span>{text}</span> : text}
		</span>
	);
}

/** The sheet's terminal, and the login's PTY: as measured when Sign in was pressed. */
type TerminalSize = { cols: number; rows: number; fontFamily: string };

type Method = "agent" | "terminal" | "api-key";

/** Where the browser this window opened stands: `opened`, its return on its way or none to come; `paste`, its return is pasted; or the code to type on a page the person opens. */
type Browser = "opened" | "paste" | { code: string; page: string };

type SignInFlow =
	| { k: "idle" }
	| { k: "starting" }
	| { k: "running"; id: string; method?: Method | undefined; size: TerminalSize; /** On a desk on another computer. */ away: boolean; terminalSince?: number | undefined; browser?: Browser | undefined; /** Its terminal is over; the desk is checking the agent opens. */ confirming?: boolean | undefined }
	| { k: "landed"; withKey: boolean }
	| { k: "failed"; said: string };

/** How long a terminal login on another computer has to ask for a browser before its terminal is shown: nearly every one does, and then there is nothing to do in it. */
const BROWSER_WAIT = 6_000;

/**
 * Signs an agent in from its row, with no teammate moved onto it. Its
 * terminal output, when its login is a terminal one, goes to `toTerminal`
 * and nowhere else. Leaving the row (the page or the pane closing) cancels a
 * sign-in still under way, on the desk it was started on.
 */
function useRowSignIn(backendId: string, onLanded: (withKey: boolean) => void, toTerminal: (output: string) => void) {
	const [flow, setFlow] = useState<SignInFlow>({ k: "idle" });
	const away = useActiveDesk()?.kind === "remote";
	const live = useRef<{ id: string | null; desk: Pick<Wire, "command">; deskId: string | null; timer?: ReturnType<typeof setTimeout>; gone: boolean; withoutCode: boolean }>({ id: null, desk: wire, deskId: null, gone: false, withoutCode: false });
	const told = useRef({ onLanded, toTerminal });
	told.current = { onLanded, toTerminal };
	const mine = (id: string) => !live.current.gone && live.current.id === id;
	const end = () => {
		const { id, desk } = live.current;
		clearTimeout(live.current.timer);
		live.current.id = null;
		if (id === null) return;
		cancelReturn(id);
		void desk.command("backend.auth.cancel", { backendId, id }).catch(() => {});
	};
	const leave = useRef(end);
	leave.current = end;
	// biome-ignore lint/correctness/useExhaustiveDependencies: another agent's row is another sign-in.
	useEffect(() => {
		const state = live.current;
		// Here again: React mounts twice in development, and the first
		// leaving must not end every sign-in pressed after it.
		state.gone = false;
		return () => {
			state.gone = true;
			leave.current();
		};
	}, [backendId]);
	const failed = (said: string) => {
		end();
		if (!live.current.gone) setFlow({ k: "failed", said });
	};
	const browser = (id: string, now: Browser) => {
		if (mine(id)) setFlow((was) => (was.k === "running" && was.id === id ? { ...was, browser: now } : was));
	};
	/** Hands the desk the address the browser came back to. */
	const giveBack = async (id: string, callbackUrl: string) => {
		await live.current.desk.command("backend.auth.return", { backendId, id, callbackUrl });
		browser(id, "opened");
	};
	/** Opens the login's page here, this computer listening for its return first. */
	const open = async (id: string, url: string, code?: string) => {
		// The desk's word, so checked here as every address of a desk's is.
		if (!url.startsWith("https://")) return failed("The sign-in page is not a secure address.");
		if (code !== undefined) {
			if (isCodePage(backendId, url)) browser(id, { code, page: url });
			else if (live.current.withoutCode) failed("That is not this agent's sign-in page.");
			else start(true);
			return;
		}
		const { deskId } = live.current;
		const back = returnsHere(url);
		const began = back && deskId !== null ? await beginReturn(deskId, id, url, { backendId }) : null;
		if (!mine(id)) {
			cancelReturn(id);
			return;
		}
		browser(id, back && began !== "ready" ? "paste" : "opened");
		try {
			await openLink(url);
			if (began !== "ready") return;
			const callbackUrl = await waitForReturn(id);
			if (!mine(id)) return;
			if (callbackUrl === null) browser(id, "paste");
			else await giveBack(id, callbackUrl);
		} catch (error) {
			if (mine(id)) failed(error instanceof Error ? error.message : String(error));
		}
	};
	const poll = (id: string) => {
		if (!mine(id)) return;
		live.current.desk.command("backend.auth.poll", { backendId, id }).then(
			(status) => {
				if (!mine(id)) return;
				if (status.output) told.current.toTerminal(status.output);
				if (status.state === "succeeded") {
					live.current.id = null;
					cancelReturn(id);
					const withKey = status.method === "api-key";
					setFlow({ k: "landed", withKey });
					told.current.onLanded(withKey);
				} else if (status.state === "failed") {
					failed(status.error ?? "Sign-in did not finish.");
				} else {
					const { method, confirming } = status;
					setFlow((was) => (was.k === "running" ? { ...was, method, confirming, terminalSince: method === "terminal" ? (was.terminalSince ?? Date.now()) : undefined } : was));
					if (status.open !== undefined) void open(id, status.open, status.code);
					live.current.timer = setTimeout(() => poll(id), 200);
				}
			},
			(error: Error) => failed(error.message),
		);
	};
	const start = (withoutCode = false) => {
		end();
		setFlow({ k: "starting" });
		// The size the sheet will show a terminal login at, which the desk gives its PTY.
		const fontFamily = monoFace();
		const size = { ...signInTerminal(window.innerWidth || 1280, monoCell(fontFamily)), fontFamily };
		const deskId = activeDeskId();
		const desk = deskId === null ? wire : wireFor(deskId);
		live.current.desk = desk;
		live.current.deskId = deskId;
		live.current.withoutCode = withoutCode;
		desk.command("backend.auth.start", { backendId, cols: size.cols, rows: size.rows, ...(withoutCode ? { withoutCode } : {}) }).then(
			({ id }) => {
				if (live.current.gone) {
					void desk.command("backend.auth.cancel", { backendId, id }).catch(() => {});
					return;
				}
				live.current.id = id;
				setFlow({ k: "running", id, size, away });
				poll(id);
			},
			(error: Error) => failed(error.message),
		);
	};
	const cancel = () => {
		end();
		setFlow({ k: "idle" });
	};
	const input = (text: string) => {
		const { id, desk } = live.current;
		// A key pressed as the login ends is refused, and that is no failure: how it ended is the poll's to say.
		if (id !== null) void desk.command("backend.auth.input", { backendId, id, input: text }).catch(() => {});
	};
	return { flow, start, cancel, input, giveBack };
}

/** What a sign-in says where its row stands, and the danger tone when it went wrong; `said`, the desk's own words. */
type Said = { text: string; tone?: "moving" | "danger"; said?: string };

/**
 * An agent's sign-in, for a row to draw: `line` where it has got (null
 * before it is pressed, when the row says how the agent stands), `key` what
 * can be pressed (null when nothing can), and `sheet` over the window while
 * one is needed.
 */
export function useAgentSignIn({ backendId, name, onLanded }: { backendId: string; name: string; onLanded(withKey: boolean): void }): {
	line: Said | null;
	key: { text: string; label?: string; press(): void } | null;
	sheet: ReactNode;
} {
	const terminal = useRef<{ term: Terminal | null; held: string[] }>({ term: null, held: [] });
	const toTerminal = (output: string) => {
		const { term } = terminal.current;
		if (term === null) terminal.current.held.push(output);
		else term.write(output);
	};
	const { flow, start, cancel, input, giveBack } = useRowSignIn(backendId, onLanded, toTerminal);
	const signIn = { press: () => { terminal.current.held = []; start(); } };
	const stop = { text: "Cancel", label: `Cancel signing in to ${name}`, press: cancel };
	switch (flow.k) {
		case "idle":
			return { line: null, key: { text: "Sign in", ...signIn }, sheet: null };
		case "starting":
			return { line: { text: "Signing in", tone: "moving" }, key: stop, sheet: null };
		case "landed":
			return { line: { text: flow.withKey ? "Signed in with API key" : "Signed in", tone: "moving" }, key: null, sheet: null };
		case "failed": {
			const desk = atTheDesk(flow.said);
			if (desk !== null) return { line: { text: desk }, key: null, sheet: null };
			return { line: { text: "Sign-in didn't finish", tone: "danger", said: flow.said }, key: { text: "Try again", ...signIn }, sheet: null };
		}
		case "running": {
			const { browser, terminalSince = Number.POSITIVE_INFINITY } = flow;
			if (flow.confirming) return { line: { text: "Finishing sign-in", tone: "moving" }, key: stop, sheet: null };
			if (browser === "paste")
				return {
					line: { text: "Finish in your browser", tone: "moving" },
					key: stop,
					sheet: <ReturnSheet name={name} onAddress={(address) => giveBack(flow.id, address)} onClose={cancel} />,
				};
			if (typeof browser === "object")
				return {
					line: { text: "Finish in your browser", tone: "moving" },
					key: stop,
					sheet: <CodeSheet name={name} {...browser} onOtherWay={() => start(true)} onClose={cancel} />,
				};
			if (browser !== undefined || flow.method === "agent") return { line: { text: "Finish in your browser", tone: "moving" }, key: stop, sheet: null };
			if (flow.method === "terminal" && (!flow.away || Date.now() - terminalSince >= BROWSER_WAIT))
				return {
					line: { text: "Finish in the terminal", tone: "moving" },
					key: stop,
					sheet: <TerminalSheet name={name} size={flow.size} terminal={terminal} onInput={input} onClose={cancel} />,
				};
			return { line: { text: "Signing in", tone: "moving" }, key: stop, sheet: null };
		}
	}
}

/**
 * An agent that wants a sign-in, on its row or looked at on the page
 * (`stand`): Sign in runs the agent's own login right here, the line saying
 * where it has got, Cancel ending it. Signed in, it says so where it
 * stands, its models a press away once the desk's list says so; the
 * teammate stays on the agent it is on.
 */
export function SignInRow({
	stand = false,
	backendId,
	name,
	mark,
	title,
	idle,
	onLanded,
}: {
	stand?: boolean;
	backendId: string;
	name: string;
	mark?: ReactNode;
	title?: ReactNode;
	idle: ReactNode;
	onLanded(withKey: boolean): void;
}) {
	const { line, key, sheet } = useAgentSignIn({ backendId, name, onLanded });
	const under = line === null ? idle : <Line stand={stand} text={line.text} tone={line.tone} said={line.said} status={line.tone !== "danger"} />;
	const button = key !== null && (
		<button type="button" className={stand ? "set-key agent-key" : "set-key"} onClick={key.press} aria-label={key.label}>
			{key.text}
		</button>
	);
	if (stand)
		return (
			<>
				{under}
				{button && placeKey(true, button)}
				{sheet}
			</>
		);
	return (
		<>
			<div className="menu-row agent-row" data-plain="">
				{mark}
				<span className="menu-row-words">
					{title}
					{under}
				</span>
				{button}
			</div>
			{sheet}
		</>
	);
}

/** A sign-in's sheet over the window, titled with the agent. Closing it is Cancel: the close key, or Escape. */
function Sheet({ name, onClose, children }: { name: string; onClose(): void; children: ReactNode }) {
	return createPortal(
		<div className="signin-sheet-scrim">
			<div
				className="signin-sheet"
				role="dialog"
				aria-modal="true"
				aria-label={`Sign in to ${name}`}
				onKeyDown={(event) => {
					if (event.key !== "Escape") return;
					event.stopPropagation();
					onClose();
				}}
			>
				<div className="signin-sheet-head">
					<h2 className="signin-sheet-title">Sign in to {name}</h2>
					<button type="button" className="control btn-icon" title="Close" aria-label="Close" onClick={onClose}>
						<CloseIcon />
					</button>
				</div>
				{children}
			</div>
		</div>,
		document.body,
	);
}

/**
 * A sign-in by a code, typed on the provider's page in any browser. Opening
 * the page copies it. An account that takes no codes signs in the other way.
 */
function CodeSheet({ name, code, page, onOtherWay, onClose }: { name: string; code: string; page: string; onOtherWay(): void; onClose(): void }) {
	const open = async () => {
		await writeClipboard(code).catch(() => {});
		await openLink(page).catch(() => {});
	};
	return (
		<Sheet name={name} onClose={onClose}>
			<p className="label">Enter this code on the sign-in page.</p>
			<p className="signin-sheet-code selectable">{code}</p>
			<div className="signin-sheet-foot">
				<button type="button" className="control btn" onClick={onOtherWay}>
					Sign in without a code
				</button>
				<button type="button" className="control btn-primary" onClick={() => void open()}>
					Copy code and open page
				</button>
			</div>
		</Sheet>
	);
}

/**
 * Finishes a sign-in from the address the browser ended on, when this
 * computer could not listen for it: the page fails to load, and its address
 * holds what the login on the other computer waits for. It is handed to the
 * desk once and never kept or shown again.
 */
function ReturnSheet({ name, onAddress, onClose }: { name: string; onAddress(address: string): Promise<void>; onClose(): void }) {
	const [address, setAddress] = useState("");
	const [busy, setBusy] = useState(false);
	const [refused, setRefused] = useState<string | null>(null);
	const finish = async () => {
		setBusy(true);
		setRefused(null);
		try {
			await onAddress(address.trim());
		} catch (error) {
			setRefused(error instanceof Error ? error.message : String(error));
			setBusy(false);
		}
	};
	return (
		<Sheet name={name} onClose={onClose}>
			<form
				className="signin-sheet-return"
				onSubmit={(event) => {
					event.preventDefault();
					void finish();
				}}
			>
				<label className="label" htmlFor="agent-return">
					Approve in your browser, then paste the address it ends on, even if that page doesn't load.
				</label>
				<input id="agent-return" className="field w-full font-mono text-sm" placeholder="http://localhost:…" value={address} spellCheck={false} autoComplete="off" onChange={(event) => setAddress(event.target.value)} />
				{refused !== null && <Refusal message="Sign-in not finished" detail={refused} />}
				<div className="signin-sheet-foot signin-sheet-end">
					<button type="submit" className="control btn-primary" disabled={busy || address.trim() === ""}>
						Finish sign-in
					</button>
				</div>
			</form>
		</Sheet>
	);
}

/**
 * A terminal login, in a sheet over the window: the pane is too narrow for
 * one. Titled with the agent, its terminal sized when Sign in was pressed
 * (the login's PTY is the same size), output held before it opened written
 * first. Closing it is Cancel, as leaving every sign-in here is (the card's
 * terminal, a provider's login): the close key, or Escape outside the
 * terminal. A press beside it does not close it, since coming back from the
 * browser with a click must not end the login.
 */
function TerminalSheet({ name, size, terminal, onInput, onClose }: { name: string; size: TerminalSize; terminal: { current: { term: Terminal | null; held: string[] } }; onInput(input: string): void; onClose(): void }) {
	const host = useRef<HTMLDivElement>(null);
	const typed = useRef(onInput);
	typed.current = onInput;
	// The sign-in address, once the terminal shows one whole (agents.ts
	// `wholeLink`), or names one as a link of its own (OSC 8).
	const [link, setLink] = useState<string | null>(null);
	useEffect(() => {
		let gone = false;
		let opened: Terminal | null = null;
		if (host.current !== null)
			void openPrivateTerminal(host.current, (input) => typed.current(input), size).then(
				(term) => {
					if (gone) {
						term.dispose();
						return;
					}
					opened = term;
					let named: string | null = null;
					term.parser.registerOscHandler(8, (data) => {
						named = osc8Link(data) ?? named;
						return false;
					});
					term.onWriteParsed(() => {
						const buffer = term.buffer.active;
						const rows = [];
						for (let at = 0; at < buffer.length; at++) {
							const row = buffer.getLine(at);
							if (row !== undefined) rows.push({ text: row.translateToString(true), wrapped: row.isWrapped });
						}
						setLink(named ?? wholeLink(rows, term.cols));
					});
					for (const output of terminal.current.held.splice(0)) term.write(output);
					terminal.current.term = term;
					term.focus();
				},
				() => {},
			);
		return () => {
			gone = true;
			terminal.current.term = null;
			opened?.dispose();
		};
	}, [terminal, size]);
	return (
		<Sheet name={name} onClose={onClose}>
			<div className="signin-sheet-well">
				{/* biome-ignore lint/a11y/noStaticElementInteractions: the terminal inside takes the keys; this only keeps the window's shortcuts from firing as they pass. */}
				<div ref={host} data-private-terminal onKeyDown={(event) => event.stopPropagation()} />
			</div>
			<div className="signin-sheet-foot">
				<p className="signin-sheet-note">Stays out of the conversation</p>
				{link !== null && (
					<button type="button" className="set-key signin-sheet-open" title={link} onClick={() => void openLink(link).catch(() => {})}>
						<span>Open {linkHost(link)}</span>
					</button>
				)}
			</div>
		</Sheet>
	);
}
