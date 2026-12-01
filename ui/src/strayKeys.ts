/**
 * An arrow key is never text. macOS names the arrows and the function keys
 * with characters of their own (U+001C to U+001F, and U+F700 up in the
 * private range), and when a key press reaches the webview without the
 * flags that mark it as a function key, the webview types that character
 * into the field: the owner pressed the right arrow in the message box and
 * got an invisible U+001D in his message (2026-12-01). No field in the
 * window wants one, so an insertion made only of them is refused before it
 * lands, in every field at once.
 */
/** Whether every character is an arrow's or a function key's own: U+001C to U+001F, or U+F700 to U+F8FF. */
function stray(text: string): boolean {
	if (text === "") return false;
	for (const letter of text) {
		const code = letter.codePointAt(0) ?? 0;
		if (!((code >= 0x1c && code <= 0x1f) || (code >= 0xf700 && code <= 0xf8ff))) return false;
	}
	return true;
}

export function dropStrayKeyText(target: Document = document): () => void {
	const onBeforeInput = (event: Event) => {
		const { inputType, data } = event as InputEvent;
		if (typeof data !== "string" || !inputType.startsWith("insert")) return;
		if (stray(data)) event.preventDefault();
	};
	target.addEventListener("beforeinput", onBeforeInput, true);
	return () => target.removeEventListener("beforeinput", onBeforeInput, true);
}
