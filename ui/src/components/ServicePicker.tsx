import { useState } from "react";
import type { Provider } from "../generated/contract";
import { CheckIcon, ChevronDownIcon, ChevronRightIcon, KeyIcon } from "../icons";
import { Mark, providerMark } from "../ui/Mark";
import { connectionMethod, jobsOf } from "./ConnectProvider";

/**
 * The plans most people already pay for and sign in to, by the name the
 * desk lists them under, with the line their row says. Each is a row with
 * Sign in; every other service waits behind "Use an API key".
 */
const SIGN_INS: { name: string; line: string }[] = [
	{ name: "ChatGPT", line: "Your ChatGPT plan" },
	{ name: "xAI", line: "SuperGrok or X Premium+" },
	{ name: "GitHub Copilot", line: "Your Copilot plan" },
	{ name: "OpenRouter", line: "Your OpenRouter account" },
];

/** The services whose row says "Sign in", in that order: the ones Hotline Agent's step names first. */
export function signInServices(providers: Provider[]): Provider[] {
	return SIGN_INS.flatMap((one) => providers.find((provider) => provider.name === one.name) ?? []);
}

/**
 * Choosing a service to connect Hotline Agent with, in the setup wizard:
 * the sign-ins as the Agent page's rows (a mark, the name over one quiet
 * line, Sign in at the right), then the rest of the desk's list folded
 * behind one row. A service already connected says so on its row, ticked,
 * with no key. Settings › Providers lists every service by name instead.
 */
export function ServicePicker({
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
	const [more, setMore] = useState(false);
	const signIns = signInServices(providers);
	const rest = providers.filter((provider) => !signIns.includes(provider));
	return (
		<div className="wz-rows">
			{signIns.map((provider) => {
				const done = connected.includes(provider.name);
				return (
					<div key={provider.id} className="menu-row agent-row" data-ready="">
						<ServiceMark name={provider.name} />
						<span className="menu-row-words">
							<span className="menu-row-title">{provider.name}</span>
							<span className="menu-row-under">{done ? "Connected" : (SIGN_INS.find((one) => one.name === provider.name)?.line ?? "")}</span>
						</span>
						{done ? (
							<span className="agent-check" role="img" aria-label="Connected">
								<CheckIcon />
							</span>
						) : (
							<button type="button" className="set-key" disabled={disabled} aria-label={`Sign in to ${provider.name}`} onClick={() => onPick(provider)}>
								Sign in
							</button>
						)}
					</div>
				);
			})}
			{rest.length > 0 && (
				<>
					<hr className="menu-rule" />
					<button type="button" className="menu-row" data-quiet="" aria-expanded={more} onClick={() => setMore((was) => !was)}>
						<span className="menu-row-icon">
							<KeyIcon />
						</span>
						<span className="menu-row-words">
							<span className="menu-row-title">Use an API key</span>
						</span>
						{more ? <ChevronDownIcon className="wz-chevron" /> : <ChevronRightIcon className="wz-chevron" />}
					</button>
					{more &&
						rest.map((provider) => {
							const done = connected.includes(provider.name);
							return (
								<button key={provider.id} type="button" className="menu-row agent-row" data-ready="" disabled={disabled || done} onClick={() => onPick(provider)}>
									<ServiceMark name={provider.name} />
									<span className="menu-row-words">
										<span className="menu-row-title">{provider.name}</span>
										<span className="menu-row-under">{done ? "Connected" : (jobsOf(provider) ?? provider.credentialKinds.map(connectionMethod).join(" or "))}</span>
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
				</>
			)}
		</div>
	);
}

function ServiceMark({ name }: { name: string }) {
	return (
		<span className="menu-row-icon">
			<span className="agent-mark">
				<Mark id={providerMark(name)} size={16} />
			</span>
		</span>
	);
}
