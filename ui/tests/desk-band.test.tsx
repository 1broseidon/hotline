import { expect, test } from "bun:test";
import { installDom } from "./dom";

test("the unreachable line stands on the message box, and over the pane only when no message box shows it", async () => {
	const { teardown } = installDom();
	const { act } = await import("react");
	const { createRoot } = await import("react-dom/client");
	const { DeskBand, useBandHere } = await import("../src/components/DeskBand");
	const { replaceDesks, setActiveDesk, LOCAL_DESK } = await import("../src/desks");
	const desk = (id: string, kind: "local" | "remote", state?: "open" | "unreachable") => ({
		id,
		name: id,
		kind,
		origin: "http://127.0.0.1:1",
		token: `token-${id}`,
		...(state === undefined ? {} : { state }),
	});
	replaceDesks([desk(LOCAL_DESK, "local"), desk("lab", "remote", "unreachable"), desk("den", "remote", "open")]);
	setActiveDesk("lab");

	function Box({ here }: { here: boolean }) {
		useBandHere(here);
		return here ? <DeskBand place="composer" /> : null;
	}
	const container = document.createElement("div");
	document.body.append(container);
	const root = createRoot(container);
	const places = () => [...container.querySelectorAll(".desk-band")].map((one) => one.getAttribute("data-place"));
	const show = async (box: boolean | null) => {
		await act(async () => {
			root.render(
				<>
					<DeskBand place="pane" />
					{box !== null && <Box here={box} />}
				</>,
			);
		});
	};
	try {
		// No message box on screen (Settings): the line is over the pane.
		await show(null);
		expect(places()).toEqual(["pane"]);
		expect(container.textContent).toContain("Can't reach lab. Hotline keeps trying");
		// A message box takes it, once.
		await show(true);
		expect(places()).toEqual(["composer"]);
		// A card is on the box's top edge: the line goes back over the pane.
		await show(false);
		expect(places()).toEqual(["pane"]);
		// A desk that is there, and this computer, say nothing.
		await act(async () => setActiveDesk("den"));
		expect(places()).toEqual([]);
		await act(async () => setActiveDesk(LOCAL_DESK));
		expect(places()).toEqual([]);
	} finally {
		await act(async () => root.unmount());
		teardown();
	}
});
