import { $ } from "./dom";
import { forwardCount } from "./forwards";
import { activeTab } from "./panes";
import type { Target } from "./session";

const states = { connecting: "Connecting", waiting: "Waiting for your answer", connected: "Connected", ended: "Disconnected" };

function describe(target: Target): string {
  if (target.kind === "local") return "Local terminal";
  if (target.kind === "serial") return `${target.options.path} ${target.options.baud}`;
  const { user, host, port } = target.options;
  return `${user}@${host}:${port}`;
}

/** Shows the focused pane in the bar at the bottom. */
document.addEventListener("sessions", () => {
  const pane = activeTab()?.current;
  const term = pane?.session?.term;
  $("status").dataset.state = pane?.state ?? "";
  $("status-target").textContent = pane ? describe(pane.target) : "No open session";
  $("status-state").textContent = pane ? states[pane.state] : "";
  const forwards = forwardCount();
  $("status-forwards").textContent = forwards ? `${forwards} port forward${forwards > 1 ? "s" : ""}` : "";
  $("status-size").textContent = term ? `${term.cols} × ${term.rows}` : "";
});
