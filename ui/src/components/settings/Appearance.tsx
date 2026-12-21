import { setTheme, THEMES, useTheme } from "../../theme";
import { Segmented } from "../../ui/Segmented";
import { Group, type Scope } from "./Group";
import { SettingsPage } from "./Page";
import { Row } from "./Rows";

/**
 * Settings › Appearance: how this window looks on this computer. The theme
 * is kept in this computer's storage (theme.ts), never on a desk, so the
 * page is the same whichever desk the rail has chosen, and stands under
 * this computer's word in the rail.
 */
export function AppearanceSection({ scope, onBack }: { scope?: Scope; onBack?: (() => void) | undefined }) {
	const theme = useTheme();
	return (
		<SettingsPage title="Appearance" scope={scope?.computer} onBack={onBack}>
			<Group label="Appearance">
				<Row title="Theme">
					<Segmented value={theme} choices={THEMES} label="Theme" onChange={setTheme} />
				</Row>
			</Group>
		</SettingsPage>
	);
}
