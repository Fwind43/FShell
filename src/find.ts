import { $ } from "./dom";
import { t } from "./i18n";
import { activeTab } from "./panes";

const bar = $<HTMLFormElement>("find");
const input = $<HTMLInputElement>("find-text");
const note = $("find-note");
const matchCase = $("find-case");

function find(back = false, incremental = false): void {
  const search = activeTab()?.current.session?.search;
  if (!search) return;
  const options = { incremental, caseSensitive: matchCase.getAttribute("aria-pressed") === "true" };
  const found = back ? search.findPrevious(input.value, options) : search.findNext(input.value, options);
  note.textContent = input.value && !found ? t("No matches") : "";
}

function close(): void {
  bar.hidden = true;
  note.textContent = "";
  activeTab()?.current.focus();
}

export function openFind(): void {
  if (!activeTab()) return;
  bar.hidden = false;
  input.select();
}

bar.onsubmit = (e) => {
  e.preventDefault();
  find();
};
input.oninput = () => find(false, true);
bar.onkeydown = (e) => {
  if (e.isComposing) return;
  if (e.key === "Escape") close();
  else if (e.key === "Enter" && e.shiftKey && e.target === input) find(true);
  else return;
  e.preventDefault();
};
matchCase.onclick = () => {
  matchCase.setAttribute("aria-pressed", String(matchCase.getAttribute("aria-pressed") !== "true"));
  find(false, true);
};
$("find-previous").onclick = () => find(true);
$("find-close").onclick = close;
document.addEventListener("sessions", () => {
  if (!activeTab()) bar.hidden = true;
});
