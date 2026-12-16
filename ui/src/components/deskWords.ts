// A desk name, file name or edit could itself contain layout controls.
// Show their codepoints instead of letting them reorder the question.
export function visibleWords(words: string): string {
	// biome-ignore lint/suspicious/noControlCharactersInRegex: display control characters literally on consent cards.
	return words.replace(/[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u061c\u200b-\u200f\u202a-\u202e\u2066-\u2069\ufeff]/gu, (letter) => `⟨U+${letter.charCodeAt(0).toString(16).padStart(4, "0").toUpperCase()}⟩`);
}
