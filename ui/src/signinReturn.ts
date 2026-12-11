import { invoke } from "@tauri-apps/api/core";

/**
 * The sign-in return, for a desk on another computer (task-612).
 *
 * A desk on a server asks the provider to send the browser back to its own
 * loopback, which on this computer is nothing. Just before the browser
 * opens, the app starts listening there for that one return
 * (crates/hotline-app/src/signin_return.rs); what it catches goes to the
 * desk through `mcp.auth_callback`, the command the paste prompt uses, and
 * the desk checks it the same way. When the port is in use on this
 * computer, or anything else stops it, the paste prompt is the way, as
 * before. Nothing here keeps or shows the address it is handed.
 */

/** `ready`: listening, open the browser. `taken`: the port is in use here. */
type Began = "ready" | "taken";

type Outcome = { outcome: "caught"; callbackUrl: string } | { outcome: "timeout" } | { outcome: "closed" };

/** Starts catching a sign-in's return; null when the app would not, so the paste prompt stands. */
export async function beginReturn(deskId: string, loginId: string, authorizationUrl: string, redirectUri: string): Promise<Began | null> {
	try {
		return await invoke<Began>("signin_return_begin", { deskId, loginId, authorizationUrl, redirectUri });
	} catch {
		return null;
	}
}

/** The address the app caught, or nothing once it stopped listening. */
export async function waitForReturn(loginId: string): Promise<string | null> {
	try {
		const ended = await invoke<Outcome>("signin_return_wait", { loginId });
		return ended.outcome === "caught" ? ended.callbackUrl : null;
	} catch {
		return null;
	}
}

export function cancelReturn(loginId: string): void {
	invoke("signin_return_cancel", { loginId }).catch(() => {});
}
