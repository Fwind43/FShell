import { Channel, invoke } from "@tauri-apps/api/core";
import { $, ask, button } from "./dom";
import { errorText, t } from "./i18n";

let last = 0;

export function size(bytes: number): string {
  let unit = 0;
  for (; bytes >= 1024 && unit < 4; unit++) bytes /= 1024;
  return `${unit && bytes < 10 ? bytes.toFixed(1) : Math.round(bytes)} ${["B", "KB", "MB", "GB", "TB"][unit]}`;
}

/** Copies a file or a folder and shows its progress. Unless told to overwrite, it asks first. */
export async function transfer(
  id: number, upload: boolean, local: string, remote: string, overwrite: boolean,
): Promise<void> {
  const number = ++last;
  const row = document.createElement("div");
  const name = document.createElement("span");
  const bar = document.createElement("progress");
  const state = document.createElement("span");
  const stop = button(t("Cancel"), () => {
    // The server finishes the writes already sent before it removes the partial file.
    stop.disabled = true;
    progress.onmessage = () => {};
    state.textContent = t("Cancelling");
    void invoke("cancel_transfer", { transfer: number });
  });
  const progress = new Channel<[number, number]>();
  row.className = "transfer";
  name.className = "name";
  name.textContent = t(upload ? "Upload {}" : "Download {}", remote.split("/").pop()!);
  name.title = `${local}\n${remote}`;
  state.className = "state";
  state.textContent = t("Starting");
  bar.setAttribute("aria-label", name.textContent);
  row.append(name, stop, bar, state);
  $("transfers").append(row);
  progress.onmessage = ([done, total]) => {
    bar.max = total || 1;
    bar.value = done;
    state.textContent = `${size(done)} of ${size(total)}`;
  };

  let failure = "";
  let missed: string[] = [];
  try {
    missed = await invoke<string[]>("transfer", { id, transfer: number, upload, local, remote, overwrite, progress });
  } catch (error) {
    failure = String(error);
  }
  // A late report must not hide the outcome.
  progress.onmessage = () => {};
  if (failure === "Cancelled.") return row.remove();
  if (!overwrite && failure.endsWith("already exists.")) {
    row.remove();
    const folder = failure.startsWith("The folder ");
    const replace = folder
      ? await ask(t("{} Merge into it and replace files with the same name?", errorText(failure)), t("Merge"))
      : await ask(t("{} already exists. Replace it?", remote), t("Replace"));
    return replace === undefined ? undefined : transfer(id, upload, local, remote, true);
  }
  bar.remove();
  state.textContent = failure ? errorText(failure) : missed.length ? t("Done, {} not copied", missed.length) : t("Done");
  // The full list could be huge.
  state.title = missed.slice(0, 30).map(errorText).join("\n") + (missed.length > 30 ? `\n${t("and {} more", missed.length - 30)}` : "");
  row.classList.toggle("error", failure !== "" || missed.length > 0);
  stop.textContent = t("Dismiss");
  stop.disabled = false;
  stop.onclick = () => row.remove();
  if (!failure && !missed.length) setTimeout(() => row.remove(), 4000);
}
