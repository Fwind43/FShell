export const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

export function button(text: string, onClick?: () => void): HTMLButtonElement {
  const el = document.createElement("button");
  el.type = onClick ? "button" : "submit";
  el.textContent = text;
  if (onClick) el.onclick = onClick;
  else el.className = "primary";
  return el;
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
