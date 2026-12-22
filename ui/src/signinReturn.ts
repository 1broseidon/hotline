import { invoke } from "@tauri-apps/api/core";

/**
 * The sign-in return, for a desk on another computer (task-612).
 *
 * A desk on a server, or an agent on it, asks the provider to send the
 * browser back to its own loopback, which on this computer is nothing. Just
 * before the browser opens, the app starts listening there for that one
 * return (crates/hotline-app/src/signin_return.rs); what it catches goes to
 * the desk through the command the paste prompt uses (`mcp.auth_callback`,
 * `backend.auth.return`), and the desk checks it the same way. When the port
 * is in use on this computer, or anything else stops it, the paste prompt is
 * the way, as before. Nothing here keeps or shows the address it is handed.
 */

/** `ready`: listening, open the browser. `taken`: the port is in use here. */
type Began = "ready" | "taken";

type Outcome = { outcome: "caught"; callbackUrl: string } | { outcome: "timeout" } | { outcome: "closed" };

/**
 * Starts catching a sign-in's return; null when the app would not, so the
 * paste prompt stands. `whose`: the desk's own, for an MCP server, and where
 * it says it returns; or an agent's, whose login the app must know.
 */
export async function beginReturn(deskId: string, loginId: string, authorizationUrl: string, whose: { redirectUri: string } | { backendId: string }): Promise<Began | null> {
	try {
		return await invoke<Began>("signin_return_begin", { deskId, loginId, authorizationUrl, whose });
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
