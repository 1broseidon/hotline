import type { KeyboardEvent } from "react";

/**
 * Moves the choice along a row of radios with the arrows, as native radios
 * do: the next one is focused and chosen, round from either end.
 */
export function onRadioKey(event: KeyboardEvent<HTMLElement>): void {
	const back = event.key === "ArrowLeft" || event.key === "ArrowUp";
	if (!back && event.key !== "ArrowRight" && event.key !== "ArrowDown") return;
	const radios = [...event.currentTarget.querySelectorAll<HTMLElement>("[role=radio]")];
	const from = radios.indexOf(event.target as HTMLElement);
	if (from < 0) return;
	event.preventDefault();
	const next = radios[(from + (back ? -1 : 1) + radios.length) % radios.length];
	next?.focus();
	next?.click();
}
