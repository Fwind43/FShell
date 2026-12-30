import { invoke } from "@tauri-apps/api/core";
import { $, button, menu } from "./dom";
import { Tab } from "./panes";

interface Profile {
  id: string;
  name: string;
  group: string;
  host: string;
  port: number;
  user: string;
  keyPath: string | null;
  x11: boolean;
  hasPassword: boolean;
}

const list = $("profiles");
const filter = $<HTMLInputElement>("filter");
const dialog = $<HTMLDialogElement>("editor");
const form = dialog.querySelector("form")!;
const field = (name: string) => form.elements.namedItem(name) as HTMLInputElement;
const folded = new Set<string>();
let profiles: Profile[] = [];
let editing: Profile | undefined;

function connect({ id, name, host, port, user, keyPath, x11 }: Profile): void {
  new Tab({ kind: "ssh", options: { host, port, user, keyPath: keyPath ?? undefined, x11 }, profile: id }, name);
}

function note(text: string): void {
  const p = document.createElement("p");
  p.textContent = text;
  list.replaceChildren(p);
}

export async function refresh(): Promise<void> {
  try {
    profiles = await invoke<Profile[]>("list_profiles");
    render();
  } catch (error) {
    note(String(error));
  }
}

function render(): void {
  const words = filter.value.toLowerCase().split(/\s+/).filter(Boolean);
  const shown = profiles
    .filter((p) => {
      const text = `${p.name} ${p.group} ${p.user}@${p.host}:${p.port}`.toLowerCase();
      return words.every((word) => text.includes(word));
    })
    .sort((a, b) => a.group.localeCompare(b.group) || a.name.localeCompare(b.name, undefined, { numeric: true }));
  if (!shown.length) return note(profiles.length ? "No matching sessions." : "No saved sessions. Press New to add one.");
  const groups = new Map<string, HTMLElement[]>();
  for (const profile of shown) groups.set(profile.group, [...(groups.get(profile.group) ?? []), row(profile)]);
  list.replaceChildren(...[...groups].flatMap(([name, rows]) => (name ? [folder(name, rows)] : rows)));
}

function folder(name: string, rows: HTMLElement[]): HTMLElement {
  const box = document.createElement("details");
  const summary = document.createElement("summary");
  summary.textContent = name;
  box.open = filter.value !== "" || !folded.has(name);
  summary.onclick = () => (box.open ? folded.add(name) : folded.delete(name));
  box.append(summary, ...rows);
  return box;
}

function row(profile: Profile): HTMLElement {
  const el = document.createElement("div");
  el.className = "profile";
  const open = button(profile.name, () => connect(profile));
  open.title = `${profile.user}@${profile.host}:${profile.port}`;
  const actions = (x: number, y: number) =>
    menu(x, y, [
      ["Connect", () => connect(profile)],
      ["Edit", () => edit(profile)],
      ["Duplicate", () => edit({ ...profile, name: `${profile.name} copy`, hasPassword: false }, true)],
      ["Delete", () => menu(x, y, [[`Delete ${profile.name}`, () => void remove(profile)], ["Keep", () => {}]])],
    ]);
  const more = button("⋯", () => {
    const r = more.getBoundingClientRect();
    actions(r.left, r.bottom);
  });
  more.className = "more";
  more.setAttribute("aria-label", `Actions for ${profile.name}`);
  el.oncontextmenu = (e) => {
    e.preventDefault();
    actions(e.clientX, e.clientY);
  };
  el.append(open, more);
  return el;
}

async function remove(profile: Profile): Promise<void> {
  try {
    await invoke("delete_profile", { id: profile.id });
    await refresh();
  } catch (error) {
    note(String(error));
  }
}

function edit(profile?: Profile, copy = false): void {
  form.reset();
  editing = copy ? undefined : profile;
  $("editor-error").textContent = "";
  $("editor-title").textContent = editing ? "Edit session" : "New session";
  if (profile) {
    for (const name of ["name", "group", "host", "user"] as const) field(name).value = profile[name];
    field("port").value = String(profile.port);
    field("keyPath").value = profile.keyPath ?? "";
    field("x11").checked = profile.x11;
  }
  field("password").placeholder = editing?.hasPassword ? "Saved. Leave empty to keep it" : "Optional, asked when needed";
  $("forget-password").hidden = !editing?.hasPassword;
  const names = [...new Set(profiles.map((p) => p.group).filter(Boolean))];
  $("groups").replaceChildren(...names.map((name) => new Option(name)));
  dialog.showModal();
  field("host").focus();
}

form.onsubmit = async (e) => {
  e.preventDefault();
  const text = (name: string) => field(name).value.trim();
  const host = text("host").replace(/^\[(.*)\]$/, "$1");
  const profile: Profile = {
    id: editing?.id ?? crypto.randomUUID(),
    name: text("name") || `${text("user")}@${host}`,
    group: text("group"),
    host,
    port: Number(text("port")),
    user: text("user"),
    keyPath: text("keyPath") || null,
    x11: field("x11").checked,
    hasPassword: false,
  };
  const password = field("forget").checked ? "" : field("password").value || null;
  try {
    await invoke("save_profile", { profile, password });
  } catch (error) {
    $("editor-error").textContent = String(error);
    return;
  }
  form.reset();
  dialog.close();
  await refresh();
  if ((e.submitter as HTMLButtonElement | null)?.value === "connect") connect(profile);
};

export function toggleSidebar(): void {
  const bar = $("sidebar");
  bar.hidden = !bar.hidden;
  localStorage.setItem("sidebar", bar.hidden ? "hidden" : "shown");
}

$("sidebar").hidden = localStorage.getItem("sidebar") === "hidden";
$("toggle-sidebar").onclick = toggleSidebar;
$("new-profile").onclick = () => edit();
$("editor-cancel").onclick = () => dialog.close();
filter.oninput = render;
