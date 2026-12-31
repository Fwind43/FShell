import { $, button } from "./dom";
import { onLanguage, t } from "./i18n";

export interface MenuItem {
  /** Already translated. */
  name: string;
  detail?: string;
  disabled?: boolean;
  run: () => void;
}

/** A title, and groups of items with a line between them. */
export type Menu = [title: string, groups: () => MenuItem[][]];

export function menuBar(menus: Menu[]): void {
  let open: { at: number; box: HTMLElement } | undefined;
  let pressedOpen = false;
  let from: HTMLElement | undefined;

  const show = (at: number) => {
    // Closing first gives focus back, so the next menu knows where it came from.
    open?.box.hidePopover();
    const focused = document.activeElement as HTMLElement | null;
    if (focused && focused !== document.body && !focused.closest(".bar-menu")) from = focused;
    const top = tops[at];
    const box = document.createElement("div");
    box.className = "menu bar-menu";
    box.popover = "auto";
    box.tabIndex = -1;
    box.setAttribute("role", "menu");
    box.setAttribute("aria-label", top.textContent ?? "");
    for (const group of menus[at][1]().filter((items) => items.length)) {
      if (box.childElementCount) box.append(document.createElement("hr"));
      for (const { name, detail, disabled, run } of group) {
        const item = button(name, () => {
          box.hidePopover();
          run();
        });
        item.disabled = !!disabled;
        item.setAttribute("role", "menuitem");
        if (detail) {
          const hint = document.createElement("small");
          hint.textContent = detail;
          item.append(hint);
        }
        box.append(item);
      }
    }
    const items = [...box.querySelectorAll<HTMLButtonElement>("button:enabled")];
    box.onkeydown = (e) => {
      const side = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : 0;
      const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
      if (!side && !step) return;
      e.preventDefault();
      if (side) return show((at + side + menus.length) % menus.length);
      const now = items.indexOf(document.activeElement as HTMLButtonElement);
      items[now < 0 && step < 0 ? items.length - 1 : (now + step + items.length) % items.length]?.focus();
    };
    box.addEventListener("beforetoggle", (e) => {
      if ((e as ToggleEvent).newState !== "closed") return;
      top.setAttribute("aria-expanded", "false");
      open = undefined;
    });
    box.addEventListener("toggle", (e) => {
      if ((e as ToggleEvent).newState === "closed") box.remove();
    });
    document.body.append(box);
    box.showPopover();
    open = { at, box };
    top.setAttribute("aria-expanded", "true");
    const place = top.getBoundingClientRect();
    box.style.left = `${Math.max(0, Math.min(place.left, innerWidth - box.offsetWidth - 4))}px`;
    box.style.top = `${place.bottom}px`;
    (items[0] ?? box).focus();
  };

  const tops = menus.map(([title], at) => {
    const top = button("", () => {
      // The press itself has closed the menu by now, without giving focus back.
      if (pressedOpen) from?.focus();
      else show(at);
      pressedOpen = false;
    });
    top.tabIndex = at ? -1 : 0;
    top.setAttribute("role", "menuitem");
    top.setAttribute("aria-haspopup", "menu");
    top.setAttribute("aria-expanded", "false");
    top.onpointerdown = () => (pressedOpen = open?.at === at);
    // The terminal keeps focus, and gets it back when the menu closes.
    top.onmousedown = (e) => e.preventDefault();
    top.onpointerenter = () => {
      if (open && open.at !== at) show(at);
    };
    top.onkeydown = (e) => {
      const side = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : 0;
      if (e.key !== "ArrowDown" && !side) return;
      e.preventDefault();
      if (side) tops[(at + side + tops.length) % tops.length].focus();
      else show(at);
    };
    onLanguage(() => (top.textContent = t(title)));
    return top;
  });
  $("menu-bar").replaceChildren(...tops);
}
