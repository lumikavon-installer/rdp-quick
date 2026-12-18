"use strict";
const invoke = window.__TAURI__?.core?.invoke;
const surface = document.getElementById("detached-surface");
const nameLabel = document.getElementById("detached-name");
const statusLabel = document.getElementById("detached-status");
const resolutionLabel = document.getElementById("detached-resolution");
const fullscreenResolutionLabel = document.getElementById(
  "fullscreen-resolution",
);
const message = document.getElementById("detached-message");
const fullscreenButton = document.getElementById("detached-fullscreen");
const reconnectButton = document.getElementById("detached-reconnect");
const reattachButton = document.getElementById("detached-reattach");
let ready = false;
let connectionState = "connecting";
let fullscreen = false;
let reconnecting = false;
let frame = 0;
let surfaceQueue = Promise.resolve();
let fitPending = false;
let fitTimer = 0;

function viewportBounds() {
  if (document.hidden) return null;
  const rect = surface.getBoundingClientRect();
  const scale = window.devicePixelRatio || 1;
  const left = Math.round(Math.max(0, rect.left) * scale);
  const top = Math.round(Math.max(0, rect.top) * scale);
  const right = Math.round(Math.min(window.innerWidth, rect.right) * scale);
  const bottom = Math.round(Math.min(window.innerHeight, rect.bottom) * scale);
  if (right <= left || bottom <= top) return null;
  return { x: left, y: top, width: right - left, height: bottom - top };
}
function bounds() {
  return ready && connectionState !== "disconnected" ? viewportBounds() : null;
}
function overlayBounds() {
  const rect = document
    .getElementById("fullscreen-controls")
    .getBoundingClientRect();
  const scale = window.devicePixelRatio || 1;
  const left = Math.round(Math.max(0, rect.left) * scale);
  const top = Math.round(Math.max(0, rect.top) * scale);
  const right = Math.round(Math.min(window.innerWidth, rect.right) * scale);
  const bottom = Math.round(Math.min(window.innerHeight, rect.bottom) * scale);
  return right > left && bottom > top
    ? { x: left, y: top, width: right - left, height: bottom - top }
    : null;
}
function closeFullscreenMenu() {
  document.getElementById("fullscreen-menu").hidden = true;
  document
    .getElementById("fullscreen-menu-toggle")
    .setAttribute("aria-expanded", "false");
  scheduleSurface();
}
function enqueueSurface(action) {
  const result = surfaceQueue.then(action);
  surfaceQueue = result.catch((error) => {
    statusLabel.textContent = String(error);
  });
  return result;
}
function syncSurface() {
  if (!ready) {
    document.getElementById("fullscreen-controls").hidden = true;
    return;
  }
  void enqueueSurface(() => {
    if (ready) {
      const currentBounds = bounds();
      const controls = document.getElementById("fullscreen-controls");
      controls.hidden = !(fullscreen && currentBounds);
      if (controls.hidden) {
        document.getElementById("fullscreen-menu").hidden = true;
        document
          .getElementById("fullscreen-menu-toggle")
          .setAttribute("aria-expanded", "false");
      }
      const overlay = !controls.hidden ? overlayBounds() : null;
      return invoke("present_detached", {
        bounds: currentBounds,
        ...(overlay && { overlay }),
      });
    }
  }).catch(() => {});
}
function scheduleSurface() {
  cancelAnimationFrame(frame);
  frame = requestAnimationFrame(syncSurface);
}
function showFullscreen(value) {
  const changed = fullscreen !== Boolean(value);
  fullscreen = Boolean(value);
  document.body.classList.toggle("session-fullscreen", fullscreen);
  fullscreenButton.textContent = fullscreen ? "退出全屏" : "全屏";
  fullscreenButton.setAttribute("aria-pressed", String(fullscreen));
  if (changed) {
    closeFullscreenMenu();
    requestFit();
  }
}
async function setFullscreen(desired) {
  if (reconnecting) return;
  try {
    showFullscreen(await invoke("rdp_fullscreen", { fullscreen: desired }));
    scheduleSurface();
  } catch (error) {
    statusLabel.textContent = String(error);
  }
}
async function refreshStatus() {
  try {
    const status = await invoke("detached_status");
    if (reconnecting) return;
    const refreshSurface =
      ready !== status.ready || connectionState !== status.state;
    nameLabel.textContent = status.name || "远程桌面";
    ready = status.ready;
    reconnectButton.disabled = !ready || status.state === "connecting";
    connectionState = status.state;
    showFullscreen(status.fullscreen);
    if (fitPending && connectionState === "connected") scheduleFit();
    statusLabel.textContent =
      { connected: "已连接", connecting: "正在连接", disconnected: "已断开" }[
        status.state
      ] || "正在准备";
    message.textContent =
      connectionState === "disconnected"
        ? "远程桌面连接已断开。"
        : "正在准备远程桌面…";
    if (refreshSurface) scheduleSurface();
    const size =
      ready && status.state === "connected"
        ? await invoke("rdp_desktop_size", {}).catch(() => null)
        : null;
    if (!reconnecting && connectionState === status.state) {
      for (const label of [resolutionLabel, fullscreenResolutionLabel]) {
        label.hidden = !size;
        label.textContent = size ? `${size.width} × ${size.height}` : "";
      }
    }
  } catch (error) {
    statusLabel.textContent = String(error);
  }
}
fullscreenButton.onclick = () => void setFullscreen(!fullscreen);
async function reconnect() {
  if (!ready || reconnecting) return;
  const currentBounds = viewportBounds();
  if (!currentBounds) {
    statusLabel.textContent = "远程桌面区域不可用。";
    return;
  }
  reconnecting = true;
  reconnectButton.disabled = true;
  fullscreenButton.disabled = true;
  reattachButton.disabled = true;
  statusLabel.textContent = "正在重新连接";
  resolutionLabel.hidden = true;
  fullscreenResolutionLabel.hidden = true;
  try {
    const size = await enqueueSurface(() =>
      invoke("rdp_reconnect", { bounds: currentBounds }),
    );
    connectionState = "connecting";
    statusLabel.textContent = `正在重新连接：${size.width} × ${size.height}`;
  } catch (error) {
    statusLabel.textContent = String(error);
  } finally {
    reconnecting = false;
    reconnectButton.disabled = !ready || connectionState === "connecting";
    fullscreenButton.disabled = false;
    reattachButton.disabled = false;
    scheduleSurface();
  }
}
reconnectButton.onclick = () => void reconnect();
function requestFit() {
  fitPending = true;
  scheduleFit();
}
function scheduleFit() {
  if (!fitPending) return;
  clearTimeout(fitTimer);
  fitTimer = setTimeout(async () => {
    if (
      !ready ||
      connectionState !== "connected" ||
      reconnecting ||
      document.hidden
    )
      return;
    const currentBounds = viewportBounds();
    if (!currentBounds) return;
    const size = await invoke("rdp_desktop_size", {}).catch(() => null);
    if (
      !fitPending ||
      connectionState !== "connected" ||
      reconnecting ||
      document.hidden
    )
      return;
    const latest = viewportBounds();
    if (
      !latest ||
      latest.width !== currentBounds.width ||
      latest.height !== currentBounds.height
    ) {
      scheduleFit();
      return;
    }
    fitPending = false;
    const width = Math.min(8192, Math.max(200, currentBounds.width));
    const height = Math.min(8192, Math.max(200, currentBounds.height));
    if (!size || size.width !== width || size.height !== height)
      await reconnect();
  }, 350);
}
reattachButton.onclick = async () => {
  if (reconnecting) return;
  try {
    await invoke("reattach_embedded", {});
  } catch (error) {
    statusLabel.textContent = String(error);
  }
};
document.addEventListener("keydown", (event) => {
  if (event.ctrlKey && !event.altKey && !event.shiftKey && !event.metaKey && event.key.toLowerCase() === "p") {
    event.preventDefault();
    void invoke("rdp_open_search").catch((error) => { statusLabel.textContent = String(error); });
    return;
  }
  if (
    event.altKey &&
    !event.ctrlKey &&
    !event.shiftKey &&
    !event.metaKey &&
    ["ArrowLeft", "ArrowRight"].includes(event.key) &&
    ready &&
    connectionState !== "disconnected"
  ) {
    event.preventDefault();
    void cycleSession(event.key === "ArrowLeft" ? -1 : 1);
    return;
  }
  if (event.key === "Escape" && fullscreen) {
    event.preventDefault();
    if (!document.getElementById("fullscreen-menu").hidden)
      closeFullscreenMenu();
    else void setFullscreen(false);
  }
});
async function cycleSession(direction) {
  try {
    await invoke("rdp_cycle", { direction });
  } catch (error) {
    statusLabel.textContent = String(error);
  }
}
document.getElementById("fullscreen-menu-toggle").onclick = () => {
  const menu = document.getElementById("fullscreen-menu");
  menu.hidden = !menu.hidden;
  document
    .getElementById("fullscreen-menu-toggle")
    .setAttribute("aria-expanded", String(!menu.hidden));
  scheduleSurface();
};
for (const [id, action] of [
  ["fullscreen-previous", () => void cycleSession(-1)],
  ["fullscreen-next", () => void cycleSession(1)],
  ["fullscreen-reconnect", () => void reconnect()],
  ["fullscreen-reattach", () => reattachButton.click()],
  ["fullscreen-exit", () => void setFullscreen(false)],
])
  document.getElementById(id).onclick = () => {
    closeFullscreenMenu();
    action();
  };
