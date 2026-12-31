import { invoke } from "@tauri-apps/api/core";
import { $, ask, button, changed, menu } from "./dom";
import { onLanguage, t } from "./i18n";
import { icon } from "./icons";
import type { Choice } from "./palette";
import { activeTab, watchTyping } from "./panes";

interface Macro {
  id: string;
  name: string;
  text: string;
}

let macros: Macro[] = [];
let recorded: string[] | undefined;

export const recording = () => recorded !== undefined;

const load = async () => {
  macros = await invoke<Macro[]>("list_macros");
  drawList();
};
load().catch(console.error);

/** Enter becomes a line break and other control characters become \x1b and the like, so all of it can be seen and edited. */
const readable = (text: string) =>
  text.replace(/\\(?=x[0-9a-f]{2})|[\x00-\x1f\x7f]/gi, (c) => (c === "\r" ? "\n" : `\\x${c.charCodeAt(0).toString(16).padStart(2, "0")}`));
const typed = (text: string) =>
  text.replace(/\r?\n|\\x([0-9a-f]{2})/gi, (_, code?: string) => (code ? String.fromCharCode(parseInt(code, 16)) : "\r"));

/** Pastes and arrow keys go one by one, because each terminal may want them in another form. */
const steps = (text: string) => text.match(/\x1b\[200~[^]*?\x1b\[201~|\x1b[[O][A-D]|[^\x1b]+|\x1b/g) ?? [];

function play({ text }: Macro): void {
  const pane = activeTab()?.current;
  for (const step of steps(text)) pane?.type(step);
  pane?.session?.focus();
}

export function toggleRecording(): void {
  if (!recorded) {
    const parts: string[] = [];
    recorded = parts;
    watchTyping((text) => parts.push(text));
    activeTab()?.current.session?.focus();
  } else {
    const text = recorded.join("");
    recorded = undefined;
    watchTyping(undefined);
    if (text) edit({ id: crypto.randomUUID(), name: "", text }, true);
  }
  changed();
}

function edit(macro: Macro, isNew = false): void {
  const box = document.createElement("dialog");
  const form = document.createElement("form");
  const name = document.createElement("input");
  const text = document.createElement("textarea");
  const title = document.createElement("h2");
  const hint = document.createElement("p");
  const warning = document.createElement("p");
  const error = document.createElement("p");
  const footer = document.createElement("footer");
  const field = (label: string, el: HTMLElement) => {
    const wrap = document.createElement("label");
    wrap.append(t(label), " ", el);
    return wrap;
  };
  box.id = "macro-editor";
  title.id = "macro-title";
  title.textContent = t(isNew ? "Save macro" : "Edit a macro");
  box.setAttribute("aria-labelledby", title.id);
  name.name = "name";
  name.required = true;
  name.autocomplete = "off";
  name.value = macro.name;
  text.name = "text";
  text.required = true;
  text.rows = 8;
  text.spellcheck = false;
  text.value = readable(macro.text);
  hint.className = "hint";
  hint.textContent = t("Each line break is Enter. Codes such as \\x1b (Esc) and \\x03 (Ctrl+C) stand for other keys.");
  warning.className = "hint warning";
  warning.textContent = t("This is saved to a file as plain text, so remove any password you typed.");
  error.setAttribute("role", "alert");
  const attempt = async (work: Promise<unknown>) => {
    try {
      await work;
      await load();
      box.close();
    } catch (e) {
      error.textContent = String(e);
    }
  };
  footer.append(button(t("Save")));
  if (!isNew) {
    footer.append(button(t("Delete"), async () => {
      if ((await ask(t("Delete the macro {}?", macro.name), t("Delete"))) !== undefined) await attempt(invoke("delete_macro", { id: macro.id }));
    }));
  }
  footer.append(button(t("Cancel"), () => box.close()));
  form.onsubmit = (e) => {
    e.preventDefault();
    void attempt(invoke("save_macro", { new: { id: macro.id, name: name.value.trim() || t("Macro"), text: typed(text.value) } }));
  };
  form.append(title, field("Name", name), field("What to type", text), hint, warning, error, footer);
  box.append(form);
  box.onclose = () => {
    box.remove();
    activeTab()?.current.session?.focus();
  };
  document.body.append(box);
  box.showModal();
}

export const macroChoices = (): Choice[] =>
  activeTab() ? macros.map((macro) => ({ name: macro.name, detail: t("Play macro"), run: () => play(macro) })) : [];

const opener = $<HTMLButtonElement>("macros");
opener.onclick = () => {
  if (recorded) return toggleRecording();
  const { left, bottom } = opener.getBoundingClientRect();
  const items: [string, () => void][] = [[t("Record a macro"), toggleRecording]];
  if (macros.length) {
    items.push([t("Edit a macro"), () => menu(left, bottom, macros.map((macro) => [macro.name, () => edit(macro)]))]);
    items.push(...macros.map((macro): [string, () => void] => [t("Play “{}”", macro.name), () => play(macro)]));
  }
  menu(left, bottom, items);
};
/** The macros in the side panel. A click plays one. */
function drawList(): void {
  $("macros-none").hidden = macros.length > 0;
  $("macros-list").replaceChildren(...macros.map((macro) => {
    const row = document.createElement("div");
    const run = button(macro.name, () => play(macro));
    const more = button("", () => edit(macro));
    run.title = t("Play “{}”", macro.name);
    run.disabled = !activeTab();
    more.className = "more";
    more.title = t("Edit a macro");
    more.setAttribute("aria-label", `${more.title}: ${macro.name}`);
    more.append(icon("more"));
    row.append(run, more);
    return row;
  }));
}

const recorder = $<HTMLButtonElement>("macros-record");
recorder.onclick = toggleRecording;
const draw = () => {
  // Recording can always be stopped, even after the last tab was closed.
  opener.disabled = !activeTab() && !recorded;
  opener.setAttribute("aria-pressed", String(recording()));
  opener.title = t(recorded ? "Stop recording" : "Record and play back what you type");
  opener.lastChild!.textContent = t(recorded ? "Stop" : "Macros");
  recorder.disabled = opener.disabled;
  recorder.setAttribute("aria-pressed", String(recording()));
  recorder.lastChild!.textContent = t(recorded ? "Stop recording" : "Record a macro");
  drawList();
};
document.addEventListener("sessions", draw);
onLanguage(draw);
