import { useEffect, useRef, useState } from "react";
import { HOTLINE } from "../agents";
import { useSpaceMembers } from "../spaces";
import { Picker } from "../ui/Menu";
import { wire, type RosterEntry } from "../wire";
import { asksOnceLine, pausedSenders, useSenderName } from "./teammate/Always";
import { MACHINE_ABOUT, OTHER_DESKS_ABOUT, SwitchRow } from "./teammate/rows";
import { useTeammateSave } from "./teammate/save";

/**
 * What the teammate may do on the agent it runs on, on the Agent page under
 * the effort (owner, 2026-12-09: it was apart from the agent, under
 * Settings). Hotline Agent's is its reach, Whole machine or its workspace,
 * here and on the other desks of its Space; an ACP agent's is the mode it
 * offers, its sandbox being the harness's own, and, while its Space has
 * another desk, the same reach for its work on those desks alone. An agent
 * with neither has nothing here. A refusal is said the way the page says a
 * model's: in the conversation's line (`onSaid`).
 */
export function AgentPermissions({ entry, roster, harness, onSaid }: { entry: RosterEntry; roster: RosterEntry[]; harness: string; onSaid(said: string | null): void }) {
	const { persona, session } = entry;
	const { busy, refusal, save } = useTeammateSave(persona);
	const space = useSpaceMembers();
	const nameOf = useSenderName(roster);
	// Whole machine moved here: who will ask once on the new footing.
	const [machineMoved, setMachineMoved] = useState(false);
	const said = useRef(onSaid);
	said.current = onSaid;
	useEffect(() => {
		if (refusal !== null) said.current(refusal);
	}, [refusal]);
	// biome-ignore lint/correctness/useExhaustiveDependencies: a new teammate is what forgets the last one's move.
	useEffect(() => {
		setMachineMoved(false);
	}, [persona.id]);

	if (persona.backendId === HOTLINE) {
		const machineLine = machineMoved
			? asksOnceLine(pausedSenders(entry.always ?? []).map(nameOf), persona.reach === "machine" ? "With Whole machine on" : "With Whole machine off", persona.name)
			: null;
		return (
			<div className="agent-permissions">
				<h3 className="menu-label">Permissions</h3>
				<SwitchRow
					title="Whole machine"
					about={MACHINE_ABOUT}
					checked={persona.reach === "machine"}
					disabled={busy}
					onChange={(on) => {
						// Who will ask once is said only once the desk has moved it.
						setMachineMoved(false);
						onSaid(null);
						void save({ reach: on ? "machine" : "workspace" }).then((saved) => {
							if (saved) setMachineMoved(true);
						});
					}}
				/>
				{/* Moved on or off Whole machine, who will ask once there, under the switch that moved it. */}
				{machineLine !== null && <p className="group-hint">{machineLine}</p>}
			</div>
		);
	}
	// The modes are the live session's, or at rest the ones its agent last
	// offered here with the teammate's own choice current. One chosen at rest
	// is kept on the teammate and set on its next session before the first
	// prompt. A choice is made in the picker's menu, never in one press.
	// Its reach is for other desks only, so it shows while there are some.
	const otherDesks = space !== null && space.desks.length > 1;
	if (session.modes.length === 0 && !otherDesks) return null;
	const modeLabel = session.modeLabel ?? "Mode";
	return (
		<div className="agent-permissions">
			<h3 className="menu-label">Permissions</h3>
			{session.modes.length > 0 && <div className="group-row">
				<span className="group-row-text">
					<span className="group-row-title">{modeLabel}</span>
					<span className="group-row-detail">Managed by {harness}</span>
				</span>
				<Picker
					value={session.currentModeId ?? ""}
					choices={session.modes}
					placeholder={modeLabel}
					label={modeLabel}
					disabled={busy}
					onChange={(modeId) => {
						onSaid(null);
						void wire.command("session.set_mode", { personaId: persona.id, modeId }).catch((error: Error) => onSaid(error.message));
					}}
				/>
			</div>}
			{otherDesks && (
				<SwitchRow
					title="Whole machine on other desks"
					about={OTHER_DESKS_ABOUT}
					checked={persona.reach === "machine"}
					disabled={busy}
					onChange={(on) => {
						onSaid(null);
						void save({ reach: on ? "machine" : "workspace" });
					}}
				/>
			)}
		</div>
	);
}
