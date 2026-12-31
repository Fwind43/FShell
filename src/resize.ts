import { $ } from "./dom";
import { onLanguage, t } from "./i18n";

const MIN = 160;
const MAX = 560;

/** Lets the inner edge of a side panel be dragged, and remembers the width. */
function resizable(id: string, label: string, normal: number, side: 1 | -1): void {
  const panel = $(id);
  const key = `${id}-width`;
  const bar = document.createElement("div");
  bar.id = `${id}-sizer`;
  bar.className = "sizer";
  bar.tabIndex = 0;
  onLanguage(() => {
    bar.title = t("Drag to resize, double-click to reset");
    bar.setAttribute("aria-label", t(label));
  });
  bar.setAttribute("role", "separator");
  bar.setAttribute("aria-orientation", "vertical");
  bar.setAttribute("aria-controls", id);
  bar.setAttribute("aria-valuemin", String(MIN));
  bar.setAttribute("aria-valuemax", String(MAX));

  let width = normal;
  const set = (next: number) => {
    width = Math.round(Math.max(MIN, Math.min(MAX, next)));
    panel.style.width = `${width}px`;
    // Files on the left take the width of the sessions.
    document.documentElement.style.setProperty(`--${id}-width`, `${width}px`);
    bar.setAttribute("aria-valuenow", String(width));
  };
  const keep = () => localStorage.setItem(key, String(width));
  set(Number(localStorage.getItem(key)) || normal);

  bar.onpointerdown = (e) => {
    if (e.button !== 0) return;
    // The terminal keeps the focus during a drag.
    e.preventDefault();
    bar.setPointerCapture(e.pointerId);
    const from = e.clientX;
    const start = bar.parentElement!.offsetWidth;
    bar.onpointermove = (move) => set(start + side * (move.clientX - from));
  };
  bar.onlostpointercapture = () => {
    bar.onpointermove = null;
    keep();
  };
  bar.ondblclick = () => {
    set(normal);
    keep();
  };
  bar.onkeydown = (e) => {
    const step = e.key === "ArrowRight" ? 16 : e.key === "ArrowLeft" ? -16 : 0;
    if (!step || e.ctrlKey || e.shiftKey || e.altKey) return;
    e.preventDefault();
    set(bar.parentElement!.offsetWidth + side * step);
    keep();
  };
  panel.append(bar);
}

resizable("sidebar", "Sessions width", 240, 1);
resizable("files", "Files width", 300, -1);
