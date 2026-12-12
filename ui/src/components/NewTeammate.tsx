import { deskTagName, useLinkNames } from "../deskLinks";
import { useActiveDesk } from "../desks";
import { useSpaceDesks } from "../spaces";
import type { ConfigChoice } from "../generated/contract";
import { Band } from "../ui/Band";
import { Picker } from "../ui/Menu";
import { PaneClose } from "../ui/PaneClose";
import { Scroll } from "../ui/Scroll";
import { TeammateForm } from "./TeammateForm";

/**
 * The plus's pane for a new teammate: which desk it lives on when the window
 * has more than one, and the form the setup wizard's second step uses too
 * (`TeammateForm`), so every teammate is made the same way. Its close is the
 * way out.
 */
export function NewTeammate({
	models,
	onCreated,
	onClose,
	onProviders,
	onDesk,
}: {
	models: ConfigChoice[];
	onCreated(personaId: string): void;
	onClose(): void;
	onProviders?: (() => void) | undefined;
	/** Make it on another desk instead: the pane moves there (BRO-178). */
	onDesk?: ((deskId: string) => void) | undefined;
}) {
	const desks = useSpaceDesks();
	const here = useActiveDesk();
	const names = useLinkNames();
	return (
		<div className="pane">
			<Band>
				<h2 className="pane-title min-w-0 flex-1 truncate pl-1 text-lg font-semibold" data-flush="">
					New teammate
				</h2>
				{/* With more than one desk in the window, which one it lives on is the first thing asked: another
				 * desk goes by the name the rail calls it, a server or a desktop app alike. */}
				{desks.length > 1 && here !== null && onDesk !== undefined && (
					<Picker
						value={here.id}
						choices={desks.map((desk) =>
							desk.kind === "local"
								? { id: desk.id, name: `On ${desk.name}`, group: "On this computer" }
								: { id: desk.id, name: `On ${deskTagName(desk, names)}`, group: "Other desks" },
						)}
						placeholder="Desk"
						label="Desk"
						onChange={(deskId) => {
							if (deskId !== here.id) onDesk(deskId);
						}}
					/>
				)}
				<PaneClose onClose={onClose} />
			</Band>
			<Scroll>
				<TeammateForm models={models} onCreated={onCreated} onProviders={onProviders} />
			</Scroll>
		</div>
	);
}