document.addEventListener("contextmenu", (event) => event.preventDefault());
function viewportResized() {
  scheduleSurface();
  if (fitPending) scheduleFit();
}
window.addEventListener("resize", viewportResized);
window.visualViewport?.addEventListener("resize", viewportResized);
window.addEventListener("blur", closeFullscreenMenu);
window.addEventListener("focus", () => {
  scheduleSurface();
  if (fitPending) scheduleFit();
});
document.addEventListener("visibilitychange", () => {
  if (document.hidden) {
    cancelAnimationFrame(frame);
    syncSurface();
  } else scheduleSurface();
});
const observer = new ResizeObserver(scheduleSurface);
observer.observe(surface);
observer.observe(document.getElementById("fullscreen-controls"));
const statusTimer =
  invoke &&
  setInterval(() => {
    if (!document.hidden) void refreshStatus();
  }, 1000);
window.addEventListener("beforeunload", () => {
  cancelAnimationFrame(frame);
  clearTimeout(fitTimer);
  clearInterval(statusTimer);
  observer.disconnect();
});
(async () => {
  if (!invoke) {
    statusLabel.textContent = "请在桌面应用中打开";
    return;
  }
  try {
    await window.__TAURI__.event.listen(
      "rdp-detached-ready",
      () => void refreshStatus(),
    );
    await refreshStatus();
  } catch (error) {
    statusLabel.textContent = String(error);
  }
})();
