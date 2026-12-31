import { t } from "./i18n";

export const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

let pending = false;

/** Tells the sidebar and the status bar, once per batch, that a session changed. */
export function changed(): void {
  if (pending) return;
  pending = true;
  queueMicrotask(() => {
    pending = false;
    document.dispatchEvent(new Event("sessions"));
  });
}

export function button(text: string, onClick?: () => void): HTMLButtonElement {
  const el = document.createElement("button");
  el.type = onClick ? "button" : "submit";
  el.textContent = text;
  if (onClick) el.onclick = onClick;
  else el.className = "primary";
  return el;
}

/** Asks for confirmation, or for text when a value is given. Resolves to undefined on cancel. */
export function ask(message: string, action: string, value?: string): Promise<string | undefined> {
  const box = document.createElement("dialog");
  const form = document.createElement("form");
  const text = document.createElement("p");
  const input = document.createElement("input");
  const footer = document.createElement("footer");
  const ok = button(action);
  const cancel = button(t("Cancel"), () => box.close());
  form.method = "dialog";
  text.textContent = message;
  text.id = "ask-text";
  box.setAttribute("aria-labelledby", text.id);
  ok.value = "ok";
  form.append(text);
  if (value !== undefined) {
    input.value = value;
    input.required = true;
    input.spellcheck = false;
    input.autocomplete = "off";
    input.setAttribute("aria-labelledby", text.id);
    form.append(input);
  }
  footer.append(ok, cancel);
  form.append(footer);
  box.append(form);
  document.body.append(box);
  return new Promise((resolve) => {
    box.onclose = () => {
      box.remove();
      resolve(box.returnValue === "ok" ? input.value : undefined);
    };
    box.showModal();
    // Confirming must be deliberate, so a plain question focuses Cancel.
    if (value === undefined) cancel.focus();
    else input.select();
  });
}

export function menu(x: number, y: number, items: [string, () => void][]): void {
  const box = document.createElement("div");
  box.className = "menu";
  box.popover = "auto";
  box.setAttribute("role", "menu");
  for (const [text, run] of items) {
    const item = button(text, () => {
      box.hidePopover();
      run();
    });
    item.setAttribute("role", "menuitem");
    box.append(item);
  }
  box.onkeydown = (e) => {
    const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
    if (!step) return;
    e.preventDefault();
    const all = [...box.children] as HTMLElement[];
    const at = all.indexOf(document.activeElement as HTMLElement);
    all[(at + step + all.length) % all.length].focus();
  };
  box.addEventListener("toggle", (e) => {
    if ((e as ToggleEvent).newState === "closed") box.remove();
  });
  document.body.append(box);
  box.showPopover();
  box.style.left = `${Math.max(0, Math.min(x, innerWidth - box.offsetWidth - 4))}px`;
  box.style.top = `${Math.max(0, Math.min(y, innerHeight - box.offsetHeight - 4))}px`;
  (box.firstElementChild as HTMLElement).focus();
}
