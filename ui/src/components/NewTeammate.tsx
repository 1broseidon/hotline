import { useEffect, useState } from "react";
import { useDeskTags } from "./DeskTags";
import { deskTagName, useLinkNames } from "../deskLinks";
import { useActiveDesk, wireFor } from "../desks";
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
	const tags = useDeskTags(desks.map((desk) => [desk.id, desk.origin]));
	const tagged = desks.filter((desk) => tags.values[desk.id]?.teammates);
	const [noAgent, setNoAgent] = useState<string[]>([]);
	const ids = JSON.stringify(tagged.map((d) => d.id));
	useEffect(() => {
		let current = true;
		setNoAgent([]);
		for (const id of JSON.parse(ids) as string[]) {
			void wireFor(id).command("backends.list", {}).then((agents) => {
				if (current && !agents.some((a) => !a.unavailable)) setNoAgent((list) => [...list, id]);
			}).catch(() => {});
		}
		return () => { current = false; };
	}, [ids]);
	const canCreate = here && (tags.values[here.id]?.teammates ?? !wireFor(here.id).can("deskTags"));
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
						value={canCreate ? here.id : ""}
						choices={tagged.map((desk) => ({
							id: desk.id, name: desk.kind === "local" ? desk.name : deskTagName(desk, names),
							...(noAgent.includes(desk.id) ? { detail: "No agent installed" } : {}),
						}))}
						placeholder="Choose a desk"
						label="Runs on"
						onChange={(deskId) => {
							if (deskId !== here.id) onDesk(deskId);
						}}
					/>
				)}
				<PaneClose onClose={onClose} />
			</Band>
			<Scroll>
				{canCreate ? <TeammateForm models={models} onCreated={onCreated} onProviders={onProviders} /> :
					<p className="wz-lead p-4">{tags.error || (tagged.length ? "Choose a desk with Teammates turned on." : "Turn on Teammates for a desk in Space & Devices.")}</p>}
			</Scroll>
		</div>
	);
}
