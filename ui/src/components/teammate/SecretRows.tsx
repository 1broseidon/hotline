import { useCallback, useEffect, useState } from "react";
import type { SecretGrant } from "../../generated/contract";
import { isDesktop, platform } from "../../native";
import { wire } from "../../wire";
import { PasskeyArm } from "../PasskeyArm";
import { TeammateSecrets } from "../Secrets";
import { Cookies } from "./Cookies";
import { InfoKey } from "./rows";

const KEPT = "Kept in Settings › Secrets. A passkey made for this teammate is given by itself.";

/**
 * The stored secrets this teammate is granted, its Settings' Secrets page:
 * the grant is the teammate's, and whichever shell and browser it has uses
 * it. The keychain's list is read as the page opens, so it shows at once;
 * the page is what a press opens, as the fold under Settings was. Without a
 * computer, the desk's own browser (the Mac app's) types its logins and
 * signs in with its passkeys, and a passkey for it is made here; with
 * neither, nothing uses the ticks yet, and the page says so rather than let
 * a tick look like it did something. A passkey for the teammate's browser,
 * its desk browser's or its computer's, is made here. Under it, the
 * person's cookies shared with that browser: one list for either. With a
 * computer, a variable's grant may reach its computer, its desk shell or
 * both; without one, a variable goes to its desk shell. Opening the page
 * asks the computer's status, so a login or passkey is said to be readable
 * there until the computer has shown it runs its programs apart from what
 * it is handed, and so is whatever that computer says it cannot keep from
 * them.
 */
export function SecretRows({
	personaId,
	teammate,
	grants,
	computer,
	asPerson,
	disabled,
	onChange,
}: {
	personaId: string;
	teammate: string;
	grants: SecretGrant[];
	computer: boolean;
	/** Its programs run as the person: the whole machine, or a harness. */
	asPerson: boolean;
	disabled: boolean;
	onChange(grants: SecretGrant[]): void;
}) {
	const granted = grants.length;
	const deskBrowser = !computer && isDesktop() && ["macos", "linux", "windows"].includes(platform());
	// Only the Mac app's desk browser signs with a passkey; elsewhere a page's
	// passkey call is refused, so there is nothing to arm.
	const deskSigner = deskBrowser && platform() === "macos";
	// The room ticks a passkey it stores, and the roster brings the tick.
	const stored = useCallback(() => {}, []);
	const [computerShown, setComputerShown] = useState(false);
	const [kept, setKept] = useState(false);
	const [computerReadable, setComputerReadable] = useState<string[]>([]);
	useEffect(() => {
		if (!computer) return;
		let gone = false;
		wire
			.command("computer.status", { personaId })
			.then((status) => {
				if (gone) return;
				setComputerShown(status.protection === "protected");
				setComputerReadable(status.readable ?? []);
			})
			.catch(() => !gone && setComputerShown(false));
		return () => {
			gone = true;
		};
	}, [computer, personaId]);

	return (
		<section>
			{/* Where they are kept is a second thought: it opens from the label's info glyph, under the label. */}
			<h3 className="label">
				Logins and passkeys
				<InfoKey about={KEPT} label="Where these are kept" open={kept} onToggle={() => setKept((was) => !was)} />
			</h3>
			{kept && <p className="group-hint">{KEPT}</p>}
			<div className="grouped">
				<TeammateSecrets grants={grants} places={computer ? ["computer", "desk"] : ["desk"]} asPerson={asPerson} computerShown={computerShown} computerReadable={computerReadable} disabled={disabled} onChange={onChange} />
				{deskSigner && <PasskeyArm personaId={personaId} teammate={teammate} desk disabled={disabled} onStored={stored} />}
				{computer && <PasskeyArm personaId={personaId} teammate={teammate} disabled={disabled} onStored={stored} />}
			</div>
			{deskBrowser && granted > 0 && <p className="group-hint">{deskSigner ? "Its browser types these logins and signs in with these passkeys." : "Its browser types these logins."} Its shell gets the variables.</p>}
			{!computer && !deskBrowser && granted > 0 && <p className="group-hint">Its shell gets the variables. It has no browser for a login or passkey here.</p>}
			{(computer || deskBrowser) && <Cookies personaId={personaId} disabled={disabled} />}
		</section>
	);
}
