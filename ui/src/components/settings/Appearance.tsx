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
			<section className="set-group" aria-label="Theme">
				<div className="set-group-head">
					<h3 className="set-group-label">
						<span className="set-group-title">Theme</span>
					</h3>
				</div>
				<PaletteCards value={palette} onChange={setPalette} />
			</section>
			<Group label="Mode">
				<Row title="Mode">
					<Segmented value={theme} choices={THEMES} label="Mode" onChange={setTheme} />
				</Row>
			</Group>
		</SettingsPage>
	);
}

/**
 * The four themes as cards across the page's column, each a small drawing
 * of the window (the rail, a pane, a word from each side, the composer)
 * split on its rising diagonal: the theme's dark palette above, its light
 * one below, and its name under it. Each half names its own theme and mode
 * to tokens.css (data-palette, data-theme), so a card draws its own colours
 * whatever the window's are. One tab stop; the arrows move the choice.
 */
function PaletteCards({ value, onChange }: { value: Palette; onChange(id: Palette): void }) {
	return (
		<div className="set-palettes" role="radiogroup" aria-label="Theme" onKeyDown={onRadioKey}>
			{PALETTES.map((one) => {
				const on = one.id === value;
				return (
					// biome-ignore lint/a11y/useSemanticElements: a card drawn in the theme's own colours with its name under it; a native radio cannot hold the drawing.
					<button key={one.id} type="button" role="radio" aria-checked={on} tabIndex={on ? 0 : -1} className="set-palette" data-on={on || undefined} onClick={() => onChange(one.id)}>
						<span className="set-palette-ring" aria-hidden="true">
							<span className="set-palette-card">
								<PaletteHalf palette={one.id} mode="light" />
								<PaletteHalf palette={one.id} mode="dark" />
							</span>
						</span>
						<span className="set-palette-name">{one.name}</span>
					</button>
				);
			})}
		</div>
	);
}

/** One mode's drawing of the window. Both lie on the same lines, so the window runs unbroken across the cut. */
function PaletteHalf({ palette, mode }: { palette: Palette; mode: "light" | "dark" }) {
	return (
		<span className="set-palette-half" data-palette={palette} data-theme={mode}>
			<span className="set-palette-rail">
				<i data-on="" />
				<i />
				<i />
			</span>
			<span className="set-palette-pane">
				<i className="set-palette-them" />
				<i className="set-palette-me" />
				<i className="set-palette-composer" />
			</span>
		</span>
	);
}
