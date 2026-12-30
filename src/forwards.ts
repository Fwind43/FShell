import { invoke } from "@tauri-apps/api/core";
import { $, button } from "./dom";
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

function describe({ kind, bind, port, host, hostPort }: Forward): string {
  if (kind === "dynamic") return `SOCKS5 on ${bind}:${port}`;
  const [from, to] = kind === "local" ? ["Local", "server side"] : ["Remote", "this side"];
  return `${from} ${bind}:${port} to ${host}:${hostPort} (${to})`;
}

async function run(command: string, args: Record<string, unknown>): Promise<boolean> {
  const session = id;
  let error = "";
  try {
    await invoke(command, { id: session, ...args });
  } catch (e) {
    error = String(e);
  }
  if (id !== session) return false;
  await load();
  if (id === session && error) note.textContent = error;
  return !error;
}

async function load(): Promise<void> {
  const session = id;
  note.textContent = "";
  save.textContent = "Save with session";
  try {
    const items = await invoke<Forward[]>("list_forwards", { id: session });
    if (id !== session) return;
    list.replaceChildren(
      ...items.map((item) => {
        const row = document.createElement("div");
        const text = document.createElement("span");
        text.textContent = describe(item);
        const remove = button("Remove", () => {
          remove.disabled = true;
          void run("remove_forward", { forward: item.id });
        });
        remove.setAttribute("aria-label", `Remove ${text.textContent}`);
        row.append(text, remove);
        return row;
      }),
    );
  } catch (e) {
    if (id === session) note.textContent = String(e);
  }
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
    save.textContent = "Saved";
    void refresh();
  }
  save.disabled = false;
};
$("forwards-close").onclick = () => box.close();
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
