// A desk name, file name or edit could itself contain layout controls.
// Show their codepoints instead of letting them reorder the question.
export function visibleWords(words: string): string {
	return words.replace(/[\u061c\u200b-\u200f\u202a-\u202e\u2066-\u2069\ufeff]/gu, (letter) => `⟨U+${letter.charCodeAt(0).toString(16).padStart(4, "0").toUpperCase()}⟩`);
}
