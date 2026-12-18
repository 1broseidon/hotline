import { LOCAL_DESK } from "./desks";
import type { SealedPairing } from "./generated/contract";
import type { Wire } from "./wire";

export type PhoneCode = { code: SealedPairing; spaceId: string | undefined };

export function cancelPairing(line: Wire, id: string) {
	return line.command("remote.pairing", { id, cancel: true }).catch(() => {});
}

/** Issue a single-desk or Space phone pairing code on the local host.
 * Member desks are learned from the signed member list after enrollment. */
export function startPhone(host: Wire, spaceId: string | undefined) {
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
		if (root) {
			const result = await cancelPairing(host, root.id);
			if (claimed || (result && "pairedAt" in result)) return;
		}
	}

	async function issue(): Promise<PhoneCode | null> {
		if (spaceId) {
			root = await host.command("spaces.pair_phone", { id: spaceId, deskId: LOCAL_DESK, members: [] });
		} else {
			const next = await host.command("remote.pairing", { kind: "phone", cancel: false });
			if (!next || !("qrSvg" in next)) throw new Error("No pairing invitation returned");
			root = next;
		}
		if (cancelled) {
			void cancelPairing(host, root.id);
			return null;
		}
		return { code: root, spaceId };
	}

	return { issue, poll, cancel };
}
