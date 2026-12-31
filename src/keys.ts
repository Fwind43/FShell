import { ctrlArmed, onCtrl, setCtrl } from "./ctrl";
import { $, button } from "./dom";
import { onLanguage, t } from "./i18n";
import { activeTab } from "./panes";
import { mobile } from "./platform";

const term = () => activeTab()?.current.session?.term;

function arrow(letter: string): void {
  const target = term();
  if (!target) return;
  const ctrl = ctrlArmed();
  setCtrl(false);
  target.input(ctrl ? `\x1b[1;5${letter}` : `\x1b${target.modes.applicationCursorKeysMode ? "O" : "["}${letter}`);
}

function key(label: string, name: string, run: () => void): HTMLButtonElement {
  const el = button(label, run);
  onLanguage(() => el.setAttribute("aria-label", t(name)));
  // Taking the focus would close the touch keyboard.
  el.onmousedown = (e) => e.preventDefault();
  return el;
}

if (mobile) {
  const ctrl = key("Ctrl", "Ctrl, for the next key", () => setCtrl(!ctrlArmed()));
  ctrl.setAttribute("aria-pressed", "false");
  onCtrl((on) => ctrl.setAttribute("aria-pressed", String(on)));
  const bar = $("keys");
  bar.append(
    key("Esc", "Escape", () => term()?.input("\x1b")),
    key("Tab", "Tab", () => term()?.input("\t")),
    ctrl,
    key("\u2190", "Left", () => arrow("D")),
    key("\u2193", "Down", () => arrow("B")),
    key("\u2191", "Up", () => arrow("A")),
    key("\u2192", "Right", () => arrow("C")),
  );
  bar.hidden = false;
  $("toggle-files").addEventListener("click", () => ($("sidebar").hidden = true));
}
