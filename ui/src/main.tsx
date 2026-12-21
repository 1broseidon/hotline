import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { DeskRoot } from "./App";
import { platform } from "./native";
import { startAccent } from "./accent";
import { startTheme } from "./theme";
import { ownTooltips } from "./tooltips";
import { dropStrayKeyText } from "./strayKeys";
import "./index.css";

document.documentElement.dataset["platform"] = platform();
// WebKitGTK's own tooltip is a large square box over the element (tooltips.ts).
if (platform() === "linux") ownTooltips();
dropStrayKeyText();
startTheme();
startAccent();

// A key pressed with a pointer does not keep the focus, the way a desktop
// button does not. Left to the web's default it would, and the next
// keystroke — Escape closing the pane it opened — promotes that quiet
// pointer focus to a keyboard ring on a key nobody is looking at. Fields
// keep theirs: a pointer in a field is where typing goes.
window.addEventListener("mousedown", (event) => {
	const target = event.target instanceof Element ? event.target : null;
	const key = target?.closest("button, [role='button']");
	if (key && !target?.closest("input, textarea, [contenteditable='true']")) event.preventDefault();
});

// Which hand moved last, for the focus fill (index.css): a key the window
// focuses for the keyboard after a click (a menu's first row, a page's Back)
// shows its place only once the keyboard is used, not as a stuck hover.
window.addEventListener("pointerdown", () => {
	document.documentElement.dataset["input"] = "pointer";
}, true);
// A modifier alone is not the keyboard taking over: holding ⌘ or ⇧ for a
// system shortcut (a screenshot, the app switcher) left the key the pointer
// last used wearing its keyboard focus.
const MODIFIERS = new Set(["Meta", "Shift", "Control", "Alt", "CapsLock", "Fn"]);
window.addEventListener("keydown", (event) => {
	if (MODIFIERS.has(event.key)) return;
	document.documentElement.dataset["input"] = "keys";
}, true);

const root = document.getElementById("root");
if (!root) throw new Error("The window has no root to draw into.");

createRoot(root).render(
	<StrictMode>
		<DeskRoot />
	</StrictMode>,
);
