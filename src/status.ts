import { $ } from "./dom";
import { t } from "./i18n";
import { forwardCount } from "./forwards";
import { activeTab, openTabs, stateNames } from "./panes";
import type { Target } from "./session";

function describe(target: Target): string {
  if (target.kind === "local") return t("Local terminal");
  if (target.kind === "serial") return `${target.options.path} ${target.options.baud}`;
  if (target.kind === "telnet") return `telnet ${target.options.host}:${target.options.port}`;
  if (target.kind === "desktop") return `${target.options.vnc ? "vnc" : "rdp"} ${target.options.host}:${target.options.port}`;
  const { user, host, port } = target.options;
  return `${user}@${host}:${port}`;
}

/** Shows the focused pane in the bar at the bottom. */
document.addEventListener("sessions", () => {
  const pane = activeTab()?.current;
  const size = pane?.session?.size;
  $("status").dataset.state = pane?.state ?? "";
  $("status-target").textContent = pane ? describe(pane.target) : t(openTabs().length ? "Home" : "No open session");
  $("status-state").textContent = pane ? t(stateNames[pane.state]) : "";
  const forwards = forwardCount();
  $("status-forwards").textContent = forwards ? t(forwards > 1 ? "{} port forwards" : "{} port forward", forwards) : "";
  $("status-size").textContent = size?.cols ? `${size.cols} × ${size.rows}` : "";
});
