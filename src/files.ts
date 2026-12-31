import { invoke } from "@tauri-apps/api/core";
import { basename, join as joinLocal } from "@tauri-apps/api/path";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open as pick, save } from "@tauri-apps/plugin-dialog";
import { $, ask, menu } from "./dom";
import { edit } from "./edit";
import { errorText, t } from "./i18n";
import { icon } from "./icons";
import { mobile } from "./platform";
import { size, transfer } from "./transfers";

interface Entry {
  name: string;
  dir: boolean;
  link: boolean;
  size: number;
  usable: boolean;
}

const panel = $("files");
const list = $("files-list");
const pathBox = $<HTMLInputElement>("files-path");
const toggle = $<HTMLButtonElement>("toggle-files");
const order = new Intl.Collator(undefined, { numeric: true });
const places = new Map<number, string>();
// On a phone the panel covers the terminal, so it only opens on request.
let wanted = !mobile && localStorage.getItem("files") !== "hidden";
/** The SSH session on show, and the folder listed for it once known. */
let id: number | undefined;
let path = "";
let turn = 0;

function say(text: string, error = false): void {
  $("files-note").textContent = text;
  $("files-note").classList.toggle("error", error);
}

const join = (name: string, folder = path) => (folder.endsWith("/") ? folder : `${folder}/`) + name;

async function open(target: string): Promise<void> {
  if (id === undefined) return;
  const from = id;
  const mine = ++turn;
  if (!path) say(t("Loading files"));
  panel.setAttribute("aria-busy", "true");
  try {
    const found = await invoke<{ path: string; entries: Entry[] }>("list_files", { id: from, path: target });
    // Another folder or session was chosen while this one loaded.
    if (mine !== turn) return;
    path = found.path;
    places.set(from, path);
    say(found.entries.length ? "" : t("This folder is empty."));
    found.entries.sort((a, b) => Number(b.dir) - Number(a.dir) || order.compare(a.name, b.name));
    list.replaceChildren(...found.entries.map(row));
  } catch (error) {
    if (mine !== turn) return;
    say(errorText(error), true);
  }
  panel.removeAttribute("aria-busy");
  pathBox.value = path;
}

/** Runs a change, then lists the folder again if it is still on show. */
async function change(command: string, args: Record<string, unknown>): Promise<void> {
  const from = id;
  const where = path;
  let failure: unknown;
  try {
    await invoke(command, { id: from, ...args });
  } catch (error) {
    failure = error;
  }
  if (id !== from || path !== where) return;
  await open(where);
  if (failure !== undefined && id === from) say(errorText(failure), true);
}

async function editFile(name: string): Promise<void> {
  if (id === undefined) return;
  const from = id;
  const where = path;
  const here = () => id === from && path === where;
  try {
    await edit(from, join(name), () => {
      if (here()) void open(where);
    });
  } catch (error) {
    if (here()) say(errorText(error), true);
  }
}

async function rename(name: string): Promise<void> {
  const from = join(name);
  const to = await ask(t("Rename {}", name), t("Rename"), name);
  if (to && to !== name) await change("rename_file", { from, to: from.slice(0, -name.length) + to });
}

async function remove({ name, dir, link }: Entry): Promise<void> {
  const target = join(name);
  const question = dir && !link ? "Delete {} and everything in it? This cannot be undone." : "Delete {}? This cannot be undone.";
  if ((await ask(t(question, target), t("Delete"))) !== undefined) {
    await change("remove_file", { path: target });
  }
}

