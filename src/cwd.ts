import type { Terminal } from "@xterm/xterm";
import { locate, reported } from "./files";

const QUIET = 200;
const LONGEST = 10_000;

function folderOf(report: string): string | undefined {
  const path = /^file:\/\/[^/]*(\/.*)$/.exec(report)?.[1];
  try {
    return path && decodeURIComponent(path);
  } catch {
    return path;
  }
}

/** Tells the file panel when the shell of an SSH session may have changed folder. */
export class FolderWatch {
  // Two looks per command: the echo of Enter can come well before the next prompt.
  private looks = 1;
  private pause = QUIET;
  private timer?: number;
  private asking = false;
  private missed = false;

  constructor(private readonly id: number, private readonly term: Terminal) {
    term.parser.registerOscHandler(7, (report) => {
      const folder = folderOf(report);
      if (folder) reported(id, folder);
      return true;
    });
  }

  entered(): void {
    this.looks = 2;
    this.pause = QUIET;
  }

  /** Waits for the output to settle, so a flood costs one timer and no requests. */
  output(): void {
    if (!this.looks || this.term.buffer.active.type === "alternate") return;
    this.missed = this.asking;
    if (this.asking) return;
    clearTimeout(this.timer);
    this.timer = window.setTimeout(() => void this.look(), this.pause);
  }

  dispose(): void {
    this.looks = 0;
    clearTimeout(this.timer);
  }

  private async look(): Promise<void> {
    this.asking = true;
    this.missed = false;
    const settled = await locate(this.id);
    this.asking = false;
    if (!this.looks) return;
    if (settled) this.looks--;
    // A program that keeps printing is asked about less and less often.
    else this.pause = Math.min(this.pause * 2, LONGEST);
    if (this.missed) this.output();
  }
}
