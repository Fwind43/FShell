import type { Terminal } from "@xterm/xterm";
import { ask } from "./dom";
import { t } from "./i18n";

export function copySelection(term: Terminal | undefined): void {
  if (term?.hasSelection()) navigator.clipboard.writeText(term.getSelection()).catch(console.error);
}

async function paste(term: Terminal): Promise<void> {
  const text = await navigator.clipboard.readText();
  const lines = text.trimEnd().split(/\r\n|\r|\n/).length;
  // Without bracketed paste the shell runs every line at once.
  if (lines > 1 && !term.modes.bracketedPasteMode) {
    const question = t("Paste {} lines? The shell may run each line at once.", String(lines));
    if ((await ask(question, t("Paste"))) === undefined) return term.focus();
  }
  if (text) term.paste(text);
  term.focus();
}

/** Selecting copies and the right button pastes, as in MobaXterm and PuTTY. */
export function mouseClipboard(term: Terminal, element: HTMLElement): void {
  element.addEventListener("mousedown", (e) => {
    if (e.button !== 0) return;
    // The button may be released outside the terminal. The selection is final after that event.
    document.addEventListener("mouseup", () => setTimeout(() => copySelection(term)), { once: true });
  }, true);
  element.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    // Programs that use the mouse get the right button, unless Shift is held.
    if (term.modes.mouseTrackingMode !== "none" && !e.shiftKey) return;
    e.stopPropagation();
    paste(term).catch(console.error);
  }, true);
}
