import type { Provider } from "../generated/contract";
import { CheckIcon, ChevronRightIcon } from "../icons";
import { Mark, providerMark } from "../ui/Mark";
import { connectionMethod, jobsOf } from "./ConnectProvider";

/**
 * The plans most people already pay for and sign in to, by the name the
 * desk lists them under, in the order Hotline Agent's card and sheet offer
 * them, with the line each one's row says. Every other service is
 * connected with a key, from one list.
 */
const SIGN_INS: readonly { name: string; line: string }[] = [
	{ name: "ChatGPT", line: "Your ChatGPT plan" },
	{ name: "xAI", line: "SuperGrok or X Premium+" },
	{ name: "GitHub Copilot", line: "Your Copilot plan" },
	{ name: "OpenRouter", line: "Your OpenRouter account" },
];

/** The services Hotline Agent signs in to, in that order: the card's pills, the sheet's rows. */
export function signInServices(providers: Provider[]): Provider[] {
	return SIGN_INS.flatMap((one) => providers.find((provider) => provider.name === one.name) ?? []);
}

/** What a sign-in's row says under its name: the plan or account it uses. */
export function signInLine(provider: Provider): string {
	return SIGN_INS.find((one) => one.name === provider.name)?.line ?? "";
}

/** Every other service the desk lists: the ones behind the card's "API key". */
export function keyServices(providers: Provider[]): Provider[] {
	const signIns = signInServices(providers);
	return providers.filter((provider) => !signIns.includes(provider));
}

/**
 * Choosing a service to connect Hotline Agent with by a key, in the setup
 * wizard: the services past the sign-ins as the Agent page's rows (a mark,
 * the name over how it connects, a chevron). One already connected says so
 * on its row, ticked, and cannot be pressed. Settings › Providers lists every
 * service by name instead.
 */
export function KeyPicker({
	providers,
	connected,
	disabled = false,
	onPick,
}: {
	providers: Provider[];
	/** Names of the services already connected. */
	connected: readonly string[];
	disabled?: boolean;
	onPick(provider: Provider): void;
}) {
	return (
		<div className="wz-rows wz-keys">
			{keyServices(providers).map((provider) => {
				const done = connected.includes(provider.name);
				const line = done ? "Connected" : keyLine(provider);
				return (
					<button key={provider.id} type="button" className="menu-row agent-row" data-ready="" disabled={disabled || done} onClick={() => onPick(provider)}>
						<span className="menu-row-icon">
							<ServiceMark name={provider.name} />
						</span>
						<span className="menu-row-words">
							<span className="menu-row-title">{provider.name}</span>
							{line !== null && <span className="menu-row-under">{line}</span>}
						</span>
						{done ? (
							<span className="agent-check">
								<CheckIcon />
							</span>
						) : (
							<ChevronRightIcon className="wz-chevron" />
						)}
					</button>
				);
			})}
		</div>
	);
}

/**
 * What a key service's row says under its name: what it does past chat
 * ("Chat · Images · Voice"), since every one chats; nothing when chat is
 * all. A desk too old to say what it does gets how it connects.
 */
function keyLine(provider: Provider): string | null {
	const jobs = jobsOf(provider);
	if (jobs === undefined) return provider.credentialKinds.map(connectionMethod).join(" or ");
	return provider.does?.some((job) => job !== "chat") === true ? jobs : null;
}

/** A service's mark, in a 16 box, as the Agent page draws an agent's: its initial when it has none. */
export function ServiceMark({ name }: { name: string }) {
	const mark = providerMark(name);
	// One with no mark of its own wears its initial, as an agent with none does, so the list keeps one edge.
	if (mark === null)
		return (
			<span className="agent-mark wz-initial" aria-hidden="true">
				{name.charAt(0).toUpperCase()}
			</span>
		);
	return (
		<span className="agent-mark">
			<Mark id={mark} size={16} />
		</span>
	);
}
