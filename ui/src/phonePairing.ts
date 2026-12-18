import { type Desk, LOCAL_DESK, wireFor } from "./desks";
import type { SealedPairing } from "./generated/contract";
import type { Space } from "./spaces";
import type { Wire } from "./wire";

const MAX_PEERS = 24;
const PEER_WAIT_MS = 10_000;

/** A member bridge can issue an invitation too, but the host can check a
 * bundled URL only against an explicit pairing. The phone learns the other
 * desks from the signed list, even when they are offline during the scan. */
export function phonePlan(space: Space, desks: Desk[], connected: Desk[]) {
	const others = desks.filter((desk) => desk.kind === "remote" && desk.paired && space.deskIds.includes(desk.id));
	const peers = others.filter((desk) => connected.includes(desk) && wireFor(desk.id).can("spacePhone")).slice(0, MAX_PEERS);
	return { id: space.id, peers, skipped: others.filter((desk) => !peers.includes(desk)).map((desk) => desk.name) };
}

type Plan = ReturnType<typeof phonePlan>;
export type PhoneCode = { code: SealedPairing; plan: Plan | undefined };

export function cancelPairing(line: Wire, id: string) {
	return line.command("remote.pairing", { id, cancel: true }).catch(() => {});
}

/** A silent peer must not run down the other invitations while the page waits. */
async function requestPeer(line: Wire, id: string, deskId: string) {
	const request = line.command("spaces.pair_phone", { id, deskId, members: [] });
	let timer: ReturnType<typeof setTimeout> | undefined;
	const timeout = new Promise<null>((resolve) => {
		timer = setTimeout(() => resolve(null), PEER_WAIT_MS);
	});
	try {
		const invitation = await Promise.race([request, timeout]);
		if (!invitation) void request.then((late) => { if (late?.id) void cancelPairing(line, late.id); }, () => {});
		return invitation;
	} finally { clearTimeout(timer); }
}

/** Keep cancellation on the issuing sockets even across a desk switch. A page
 * can close while some peers or the host are still preparing their answers. */
export function startPhone(host: Wire, plan: Plan | undefined) {
	const peers: { line: Wire; id: string }[] = [];
	let root: SealedPairing | undefined;
	let cancelled = false;
	let claimed = false;

	async function poll() {
		if (!root) return false;
		const result = await host.command("remote.pairing", { id: root.id, cancel: false });
		if (result && "pairedAt" in result) claimed = true;
		return claimed;
	}

	async function cancel() {
		if (cancelled || claimed) return;
		cancelled = true;
		// Closing a Space code atomically reports a scan that beat cancellation,
		// including one that arrived between the last poll and leaving Settings.
		if (root) {
			const result = await cancelPairing(host, root.id);
			if (claimed || (result && "pairedAt" in result)) return;
		}
		for (const peer of peers) void cancelPairing(peer.line, peer.id);
	}

	async function issue(): Promise<PhoneCode | null> {
		let actual = plan;
		if (plan) {
			const id = plan.id;
			const replies = await Promise.all(plan.peers.map(async (desk) => {
				try {
					const line = wireFor(desk.id);
					const invitation = await requestPeer(line, id, desk.id);
					if (!invitation) return null;
					if (cancelled || !invitation.url) {
						void cancelPairing(line, invitation.id);
						return null;
					}
					peers.push({ line, id: invitation.id });
					return { deskId: desk.id, url: invitation.url };
				} catch { return null; }
			}));
			if (cancelled) return null;
			const members = replies.filter((reply) => reply !== null);
			const included = plan.peers.filter((_, index) => replies[index]);
			const failed = plan.peers.filter((_, index) => !replies[index]);
			actual = { id, peers: included, skipped: [...plan.skipped, ...failed.map((desk) => desk.name)] };
			root = await host.command("spaces.pair_phone", { id, deskId: LOCAL_DESK, members });
		} else {
			const next = await host.command("remote.pairing", { kind: "phone", cancel: false });
			if (!next || !("qrSvg" in next)) throw new Error("No pairing invitation returned");
			root = next;
		}
		if (cancelled) {
			void cancelPairing(host, root.id);
			return null;
		}
		return { code: root, plan: actual };
	}

	return { issue, poll, cancel };
}
