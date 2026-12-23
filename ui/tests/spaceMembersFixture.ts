import type { SpaceMemberRecord, SpaceMembersAnswer } from "../src/generated/contract";

/*
 * What `spaces.members` answers on the owner's Mac Studio (0.53.0-beta.4): a
 * Space called DFAM with the Studio itself, Powerhouse (a remote Linux
 * server), Beastie (another desktop, asleep) and Mini (a desktop that needs
 * an update), and one phone. Beastie added Mini, so the Studio did not make
 * every change itself. Plain data, so a test and a page can both read it.
 */

export const DFAM = { id: "0d2f6a51-7c3e-4b1a-9f66-3a1c5e8b7d10", name: "DFAM" };

/** 01:12 on the day the fixture is read, so "today" reads the same whenever a test runs. */
export function todayAt(hours: number, minutes: number, now = Date.now()): number {
	const day = new Date(now);
	day.setHours(hours, minutes, 0, 0);
	return day.getTime();
}

export const KEYS = {
	studio: "Zk3uQ1c9xT0aYb7LmN2pRs5VwXyZ8AbCdEfGhIjKlMn",
	powerhouse: "p0WrH8se4dK2jQ9vB6nM1xZ3cV5bN7mL0kJ8hG6fD4s",
	beastie: "Be4st1eR7tY2uI9oP3aS6dF8gH1jK4lZ7xC0vB5nM2q",
	mini: "m1N1k3yQ8wE5rT2yU9iO6pA3sD0fG7hJ4kL1zX8cV5b",
	phone: "ph0NeK7yL2mN9bV4cX1zA6sD3fG8hJ5kQ0wE7rT2yU4",
};

function record(type: SpaceMemberRecord["type"], signer: string, ts: number, subject: SpaceMemberRecord["subject"]): SpaceMemberRecord {
	return { v: 1, space: DFAM.id, type, subject, signer, seq: 0, ts, ext: {}, sig: "signature" };
}

export function dfamMembers(now = Date.now()): SpaceMembersAnswer {
	const yesterday = todayAt(21, 40, now) - 24 * 60 * 60 * 1000;
	const records = [
		record("desk", "studio", yesterday, { id: "studio", key: KEYS.studio, signKey: "ed-studio", name: "Mac Studio", kind: "desktop" }),
		record("desk", "studio", yesterday + 60_000, { id: "powerhouse", key: KEYS.powerhouse, signKey: "ed-powerhouse", name: "Powerhouse", kind: "server" }),
		record("device", "studio", yesterday + 120_000, { id: "iphone", key: KEYS.phone, name: "George's iPhone", kind: "phone" }),
		record("desk", "studio", yesterday + 180_000, { id: "beastie", key: KEYS.beastie, signKey: "ed-beastie", name: "Beastie", kind: "desktop" }),
		record("desk", "beastie", Math.min(todayAt(1, 12, now), now - 60_000), { id: "mini", key: KEYS.mini, signKey: "ed-mini", name: "Mini", kind: "desktop" }),
	];
	return {
		space: DFAM,
		desks: [
			{ deskId: "studio", name: "Mac Studio", key: KEYS.studio, state: "inSpace", self: true },
			{ deskId: "powerhouse", name: "Powerhouse", key: KEYS.powerhouse, state: "inSpace", self: false },
			{ deskId: "beastie", name: "Beastie", key: KEYS.beastie, state: "offline", self: false },
			{ deskId: "mini", name: "Mini", key: KEYS.mini, state: "needsUpdate", self: false },
		],
		devices: [{ id: "iphone", key: KEYS.phone, name: "George's iPhone", kind: "phone" }],
		log: records.map(({ ts, signer, type, subject }, index) => ({ id: `record-${index}`, ts, signer, type, subject })),
		comms: true,
		records,
	};
}
