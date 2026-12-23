import { type Palette, PALETTES, setPalette, setTheme, THEMES, usePalette, useTheme } from "../../theme";
import { onRadioKey } from "../../ui/radioKeys";
import { Segmented } from "../../ui/Segmented";
import { Group, type Scope } from "./Group";
import { SettingsPage } from "./Page";
import { Row } from "./Rows";

/**
 * Settings › Appearance: how this window looks on this computer. The theme
 * and the mode are kept in this computer's storage (theme.ts), never on a
 * desk, so the page is the same whichever desk the rail has chosen, and
 * stands under this computer's word in the rail.
 */
export function AppearanceSection({ scope, onBack }: { scope?: Scope; onBack?: (() => void) | undefined }) {
	const theme = useTheme();
	const palette = usePalette();
	return (
		<SettingsPage title="Appearance" scope={scope?.computer} onBack={onBack}>
			<Group label="Appearance">
				<Row title="Theme">
					<PaletteSquares value={palette} onChange={setPalette} />
				</Row>
				<Row title="Mode">
					<Segmented value={theme} choices={THEMES} label="Mode" onChange={setTheme} />
				</Row>
			</Group>
		</SettingsPage>
	);
}

/**
 * The four themes as squares, each split on its rising diagonal: the
 * theme's dark canvas above, its light canvas below, the accent's dot in
 * each, and its name under it. Each half names its own theme and mode to
 * tokens.css (data-palette, data-theme), so a square draws its own colours
 * whatever the window's are. One tab stop; the arrows move the choice.
 */
function PaletteSquares({ value, onChange }: { value: Palette; onChange(id: Palette): void }) {
	return (
		<div className="set-palettes" role="radiogroup" aria-label="Theme" onKeyDown={onRadioKey}>
			{PALETTES.map((one) => {
				const on = one.id === value;
				return (
					// biome-ignore lint/a11y/useSemanticElements: a square drawn in the theme's own colours with its name under it; a native radio cannot hold the drawing.
					<button key={one.id} type="button" role="radio" aria-checked={on} tabIndex={on ? 0 : -1} className="set-palette" data-on={on || undefined} onClick={() => onChange(one.id)}>
						<span className="set-palette-ring" aria-hidden="true">
							<span className="set-palette-square">
								<span className="set-palette-half" data-palette={one.id} data-theme="light" />
								<span className="set-palette-half" data-palette={one.id} data-theme="dark" />
							</span>
						</span>
						<span className="set-palette-name">{one.name}</span>
					</button>
				);
			})}
		</div>
	);
}