async function download({ name, dir }: Entry): Promise<void> {
  const from = id;
  const remote = join(name);
  const safe = name.replace(/[<>:"\\|?*]/g, "_");
  if (dir) {
    const parent = await pick({ directory: true, title: t("Download {} into", name) });
    if (parent && from !== undefined) await transfer(from, false, await joinLocal(parent, safe), remote, false);
    return;
  }
  // The system dialog already asks before it replaces a file.
  const local = await save({ defaultPath: safe });
  if (local && from !== undefined) await transfer(from, false, local, remote, true);
}

async function upload(files: string[]): Promise<void> {
  const from = id;
  const where = path;
  if (from === undefined || !where) return;
  for (const local of files) await transfer(from, true, local, join(await basename(local), where), false);
  if (id === from && path === where) await open(where);
}

function row(entry: Entry): HTMLButtonElement {
  const el = document.createElement("button");
  const name = document.createElement("span");
  el.type = "button";
  el.className = entry.dir ? "file dir" : "file";
  el.title = entry.usable ? entry.name : `${entry.name}\n${t("This name is not valid UTF-8, so it cannot be used here.")}`;
  el.disabled = !entry.usable;
  name.className = "name";
  name.textContent = entry.dir ? `${entry.name}/` : entry.name;
  el.append(name);
  if (!entry.dir) {
    const bytes = document.createElement("span");
    bytes.className = "size";
    bytes.textContent = size(entry.size);
    el.append(bytes);
  }
  // Placed first by the style sheet.
  el.append(icon(entry.dir ? "folder" : "file"));
  const actions = (x: number, y: number) => menu(x, y, [
    ...(entry.dir ? [] : [[t("Edit"), () => void editFile(entry.name)] as [string, () => void]]),
    [t("Download"), () => void download(entry)],
    [t("Rename"), () => void rename(entry.name)],
    [t("Delete"), () => void remove(entry)],
  ]);
  el.onclick = () => {
    if (entry.dir) return void open(join(entry.name));
    const box = el.getBoundingClientRect();
    actions(box.left + 12, box.bottom);
  };
  el.ondblclick = () => {
    if (entry.dir) return;
    // Each click opened a menu. The first one is closed but may not be removed yet.
    document.querySelector<HTMLElement>(".menu:popover-open")?.hidePopover();
    void editFile(entry.name);
  };
  el.oncontextmenu = (e) => {
    e.preventDefault();
    actions(e.clientX, e.clientY);
  };
  return el;
}

function show(): void {
  const visible = wanted && id !== undefined;
  toggle.disabled = id === undefined;
  toggle.setAttribute("aria-pressed", String(visible));
  panel.hidden = !visible;
  // A hidden panel costs the server nothing.
  if (visible && !path) void open(places.get(id!) ?? "");
}

/** Points the panel at a connected SSH session, or at nothing. */
export function follow(next: number | undefined): void {
  if (next === id) return;
  id = next;
  panel.removeAttribute("aria-busy");
  path = "";
  turn++;
  pathBox.value = "";
  say("");
  list.replaceChildren();
  show();
}

export function toggleFiles(): void {
  if (id === undefined) return;
  wanted = !wanted;
  localStorage.setItem("files", wanted ? "shown" : "hidden");
  show();
}

toggle.onclick = toggleFiles;
$("files-refresh").onclick = () => void open(path);
document.addEventListener("language", () => {
  if (path) void open(path);
});
$("files-up").onclick = () => void open(path.replace(/\/[^/]*\/?$/, "") || "/");
async function pickUpload(directory: boolean): Promise<void> {
  const from = id;
  const where = path;
  const chosen = await pick({ multiple: true, directory });
  if (chosen && id === from && path === where) await upload(chosen);
}
$("files-upload").onclick = () => void pickUpload(false);
$("files-upload-folder").onclick = () => void pickUpload(true);
void getCurrentWebview().onDragDropEvent(({ payload }) => {
  let inside = false;
  if (payload.type !== "leave" && !panel.hidden && !document.querySelector("dialog[open]")) {
    const box = panel.getBoundingClientRect();
    const x = payload.position.x / devicePixelRatio;
    const y = payload.position.y / devicePixelRatio;
    inside = x >= box.left && x < box.right && y >= box.top && y < box.bottom;
  }
  panel.classList.toggle("drop", inside && payload.type !== "drop");
  if (inside && payload.type === "drop") void upload(payload.paths);
});
$("files-mkdir").onclick = async () => {
  if (!path) return;
  const from = id;
  const where = path;
  const name = await ask(t("New folder"), t("Create"), "");
  if (name && id === from && path === where) await change("make_dir", { path: join(name) });
};
pathBox.onkeydown = (e) => {
  if (e.key === "Enter") void open(pathBox.value.trim());
};
show();
