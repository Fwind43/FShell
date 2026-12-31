import { $ } from "./dom";
import { t } from "./i18n";

export interface Choice {
  name: string;
  detail: string;
  run: () => void;
}

const box = $<HTMLDialogElement>("palette");
const input = $<HTMLInputElement>("palette-text");
const list = $("palette-list");
let choices: Choice[] = [];
let shown: Choice[] = [];
let at = 0;

function select(index: number): void {
  at = index;
  [...list.children].forEach((el, i) => el.setAttribute("aria-selected", String(i === at)));
  const el = list.children[at];
  if (el) input.setAttribute("aria-activedescendant", el.id);
  else input.removeAttribute("aria-activedescendant");
  el?.scrollIntoView({ block: "nearest" });
}

function choose(choice: Choice | undefined): void {
  if (!choice) return;
  // Closing returns the focus first, so the action can move it again.
  box.close();
  choice.run();
}

function render(): void {
  const words = input.value.toLowerCase().split(/\s+/).filter(Boolean);
  shown = choices.filter(({ name, detail }) => words.every((word) => `${name} ${detail}`.toLowerCase().includes(word)));
  list.replaceChildren(
    ...shown.map((choice, i) => {
      const el = document.createElement("div");
      const name = document.createElement("span");
      const detail = document.createElement("small");
      el.id = `palette-${i}`;
      el.setAttribute("role", "option");
      name.textContent = choice.name;
      detail.textContent = choice.detail;
      el.append(name, detail);
      el.onclick = () => choose(choice);
      return el;
    }),
  );
  $("palette-note").textContent = shown.length ? "" : t("No matches.");
  select(0);
}

input.oninput = render;
input.onkeydown = (e) => {
  if (e.isComposing) return;
  const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
  if (step && shown.length) select((at + step + shown.length) % shown.length);
  else if (e.key === "Enter") choose(shown[at]);
  else return;
  e.preventDefault();
};
box.onclick = (e) => {
  if (e.target === box) box.close();
};

export function showPalette(items: Choice[]): void {
  choices = items;
  input.value = "";
  box.showModal();
  render();
}
