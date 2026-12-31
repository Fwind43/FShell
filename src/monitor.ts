import { invoke } from "@tauri-apps/api/core";
import { $ } from "./dom";
import { mobile } from "./platform";
import { onLanguage, t } from "./i18n";
import { activeTab } from "./panes";

/** Counters since the server started, sizes in bytes. */
interface Load {
  uptime: number;
  cpuBusy: number;
  cpuTotal: number;
  memoryUsed: number;
  memoryTotal: number;
  received: number;
  sent: number;
  diskUsed: number;
  diskTotal: number;
}

const FIRST = 300;
const SECOND = 1000;
const EVERY = 3000;
const HIGH = 90;

let shown = !mobile && localStorage.getItem("monitor") !== "hidden";
let watched: number | undefined;
let timer: number | undefined;
let before: Load | undefined;
let now: Load | undefined;
let misses = 0;
const asking = new Set<number>();
const silent = new Set<number>();

/** Only the server in front is asked, and only while the window can be seen. */
function inFront(): number | undefined {
  const pane = activeTab()?.current;
  if (!shown || document.hidden || pane?.target.kind !== "ssh" || pane.state !== "connected") return;
  const id = pane.session?.id;
  return id === undefined || silent.has(id) ? undefined : id;
}

function follow(): void {
  const id = inFront();
  if (id === watched) return;
  watched = id;
  before = now = undefined;
  misses = 0;
  clearTimeout(timer);
  draw();
  if (id !== undefined) next(id, FIRST);
}

function next(id: number, pause: number): void {
  timer = window.setTimeout(() => void look(id), pause);
}

async function look(id: number): Promise<void> {
  // The answer to an earlier question is still on its way.
  if (asking.has(id)) return next(id, SECOND);
  const mine = timer;
  asking.add(id);
  let load: Load | null | undefined;
  try {
    load = await invoke<Load | null>("server_load", { id });
  } catch {
    // A slow answer may be followed by a good one.
  }
  asking.delete(id);
  if (load === null) silent.add(id);
  // Another session came to the front meanwhile.
  if (id !== watched || mine !== timer) return;
  if (load) {
    misses = 0;
    before = now;
    now = load;
  } else if (++misses === 3) {
    silent.add(id);
  }
  if (silent.has(id)) return follow();
  draw();
  next(id, before ? EVERY : SECOND);
}

function size(bytes: number): string {
  const units = ["B", "KB", "MB", "GB", "TB", "PB"];
  let unit = 0;
  while (bytes >= 1000 && unit < units.length - 1) {
    bytes /= 1024;
    unit++;
  }
  return `${bytes.toFixed(unit && bytes < 10 ? 1 : 0)} ${units[unit]}`;
}

const percent = (part: number, whole: number) => (whole > 0 ? Math.min(100, Math.max(0, Math.round((part / whole) * 100))) : 0);

function draw(): void {
  const bar = $("monitor");
  bar.hidden = !now;
  if (!now) return bar.replaceChildren();
  const show = (key: string, text: string, title: string, high = false) => {
    const part = document.createElement("span");
    part.dataset.part = key;
    part.textContent = text;
    part.title = title;
    part.classList.toggle("high", high);
    return part;
  };
  const parts: HTMLElement[] = [];
  const passed = before ? now.uptime - before.uptime : 0;
  if (before && passed > 0) {
    const cpu = percent(now.cpuBusy - before.cpuBusy, now.cpuTotal - before.cpuTotal);
    parts.push(show("cpu", t("CPU {}%", cpu), t("Processor use"), cpu >= HIGH));
  }
  const memory = percent(now.memoryUsed, now.memoryTotal);
  parts.push(show("memory", t("Memory {}%", memory), t("{} of {} in use", size(now.memoryUsed), size(now.memoryTotal)), memory >= HIGH));
  if (now.diskTotal) {
    const disk = percent(now.diskUsed, now.diskTotal);
    parts.push(show("disk", t("Disk {}%", disk), t("{} of {} in use", size(now.diskUsed), size(now.diskTotal)), disk >= HIGH));
  }
  if (before && passed > 0) {
    const rate = (to: number, from: number) => `${size(Math.max(0, to - from) / passed)}/s`;
    parts.push(show("down", `\u2193 ${rate(now.received, before.received)}`, t("Received by the server")));
    parts.push(show("up", `\u2191 ${rate(now.sent, before.sent)}`, t("Sent by the server")));
  }
  bar.replaceChildren(...parts);
}

export function toggleMonitor(): void {
  shown = !shown;
  localStorage.setItem("monitor", shown ? "shown" : "hidden");
  follow();
}

document.addEventListener("sessions", follow);
document.addEventListener("visibilitychange", follow);
onLanguage(draw);
