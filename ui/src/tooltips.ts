const TIP_DELAY = 500;

/**
 * The window's own tooltips, for WebKitGTK (Linux), whose `title` tooltip is
 * the toolkit's: a large square box, drawn over the element it names, that
 * outlives a change of that element's title. While the pointer is on an
 * element its title is held here instead of on the element, so the toolkit
 * has nothing to draw, and after a rest it is shown in a small tip of the
 * window's own beside the element. The title goes back when the pointer
 * leaves. A press, a key, a scroll or the window losing the pointer puts
 * the tip away; a title React writes while the element is held is taken
 * too, so the tip never says what the element was.
 */
export function ownTooltips(target: Document = document): () => void {
	let element: Element | null = null;
	let text = "";
	let timer: ReturnType<typeof setTimeout> | undefined;
	let tip: HTMLElement | null = null;
	let pressed = false;
	const Watcher = target.defaultView?.MutationObserver ?? MutationObserver;
	const watcher = new Watcher(() => {
		const written = element?.getAttribute("title");
		if (!element || written === null || written === undefined) return;
		text = written;
		element.removeAttribute("title");
		if (tip) tip.textContent = text;
	});
	const hide = () => {
		clearTimeout(timer);
		timer = undefined;
		tip?.remove();
		tip = null;
	};
	const show = () => {
		if (!element || !element.isConnected || text === "" || pressed) return;
		const view = target.defaultView;
		if (!view) return;
		tip = target.createElement("div");
		tip.className = "tip";
		tip.setAttribute("role", "presentation");
		tip.textContent = text;
		target.body.append(tip);
		const box = element.getBoundingClientRect();
		const own = tip.getBoundingClientRect();
		const gap = 6;
		const below = box.bottom + gap + own.height <= view.innerHeight - 4;
		const top = below ? box.bottom + gap : Math.max(4, box.top - gap - own.height);
		const left = Math.min(Math.max(4, box.left + box.width / 2 - own.width / 2), view.innerWidth - own.width - 4);
		tip.style.top = `${Math.round(top)}px`;
		tip.style.left = `${Math.round(left)}px`;
		tip.dataset["shown"] = "";
	};
	const release = () => {
		hide();
		watcher.disconnect();
		if (element && !element.hasAttribute("title") && text !== "") element.setAttribute("title", text);
		element = null;
		text = "";
		pressed = false;
	};
	const over = (event: Event) => {
		const found = (event.target as Element | null)?.closest?.("[title]") ?? null;
		if (!found) {
			if (element && !element.contains(event.target as Node | null)) release();
			return;
		}
		if (found === element) return;
		release();
		const title = found.getAttribute("title");
		if (title === null || title === "") return;
		element = found;
		text = title;
		found.removeAttribute("title");
		watcher.observe(found, { attributes: true, attributeFilter: ["title"] });
		timer = setTimeout(show, TIP_DELAY);
	};
	const out = (event: Event) => {
		if (!element) return;
		const to = (event as PointerEvent).relatedTarget as Node | null;
		if (to && element.contains(to)) return;
		release();
	};
	const quiet = () => {
		pressed = true;
		hide();
	};
	target.addEventListener("pointerover", over, true);
	target.addEventListener("pointerout", out, true);
	target.addEventListener("pointerdown", quiet, true);
	target.addEventListener("keydown", quiet, true);
	target.addEventListener("wheel", quiet, { capture: true, passive: true });
	target.defaultView?.addEventListener("blur", release);
	return () => {
		release();
		target.removeEventListener("pointerover", over, true);
		target.removeEventListener("pointerout", out, true);
		target.removeEventListener("pointerdown", quiet, true);
		target.removeEventListener("keydown", quiet, true);
		target.removeEventListener("wheel", quiet, true);
		target.defaultView?.removeEventListener("blur", release);
	};
}
