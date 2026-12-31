import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { ask, button } from "./dom";
import { errorText, t } from "./i18n";
import { mobile } from "./platform";

let busy = false;

/** Opens a remote text file for editing. Throws if it cannot be read. */
export async function edit(id: number, path: string, saved: () => void): Promise<void> {
  if (busy) return;
  busy = true;
  try {
    show(id, path, await invoke<string>("read_text", { id, path }), saved);
  } finally {
    busy = false;
  }
}

function show(id: number, path: string, before: string, saved: () => void): void {
  const box = document.createElement("dialog");
  const title = document.createElement("h2");
  const area = document.createElement("textarea");
  const state = document.createElement("p");
  const footer = document.createElement("footer");
  const breaks = before.match(/\r\n|\r|\n/g) ?? [];
  const windows = breaks.filter((b) => b === "\r\n").length;
  const crlf = windows * 2 > breaks.length;
  const mixed = breaks.some((b) => b !== (crlf ? "\r\n" : "\n"));
  let saving = false;
  let asking = false;

  box.className = "edit";
  title.id = "edit-title";
  title.textContent = path;
  box.setAttribute("aria-labelledby", title.id);
  area.value = before;
  area.spellcheck = false;
  area.wrap = "off";
  area.setAttribute("aria-labelledby", title.id);
  state.setAttribute("role", "status");
  // The text area turns every line break into \n, so compare with what it holds.
  let clean = area.value;
  const dirty = () => area.value !== clean;

  const say = (text: string, error = false) => {
    state.textContent = text;
    state.classList.toggle("error", error);
  };
  const update = () => {
    save.disabled = saving || !dirty();
  };

  async function store(): Promise<void> {
    if (saving || !dirty()) return;
    saving = true;
    update();
    say(t("Saving"));
    const text = area.value;
    const content = crlf ? text.replaceAll("\n", "\r\n") : text;
    const write = (expected: string | null) => invoke("write_text", { id, path, before: expected, content });
    try {
      try {
        await write(before);
      } catch (error) {
        if (!String(error).endsWith(" changed on the server since it was opened.")) throw error;
        const answer = await ask(t("{} Overwrite it with your version?", errorText(error)), t("Overwrite"));
        if (answer === undefined) return say(t("Not saved"), true);
        await write(null);
      }
      before = content;
      clean = text;
      say(dirty() ? t("Unsaved changes") : t("Saved"));
      saved();
    } catch (error) {
      say(errorText(error), true);
    } finally {
      saving = false;
      update();
    }
  }

  /** Resolves to false when the user wants to keep editing. */
  async function leave(): Promise<boolean> {
    if (asking || saving) return false;
    if (dirty()) {
      asking = true;
      const answer = await ask(t("Discard the changes to {}?", path), t("Discard"));
      asking = false;
      if (answer === undefined) return false;
    }
    box.close();
    return true;
  }

  const save = button(t("Save"), () => void store());
  save.className = "primary";
  footer.append(save, button(t("Close"), () => void leave()), state);
  box.append(title, area, footer);
  area.oninput = () => {
    say(dirty() ? t("Unsaved changes") : "");
    update();
  };
  box.onkeydown = (e) => {
    if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.code === "KeyS") {
      e.preventDefault();
      void store();
    } else if (e.key === "Escape" && !e.isComposing) {
      e.preventDefault();
      void leave();
    } else if (e.key === "Tab" && !e.shiftKey && !e.ctrlKey && !e.altKey && e.target === area) {
      e.preventDefault();
      // Unlike setting the value, this can be undone.
      document.execCommand("insertText", false, "\t");
    }
  };
  box.oncancel = (e) => {
    if (e.target !== box) return;
    e.preventDefault();
    void leave();
  };
  const closing = mobile
    ? undefined
    : getCurrentWindow().onCloseRequested(async (e) => {
        if ((dirty() || saving) && !(await leave())) e.preventDefault();
      });
  box.onclose = (e) => {
    if (e.target !== box) return;
    void closing?.then((stop) => stop());
    box.remove();
  };
  document.body.append(box);
  update();
  if (mixed) say(t("This file mixes line endings. Saving makes them all the same."));
  box.showModal();
  area.focus();
  area.setSelectionRange(0, 0);
  area.scrollTop = 0;
}
