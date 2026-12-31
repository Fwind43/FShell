import { invoke } from "@tauri-apps/api/core";
import { button } from "./dom";
import { errorText, t } from "./i18n";
import { mobile } from "./platform";

interface Remark {
  name: string;
  about: string;
}

interface Report {
  added: number;
  existing: number;
  skipped: Remark[];
  incomplete: Remark[];
}

/** MobaXterm writes in the code page of Windows, which the file does not name. */
function decode(bytes: ArrayBuffer): string {
  const [a, b] = new Uint8Array(bytes);
  if (a === 0xff && b === 0xfe) return new TextDecoder("utf-16le").decode(bytes);
  for (const label of navigator.language.startsWith("zh") ? ["utf-8", "gb18030"] : ["utf-8"]) {
    try {
      return new TextDecoder(label, { fatal: true }).decode(bytes);
    } catch {
      // Not in this one.
    }
  }
  return new TextDecoder("windows-1252").decode(bytes);
}

function show(...parts: (string | Remark[])[]): void {
  const box = document.createElement("dialog");
  const form = document.createElement("form");
  const footer = document.createElement("footer");
  box.id = "import-report";
  box.setAttribute("aria-label", t("Import from MobaXterm"));
  form.method = "dialog";
  for (const part of parts) {
    const el = document.createElement(typeof part === "string" ? "p" : "ul");
    if (typeof part === "string") el.textContent = part;
    else
      for (const { name, about } of part) {
        const item = document.createElement("li");
        item.textContent = `${name} (${t(about)})`;
        el.append(item);
      }
    form.append(el);
  }
  footer.append(button(t("OK")));
  form.append(footer);
  box.append(form);
  box.onclose = () => box.remove();
  document.body.append(box);
  box.showModal();
}

async function load(file: File): Promise<void> {
  try {
    const text = decode(await file.arrayBuffer());
    const report = await invoke<Report>("import_sessions", { text, prefix: crypto.randomUUID() });
    const { added, existing, skipped, incomplete } = report;
    if (!added && !existing && !skipped.length)
      return show(t("This file has no sessions. In MobaXterm, right-click “User sessions” and export them to a file."));
    const parts: (string | Remark[])[] = [t("Sessions imported: {}", String(added))];
    if (existing) parts.push(t("Already saved: {}", String(existing)));
    if (skipped.length) parts.push(t("Not imported, FShell cannot open these:"), skipped);
    if (incomplete.length) parts.push(t("Imported without these settings:"), incomplete);
    if (added) parts.push(t("Passwords are not imported. Enter each one when you connect, and FShell can remember it."));
    document.dispatchEvent(new Event("profiles"));
    show(...parts);
  } catch (error) {
    show(errorText(error));
  }
}

const input = document.createElement("input");
input.type = "file";
input.id = "import-file";
input.hidden = true;
// Phones do not know these endings and would offer no file at all.
if (!mobile) input.accept = ".mxtsessions,.ini";
input.onchange = () => {
  const file = input.files?.[0];
  if (file) void load(file).finally(() => (input.value = ""));
};
document.body.append(input);

export const importSessions = () => input.click();
