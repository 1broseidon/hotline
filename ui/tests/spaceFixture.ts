import { spyOn } from "bun:test";

/** Exercise the same authenticated status path as the window. A fixture
 * going offline later keeps this answer only while its endpoint is unchanged. */
export async function inOneSpace() {
	const { allDesks, wireFor } = await import("../src/desks");
	const { refreshSpaces } = await import("../src/spaces");
	const status = { id: "01234567-89ab-4def-8abc-0123456789ab", name: "Personal" };
	const mocks = allDesks().map(({ id }) => spyOn(wireFor(id), "command").mockResolvedValue(status));
	try {
		refreshSpaces();
		await Promise.resolve();
		await Promise.resolve();
	} finally {
		for (const mock of mocks) mock.mockRestore();
	}
}
