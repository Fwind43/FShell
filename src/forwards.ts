import { invoke } from "@tauri-apps/api/core";
import { $, button, changed } from "./dom";
import { errorText, t } from "./i18n";
import { refresh } from "./sidebar";

interface Forward {
  id: number;
  kind: "local" | "remote" | "dynamic";
  bind: string;
  port: number;
  host: string;
  hostPort: number;
}

const box = $<HTMLDialogElement>("forwards");
const form = $<HTMLFormElement>("forwards-form");
const list = $("forwards-list");
const note = $("forwards-note");
const toggle = $<HTMLButtonElement>("toggle-forwards");
const target = $<HTMLFieldSetElement>("forwards-target");
const save = $<HTMLButtonElement>("forwards-save");
const field = (name: string) => form.elements.namedItem(name) as HTMLInputElement;

let id: number | undefined;
let profile: string | undefined;
let count = 0;
let turn = 0;

/** How many forwards the followed session has. */
export const forwardCount = () => count;

function describe({ kind, bind, port, host, hostPort }: Forward): string {
  if (kind === "dynamic") return t("SOCKS5 on {}", `${bind}:${port}`);
  const text = kind === "local" ? "Local {} to {} (server side)" : "Remote {} to {} (this side)";
  return t(text, `${bind}:${port}`, `${host}:${hostPort}`);
}

async function run(command: string, args: Record<string, unknown>): Promise<boolean> {
  const session = id;
  let error = "";
  try {
    await invoke(command, { id: session, ...args });
  } catch (e) {
    error = errorText(e);
  }
  if (id !== session) return false;
  await load();
  if (id === session && error) note.textContent = error;
  return !error;
}

async function load(): Promise<void> {
  note.textContent = "";
  save.textContent = t("Save with session");
  await fetchList();
}

/** Leaves the note alone, since it may hold an error the user is reading. */
async function fetchList(): Promise<void> {
  const session = id;
  const mine = ++turn;
  try {
    const items = await invoke<Forward[]>("list_forwards", { id: session });
    if (id !== session || mine !== turn) return;
    count = items.length;
    changed();
    list.replaceChildren(
      ...items.map((item) => {
        const row = document.createElement("div");
        const text = document.createElement("span");
        text.textContent = describe(item);
        const remove = button(t("Remove"), () => {
          remove.disabled = true;
          void run("remove_forward", { forward: item.id });
        });
        remove.setAttribute("aria-label", t("Remove {}", text.textContent));
        row.append(text, remove);
        return row;
      }),
    );
  } catch (e) {
    if (id === session && mine === turn) note.textContent = errorText(e);
  }
}

/** Saved forwards open after the session connects, so the list is read again. */
export function forwardsChanged(session: number | undefined): void {
  if (id !== undefined && id === session) void fetchList();
}

/** Points the dialog at a connected SSH session, or at nothing. */
export function followForwards(next: number | undefined, saved?: string): void {
  if (next === id) return;
  id = next;
  profile = saved;
  save.hidden = profile === undefined;
  toggle.disabled = id === undefined;
  box.close();
  list.replaceChildren();
  count = 0;
  if (id !== undefined) void load();
}

const kind = field("kind");
kind.onchange = () => {
  target.disabled = target.hidden = kind.value === "dynamic";
};
toggle.onclick = () => {
  if (id === undefined) return;
  box.showModal();
  void load();
};
save.onclick = async () => {
  save.disabled = true;
  if (await run("save_forwards", { profile })) {
    save.textContent = t("Saved");
    void refresh();
  }
  save.disabled = false;
};
$("forwards-close").onclick = () => box.close();
document.addEventListener("language", () => (save.textContent = t("Save with session")));
form.onsubmit = async (e) => {
  e.preventDefault();
  const add = form.querySelector<HTMLButtonElement>(".primary")!;
  add.disabled = true;
  const forward = {
    kind: kind.value,
    bind: field("bind").value.trim(),
    port: Number(field("port").value),
    host: field("host").value.trim(),
    hostPort: Number(field("hostPort").value),
  };
  if (await run("add_forward", { forward })) field("port").value = "";
  add.disabled = false;
};
