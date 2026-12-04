/**
 * A short set of choices drawn as one control, the one on pressed into it:
 * the theme, what becomes of dictated words. The window's segmented look
 * (Open, Closed in an inbox) with a pressed button for each choice, so Tab
 * reaches each one, as it does a row of chips.
 */
export function Segmented<T extends string>({
	value,
	choices,
	label,
	disabled = false,
	onChange,
}: {
	value: T;
	choices: readonly { id: T; name: string; title?: string }[];
	label: string;
	disabled?: boolean;
	onChange(id: T): void;
}) {
	return (
		<fieldset className="segmented shrink-0" aria-label={label}>
			{choices.map((one) => (
				<button key={one.id} type="button" className="segment" aria-pressed={value === one.id} title={one.title} disabled={disabled} onClick={() => onChange(one.id)}>
					{one.name}
				</button>
			))}
		</fieldset>
	);
}
