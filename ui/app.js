"use strict";
const $ = (id) => document.getElementById(id);
const api = window.__TAURI__,
  invoke = api?.core?.invoke,
  form = $("editor"),
  fields = form.elements;
const advancedDefaults = {
  redirect_clipboard: true,
  redirect_drives: true,
  redirect_printers: false,
  redirect_smart_cards: false,
  scale_percent: 100,
  color_depth: 32,
};
const newProfileAdvancedDefaults = { ...advancedDefaults, color_depth: 16 };
const defaultResolution = { default_width: 1366, default_height: 768 };
const sshDefaults = { port: 22, username: "", identity_file: "", certificate_file: "" };
let config = {
  ...defaultResolution,
  profiles: [],
  ssh_profiles: {},
  groups: [],
  default_id: null,
  close_to_tray: true,
  minimize_to_tray: false,
  silent_start: true,
  view_mode: "list",
  sidebar_width: 225,
  open_shortcut: "Alt+Shift+R",
  panel_shortcut_enabled: true,
};
let configRevision = null;
let active = null,
  editorProfileSnapshot = null,
  selectedGroup = "all",
  dirty = false,
  saving = false,
  canSave = false,
  platform = false,
  connecting = false,
  reconnecting = false,
  queuedConnection = null,
  groupEdit = null,
  savedPasswordIds = new Set(),
  savedSshPasswordIds = new Set(),
  workspaceReady = false,
  workspaceQueue = Promise.resolve(),
  restoreRunning = false,
  windowShown = false,
  restoreAttempted = new Set();
let sessions = [],
  currentSession = null,
  sessionVisible = false,
  dialogOpening = false,
  windowSuspended = true,
  viewRevision = 0,
  surfaceQueue = Promise.resolve(),
  surfaceFrame = 0,
  fullscreen = false,
  statusPolling = false,
  fitSession = null,
  fitTimer = 0,
  syncPolling = false;
let batchSelecting = false;
const batchSelection = new Set();
const closingSessions = new Set();
function make(tag, text, className) {
  const element = document.createElement(tag);
  if (text) element.textContent = text;
  if (className) element.className = className;
  return element;
}
function rdpIcon(variant) {
  const icon = make("span", "RDP", `rdp-icon ${variant}`);
  icon.setAttribute("aria-hidden", "true");
  return icon;
}
function actionIcon(name) {
  const icon = document.createElementNS("http://www.w3.org/2000/svg", "svg"),
    use = document.createElementNS("http://www.w3.org/2000/svg", "use");
  icon.classList.add("icon");
  icon.setAttribute("aria-hidden", "true");
  use.setAttribute("href", `#icon-${name}`);
  icon.append(use);
  return icon;
}
function normalize(value) {
  return {
    ...config,
    ...value,
    profiles: value.profiles ?? [],
    ssh_profiles: value.ssh_profiles ?? {},
    groups: value.groups ?? [],
    default_width: value.default_width ?? defaultResolution.default_width,
    default_height: value.default_height ?? defaultResolution.default_height,
    open_shortcut: value.open_shortcut || "Alt+Shift+R",
    view_mode: value.view_mode === "grid" ? "grid" : "list",
    sidebar_width: Number.isFinite(value.sidebar_width)
      ? Math.min(620, Math.max(130, value.sidebar_width)) : 225,
  };
}
function announce(message, error = false) {
  const element = $("status");
  element.textContent = String(message);
  element.hidden = false;
  element.dataset.tone = error ? "error" : "info";
}
function enqueueSurface(action) {
  const result = surfaceQueue.then(action);
  surfaceQueue = result.catch((error) => announce(error, true));
  return result;
}
function surfaceBounds() {
  const rect = $("embedded-surface").getBoundingClientRect();
  const scale = window.devicePixelRatio || 1;
  const left = Math.round(Math.max(0, rect.left) * scale);
  const top = Math.round(Math.max(0, rect.top) * scale);
  const right = Math.round(Math.min(window.innerWidth, rect.right) * scale);
  const bottom = Math.round(Math.min(window.innerHeight, rect.bottom) * scale);
  if (right <= left || bottom <= top) return null;
  return {
    x: left,
    y: top,
    width: right - left,
    height: bottom - top,
  };
}
function overlayBounds() {
  const rect = $("fullscreen-controls").getBoundingClientRect();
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
  $("fullscreen-menu").hidden = true;
  $("fullscreen-menu-toggle").setAttribute("aria-expanded", "false");
  scheduleSurface();
}
function shouldPresent() {
  return (
    sessionVisible &&
    sessions.some(
      (session) =>
        session.id === currentSession &&
        session.live &&
        !session.detached &&
        !closingSessions.has(session.id) &&
        session.state !== "disconnected",
    ) &&
    !dialogOpening &&
    !windowSuspended &&
    !document.querySelector("dialog[open]") &&
    !document.hidden
  );
}
function sameIdentity(left, right) {
  return (
    left &&
    right &&
    ["host", "port", "user", "domain"].every(
      (key) => (left[key] ?? "") === (right[key] ?? ""),
    )
  );
}
function persistWorkspace() {
  if (!workspaceReady || !invoke) return;
  const sessionIds = sessions
    .filter((session) =>
      sameIdentity(
        session.profile,
        config.profiles.find((p) => p.id === session.id),
      ),
    )
    .map((session) => session.id);
  const workspace = {
    selected_group: selectedGroup,
    session_ids: sessionIds,
    active_session: sessionIds.includes(currentSession) ? currentSession : null,
    show_sessions: sessionVisible && sessionIds.length > 0,
  };
  workspaceQueue = workspaceQueue
    .catch(() => {})
    .then(() => invoke("save_workspace", { workspace }))
    .catch((error) => announce(error, true));
}
function syncSurface() {
  if (!invoke || (!sessions.length && !connecting)) {
    $("fullscreen-controls").hidden = true;
    return Promise.resolve();
  }
  return enqueueSurface(async () => {
    const bounds = shouldPresent() ? surfaceBounds() : null;
    const controls = $("fullscreen-controls");
    controls.hidden = !(fullscreen && bounds);
    if (controls.hidden) {
      $("fullscreen-menu").hidden = true;
      $("fullscreen-menu-toggle").setAttribute("aria-expanded", "false");
    }
    const overlay = !controls.hidden ? overlayBounds() : null;
    await invoke("present_embedded", {
      id: bounds ? currentSession : null,
      bounds,
      ...(overlay && { overlay }),
    });
  });
}
function scheduleSurface() {
  cancelAnimationFrame(surfaceFrame);
  surfaceFrame = requestAnimationFrame(() => {
    surfaceFrame = 0;
    void syncSurface().catch(() => {});
  });
}
async function openDialog(id) {
  dialogOpening = true;
  try {
    await syncSurface();
    $(id).showModal();
  } catch (error) {
    announce(error, true);
  } finally {
    dialogOpening = false;
  }
}
function confirmAction(message) {
  return new Promise(async (resolve) => {
    const dialog = $("confirm-dialog");
    $("confirm-message").textContent = message;
    let accepted = false;
    const accept = () => {
      accepted = true;
      dialog.close();
    };
    const close = () => {
      dialog.removeEventListener("close", close);
      $("confirm-accept").removeEventListener("click", accept);
      resolve(accepted);
    };
    $("confirm-accept").addEventListener("click", accept);
    dialog.addEventListener("close", close);
    await openDialog("confirm-dialog");
    if (!dialog.open) {
      dialog.removeEventListener("close", close);
      $("confirm-accept").removeEventListener("click", accept);
      resolve(false);
    }
  });
}
let sortDrag = null;
let suppressSortClick = false;
function clearSortFeedback() {
  document.querySelectorAll(".sort-before, .sort-after, .sort-dragging")
    .forEach((item) => item.classList.remove("sort-before", "sort-after", "sort-dragging"));
}
function finishSort(event, cancelled = false) {
  const drag = sortDrag;
  if (!drag || (event && event.pointerId !== drag.pointerId)) return;
  sortDrag = null;
  if (drag.capture.hasPointerCapture(drag.pointerId))
    drag.capture.releasePointerCapture(drag.pointerId);
  const target = drag.target;
  clearSortFeedback();
  if (drag.moved) {
    suppressSortClick = true;
    setTimeout(() => { suppressSortClick = false; }, 0);
  }
  if (cancelled || !drag.moved || !target || !drag.row.isConnected ||
      !target.row.isConnected || !canSave || saving) return;
  const rows = [...drag.row.parentElement.children].filter(
    (item) => item.dataset.sortScope === drag.scope,
  );
  const ids = rows.map((item) => item.dataset.sortId);
  const source = ids.indexOf(drag.row.dataset.sortId);
  const destination = ids.indexOf(target.row.dataset.sortId);
  if (source < 0 || destination < 0 || source === destination) return;
  const orderedIds = [...ids];
  orderedIds.splice(source, 1);
  orderedIds.splice(destination - (source < destination ? 1 : 0) + (target.before ? 0 : 1), 0, ids[source]);
  if (orderedIds.every((id, index) => id === ids[index])) return;
  const key = drag.scope === "groups" ? "groups" : "profiles";
  const items = config[key], visibleIds = new Set(ids);
  const visibleItems = items.filter((item) => visibleIds.has(item.id));
  if (visibleItems.length !== ids.length ||
      visibleItems.some((item, index) => item.id !== ids[index])) return;
  const byId = new Map(visibleItems.map((item) => [item.id, item]));
  let index = 0;
  void update(key, items.map((item) =>
    visibleIds.has(item.id) ? byId.get(orderedIds[index++]) : item,
  ));
}
function beginSort(event, row, scope) {
  if (event.button !== 0 || !event.isPrimary || !canSave || saving || sortDrag) return;
  const capture = event.currentTarget;
  sortDrag = { row, scope, capture, pointerId: event.pointerId,
    x: event.clientX, y: event.clientY, moved: false, target: null };
  capture.setPointerCapture(event.pointerId);
}
function moveSort(event) {
  const drag = sortDrag;
  if (!drag || event.pointerId !== drag.pointerId) return;
  if (!drag.moved && Math.hypot(event.clientX - drag.x, event.clientY - drag.y) < 5) return;
  drag.moved = true;
  event.preventDefault();
  clearSortFeedback();
  drag.row.classList.add("sort-dragging");
  const row = document.elementFromPoint(event.clientX, event.clientY)?.closest("[data-sort-id]");
  if (!row || row === drag.row || row.dataset.sortScope !== drag.scope ||
      row.parentElement !== drag.row.parentElement) {
    drag.target = null;
    return;
  }
  const rect = row.getBoundingClientRect();
  const horizontal = row.parentElement.id === "profiles" && config.view_mode === "grid";
  const before = horizontal ? event.clientX < rect.left + rect.width / 2 :
    event.clientY < rect.top + rect.height / 2;
  row.classList.add(before ? "sort-before" : "sort-after");
  drag.target = { row, before };
}
document.addEventListener("pointermove", moveSort);
document.addEventListener("pointerup", (event) => { moveSort(event); finishSort(event); });
document.addEventListener("pointercancel", (event) => finishSort(event, true));
document.addEventListener("lostpointercapture", (event) => finishSort(event, true));
document.addEventListener("click", (event) => {
  if (!suppressSortClick) return;
  suppressSortClick = false;
  event.preventDefault();
  event.stopImmediatePropagation();
}, true);
document.addEventListener("keydown", (event) => {
  if (event.key === "Escape" && sortDrag) finishSort(null, true);
});
window.addEventListener("blur", () => finishSort(null, true));
function sortHandle(row, id, scope, label) {
  row.dataset.sortId = id;
  row.dataset.sortScope = scope;
  const grip = make("button", null, "sort-handle");
  grip.type = "button";
  grip.dataset.sortHandle = "";
  grip.disabled = !canSave || saving;
  grip.title = `拖动排序 ${label}`;
  grip.setAttribute("aria-label", grip.title);
  grip.append(actionIcon("grip"));
  grip.addEventListener("pointerdown", (event) => beginSort(event, row, scope));
  return grip;
}
function renderGroups() {
  const nav = $("groups");
  nav.replaceChildren();
  const entries = [
    { id: "all", name: "全部连接", count: config.profiles.length },
    {
      id: "ungrouped",
      name: "未分组",
      count: config.profiles.filter((p) => !p.group_id).length,
    },
    ...config.groups.map((group) => ({
      ...group,
      count: config.profiles.filter((p) => p.group_id === group.id).length,
    })),
  ];
  for (const group of entries) {
    const row = make("div", null, "group-row"),
      button = make("button", null, "group-button");
    button.type = "button";
    button.setAttribute("aria-current", String(group.id === selectedGroup));
    button.append(
      rdpIcon("group-icon"),
      make("span", group.name, "group-name"),
      make("span", String(group.count), "group-count"),
    );
    button.onclick = () => {
      selectedGroup = group.id;
      refresh();
      persistWorkspace();
    };
    row.append(button);
    if (!["all", "ungrouped"].includes(group.id)) {
      row.prepend(sortHandle(row, group.id, "groups", group.name));
      button.addEventListener("pointerdown", (event) => beginSort(event, row, "groups"));
      const rename = make("button", null, "group-action"),
        remove = make("button", null, "group-action");
      rename.type = remove.type = "button";
      rename.append(actionIcon("edit"));
      remove.append(actionIcon("delete"));
      rename.title = "重命名分组";
      remove.title = "删除分组";
      rename.setAttribute("aria-label", `重命名分组 ${group.name}`);
      remove.setAttribute("aria-label", `删除分组 ${group.name}`);
      rename.onclick = () => editGroup(group);
      remove.onclick = () => deleteGroup(group);
      row.append(rename, remove);
    }
    nav.append(row);
  }
}
function groupName() {
  return selectedGroup === "all"
    ? "全部连接"
    : selectedGroup === "ungrouped"
      ? "未分组"
      : (config.groups.find((g) => g.id === selectedGroup)?.name ?? "全部连接");
}
function matchesSelectedGroup(profile) {
  return selectedGroup === "all" ||
    (profile.group_id || "ungrouped") === selectedGroup;
}
function profileEndpoint(profile) {
  const host = profile.host.includes(":") && !profile.host.startsWith("[")
    ? `[${profile.host}]`
    : profile.host;
  return `${host}:${profile.port}`;
}
async function openMstsc(profile) {
  const { redirect_clipboard, redirect_drives } = { ...advancedDefaults, ...profile.advanced };
  const resources = [
    redirect_clipboard && "剪贴板",
    redirect_drives && "本地磁盘",
  ].filter(Boolean);
  announce(resources.length
    ? `正在打开 Windows 远程桌面连接。若出现安全提示，请核对目标后勾选${resources.join("和")}。`
    : "正在打开 Windows 远程桌面连接…");
  try {
    await invoke("open_mstsc", { profile });
  } catch (error) {
    announce(error, true);
  }
}
async function openSsh(id) {
  try {
    await invoke("open_ssh", { id });
    announce("已打开 SSH 终端。");
  } catch (error) {
    announce(error, true);
  }
}
function renderProfiles() {
  const list = $("profiles");
  list.replaceChildren();
  list.className = config.view_mode;
  const profiles = config.profiles.filter(matchesSelectedGroup);
  const visibleIds = new Set(profiles.map((profile) => profile.id));
  for (const id of batchSelection) if (!visibleIds.has(id)) batchSelection.delete(id);
  $("batch-controls").hidden = !batchSelecting;
  $("batch-delete").hidden = batchSelecting;
  $("batch-delete").disabled = !canSave || saving || !profiles.length;
  $("batch-select-all").disabled = saving || !profiles.length;
  $("batch-delete-confirm").disabled = saving || !canSave || !batchSelection.size;
  $("batch-selection-count").textContent = `已选择 ${batchSelection.size} 项`;
  $("group-title").textContent = groupName();
  $("connection-count").textContent = `${profiles.length} 个连接`;
  $("view-list").setAttribute(
    "aria-pressed",
    String(config.view_mode === "list"),
  );
  $("view-grid").setAttribute(
    "aria-pressed",
    String(config.view_mode === "grid"),
  );
  if (!profiles.length) {
    const empty = make("div", null, "empty");
    empty.append(
      rdpIcon("empty-icon"),
      make("strong", "暂无连接"),
      make("p", "新建连接后即可从这里快速访问。", "muted"),
    );
    list.append(empty);
    return;
  }
  for (const p of profiles) {
    const card = make("div", null, "profile"),
      icon = rdpIcon("profile-icon"),
      info = make("div", null, "profile-info"),
      title = make("div", null, "profile-title"),
      actions = make("div", null, "profile-actions");
    title.append(make("strong", p.name));
    if (p.id === config.default_id) title.append(make("span", "默认", "pill"));
    info.append(title, make("span", profileEndpoint(p), "profile-address"));
    const connectButton = make("button", null, "profile-connect icon-button"),
      mstscButton = make("button", null, "soft icon-button"),
      sshButton = make("button", null, "soft icon-button"),
      edit = make("button", null, "soft icon-button"),
      remove = make("button", null, "danger icon-button");
    connectButton.type = mstscButton.type = sshButton.type = edit.type = remove.type = "button";
    connectButton.title = "连接";
    mstscButton.title = "使用 MSTSC 打开";
    sshButton.title = "SSH 连接";
    edit.title = "编辑";
    connectButton.setAttribute("aria-label", `连接 ${p.name}`);
    mstscButton.setAttribute("aria-label", `${mstscButton.title} ${p.name}`);
    sshButton.setAttribute("aria-label", `${sshButton.title} ${p.name}`);
    edit.setAttribute("aria-label", `编辑 ${p.name}`);
    remove.title = "删除";
    remove.setAttribute("aria-label", `删除 ${p.name}`);
    connectButton.append(actionIcon("connect"));
    mstscButton.append(actionIcon("mstsc"));
    sshButton.append(actionIcon("ssh"));
    edit.append(actionIcon("edit"));
    remove.append(actionIcon("delete"));
    connectButton.disabled = !platform || connecting;
    mstscButton.disabled = sshButton.disabled = !platform;
    edit.disabled = remove.disabled = !canSave || saving;
    connectButton.onclick = () => connect(p);
    mstscButton.onclick = () => void openMstsc(p);
    sshButton.onclick = () => void openSsh(p.id);
    edit.onclick = () => showProfile(p);
    remove.onclick = () => void deleteProfiles([p.id]);
    actions.append(connectButton, mstscButton, sshButton, edit, remove);
    if (batchSelecting) {
      const checkbox = make("input", null, "batch-checkbox");
      checkbox.type = "checkbox";
      checkbox.checked = batchSelection.has(p.id);
      checkbox.setAttribute("aria-label", `选择 ${p.name}`);
      checkbox.onchange = () => {
        if (checkbox.checked) batchSelection.add(p.id);
        else batchSelection.delete(p.id);
        $("batch-selection-count").textContent = `已选择 ${batchSelection.size} 项`;
        $("batch-delete-confirm").disabled = !batchSelection.size || saving || !canSave;
      };
      card.append(checkbox);
    }
    card.append(
      sortHandle(card, p.id, `profiles:${selectedGroup}`, p.name),
      icon,
      info,
      actions,
    );
    list.append(card);
  }
}
function settings(resetResolution = false) {
  for (const [id, key] of [
    ["close-to-tray", "close_to_tray"],
    ["minimize-to-tray", "minimize_to_tray"],
    ["silent-start", "silent_start"],
    ["panel-shortcut-enabled", "panel_shortcut_enabled"],
  ]) {
    $(id).checked = Boolean(config[key]);
    $(id).disabled = !canSave || saving;
  }
  $("open-shortcut").value = config.open_shortcut;
  for (const id of ["open-shortcut", "save-shortcut"])
    $(id).disabled = !canSave || saving || !config.panel_shortcut_enabled;
  if (resetResolution || !$("settings-dialog").open) {
    $("default-width").value = config.default_width;
    $("default-height").value = config.default_height;
  }
  for (const id of ["default-width", "default-height", "save-default-resolution"])
    $(id).disabled = !canSave || saving;
  $("shortcut-label").textContent = config.panel_shortcut_enabled
    ? config.open_shortcut.replaceAll("+", " + ")
    : "已停用";
}
function refresh() {
  document.documentElement.style.setProperty("--sidebar-width", `${config.sidebar_width}px`);
  renderGroups();
  renderProfiles();
  renderSessionList();
  const exists = config.profiles.some((p) => p.id === active);
  $("default-mark").hidden = !(exists && active === config.default_id);
  $("set-default").disabled =
    !canSave || saving || !exists || active === config.default_id;
  $("delete").disabled = !canSave || saving || !exists;
  $("save").disabled = !canSave || saving;
  $("connect").disabled = !platform || saving || connecting || reconnecting;
  $("save-connect").disabled = $("save").disabled || $("connect").disabled;
  $("group-new").disabled = !canSave || saving;
  fields.width.placeholder = config.default_width;
  fields.height.placeholder = config.default_height;
  $("resolution-hint").textContent =
    `宽度和高度同时留空时，使用默认分辨率 ${config.default_width} × ${config.default_height}。`;
  settings();
}
function reconcileSessions() {
  const invalid = sessions.filter(
    (session) =>
      !sameIdentity(
        session.profile,
        config.profiles.find((p) => p.id === session.id),
      ) && session.saved,
  );
  sessions = sessions.filter((session) => !invalid.includes(session));
  for (const session of sessions) {
    const savedProfile = config.profiles.find((p) => p.id === session.id);
    if (sameIdentity(session.profile, savedProfile)) {
      session.saved = true;
      session.name = savedProfile.name;
      session.profile = { ...savedProfile };
    }
  }
  for (const session of invalid) {
    restoreAttempted.delete(session.id);
    if (session.live)
      void enqueueSurface(() =>
        invoke("disconnect_embedded", { id: session.id }),
      ).catch(() => {});
  }
  if (!sessions.some((session) => session.id === currentSession))
    currentSession = sessions.at(-1)?.id ?? null;
  if (!currentSession && sessionVisible) void showSessionView(false);
  renderSessions();
  scheduleSurface();
  persistWorkspace();
}
async function save(next, activate, credential, credentials) {
  if (saving || !canSave) return false;
  saving = true;
  refresh();
  try {
    const args = { config: next };
    if (configRevision !== null) args.expectedRevision = configRevision;
    if (credential) args.credential = credential;
    if (credentials) args.credentials = credentials;
    const previousConfig = config;
    config = normalize(await invoke("save_config", args));
    if (configRevision !== null) configRevision += 1;
    for (const previous of previousConfig.profiles) {
      const current = config.profiles.find((p) => p.id === previous.id);
      if (!sameIdentity(previous, current))
        savedPasswordIds.delete(previous.id);
      const previousSsh = previousConfig.ssh_profiles[previous.id] ?? sshDefaults;
      const currentSsh = config.ssh_profiles[previous.id] ?? sshDefaults;
      if (!current || current.host !== previous.host || currentSsh.port !== previousSsh.port ||
          (currentSsh.username || current.user) !== (previousSsh.username || previous.user))
        savedSshPasswordIds.delete(previous.id);
    }
    for (const edit of [...(credential ? [credential] : []), ...(credentials ?? [])]) {
      const savedIds = edit.kind === "ssh" ? savedSshPasswordIds : savedPasswordIds;
      if (edit.action === "set") savedIds.add(edit.id);
      if (edit.action === "remove") savedIds.delete(edit.id);
    }
    reconcileSessions();
    if (activate !== undefined) active = activate;
    announce("已保存本地配置。");
    return true;
  } catch (error) {
    if (error === "CONFIG_CHANGED") {
      try {
        applyStatus(await invoke("status"));
        reconcileSessions();
      } catch (refreshError) {
        announce(refreshError, true);
        return false;
      }
      announce("配置已由其他操作更新。请检查当前内容后再次保存。", true);
    } else {
      announce(error, true);
    }
    return false;
  } finally {
    saving = false;
    refresh();
  }
}
function update(key, value) {
  return save({ ...config, [key]: value });
}
function sidebarWidth(width) {
  return Math.round(Math.min(620, Math.max(130, Math.min(width, Math.max(130, window.innerWidth - 320)))));
}
for (const separator of document.querySelectorAll(".sidebar-resizer")) {
  let resize = null;
  separator.addEventListener("pointerdown", (event) => {
    if (event.button !== 0 || !event.isPrimary || !canSave || saving) return;
    resize = { pointerId: event.pointerId, previous: config.sidebar_width };
    separator.setPointerCapture(event.pointerId);
    event.preventDefault();
  });
  separator.addEventListener("pointermove", (event) => {
    if (!resize || event.pointerId !== resize.pointerId) return;
    const width = sidebarWidth(event.clientX - separator.parentElement.getBoundingClientRect().left);
    document.documentElement.style.setProperty("--sidebar-width", `${width}px`);
    scheduleSurface();
  });
  const finish = (event, cancelled = false) => {
    if (!resize || (event && event.pointerId !== resize.pointerId)) return;
    const previous = resize.previous;
    const pointerId = resize.pointerId;
    resize = null;
    if (separator.hasPointerCapture(pointerId)) separator.releasePointerCapture(pointerId);
    const width = parseFloat(document.documentElement.style.getPropertyValue("--sidebar-width"));
    if (cancelled || !canSave || saving || width === previous) {
      document.documentElement.style.setProperty("--sidebar-width", `${config.sidebar_width}px`);
      scheduleSurface();
    } else void update("sidebar_width", width);
  };
  separator.addEventListener("pointerup", (event) => finish(event));
  separator.addEventListener("pointercancel", (event) => finish(event, true));
  separator.addEventListener("lostpointercapture", (event) => finish(event, true));
  separator.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && resize) { finish(null, true); return; }
    if (!["ArrowLeft", "ArrowRight"].includes(event.key) || !canSave || saving) return;
    event.preventDefault();
    const width = sidebarWidth(separator.getBoundingClientRect().left - separator.parentElement.getBoundingClientRect().left + (event.key === "ArrowLeft" ? -10 : 10));
    if (width !== config.sidebar_width) void update("sidebar_width", width);
  });
  window.addEventListener("blur", () => finish(null, true));
}
function connectionEditSnapshot(id) {
  return JSON.stringify([
    config.profiles.find((profile) => profile.id === id),
    config.ssh_profiles[id] ?? sshDefaults,
    savedPasswordIds.has(id),
    savedSshPasswordIds.has(id),
  ]);
}
async function showProfile(profile) {
  if (
    dirty &&
    $("editor-dialog").open &&
    !(await confirmAction("当前有未保存的改动，仍要切换吗？"))
  )
    return;
  if (profile) {
    const id = profile.id;
    profile = config.profiles.find((item) => item.id === id);
    if (!profile) {
      announce("此连接已删除。", true);
      return;
    }
  }
  active = profile?.id ?? null;
  editorProfileSnapshot = active ? connectionEditSnapshot(active) : null;
  form.reset();
  $("ssh-settings").open = false;
  for (const name of [
    "name",
    "host",
    "port",
    "user",
    "domain",
    "width",
    "height",
  ]) {
    const fallback = { port: 3389 };
    fields[name].value = profile?.[name] ?? fallback[name] ?? "";
  }
  const defaults = profile ? advancedDefaults : newProfileAdvancedDefaults;
  for (const [key, fallback] of Object.entries(defaults)) {
    const value = profile?.advanced?.[key] ?? fallback;
    if (typeof fallback === "boolean") fields[key].checked = value;
    else fields[key].value = value;
  }
  fields.group_id.replaceChildren(
    new Option("未分组", ""),
    ...config.groups.map((group) => new Option(group.name, group.id)),
  );
  fields.group_id.value =
    profile?.group_id ??
    (config.groups.some((g) => g.id === selectedGroup) ? selectedGroup : "");
  const hasCredential = Boolean(profile && savedPasswordIds.has(profile.id));
  $("credential-hint").textContent = hasCredential
    ? "留空会继续使用已保存的 RDP 密码。新密码可通过「保存并连接」更新。"
    : "请输入 RDP 密码并选择「保存并连接」，之后连接和重连会自动使用该密码。";
  $("forget-credential-label").hidden = !hasCredential;
  const ssh = profile && config.ssh_profiles[profile.id];
  for (const [key, fallback] of Object.entries(sshDefaults))
    fields[`ssh_${key}`].value = ssh?.[key] ?? fallback;
  const hasSshCredential = Boolean(profile && savedSshPasswordIds.has(profile.id));
  $("ssh-credential-hint").textContent = hasSshCredential
    ? "连接目标不变时，留空可保留已保存的密码。私钥或证书优先。"
    : "密码、私钥和证书均留空时，使用本机 SSH 默认身份。";
  $("forget-ssh-credential-label").hidden = !hasSshCredential;
  $("editor-title").textContent = profile ? "编辑连接" : "新建连接";
  dirty = false;
  refresh();
  if (!$("editor-dialog").open) await openDialog("editor-dialog");
}
function profile() {
  if (!form.reportValidity()) throw new Error("请检查连接参数。");
  const str = (key) => fields[key].value.trim(),
    num = (key) => (str(key) === "" ? null : Number(str(key))),
    width = num("width"),
    height = num("height");
  if ((width === null) !== (height === null))
    throw new Error("分辨率宽度和高度须同时填写。");
  const savedProfile = config.profiles.find((p) => p.id === active);
  const advanced = { ...savedProfile?.advanced };
  for (const [key, fallback] of Object.entries(advancedDefaults))
    advanced[key] = typeof fallback === "boolean" ? fields[key].checked : num(key);
  return {
    ...savedProfile,
    id: active ?? crypto.randomUUID(),
    name: str("name"),
    host: str("host"),
    port: num("port"),
    user: str("user"),
    domain: str("domain"),
    width,
    height,
    fullscreen: false,
    multimon: false,
    engine: "activex",
    group_id: str("group_id") || null,
    advanced,
  };
}
const collapsedSessionGroups = new Set();
function renderSessionList() {
  const search = $("session-search").value.trim().toLocaleLowerCase();
  const matches = (profile) =>
    `${profile.name} ${profileEndpoint(profile)}`.toLocaleLowerCase().includes(search);
  const sessionsById = new Map(sessions.map((session) => [session.id, session]));
  const profilesById = new Map(config.profiles.map((profile) => [profile.id, profile]));
  const entries = config.profiles.map((profile) => {
    const session = sessionsById.get(profile.id);
    return { profile, session: session && sameIdentity(session.profile, profile) ? session : null, saved: true };
  });
  for (const session of sessions) {
    if (!sameIdentity(session.profile, profilesById.get(session.id)))
      entries.push({ profile: session.profile, session, saved: false });
  }
  const groups = [
    ...config.groups.map((group) => ({ id: group.id, name: group.name })),
    { id: null, name: "未分组" },
  ];
  const groupIds = new Set(config.groups.map((group) => group.id));
  const list = $("session-list");
  list.replaceChildren();
  for (const group of groups) {
    const groupEntries = entries.filter(({ profile }) => {
      const groupId = groupIds.has(profile.group_id) ? profile.group_id : null;
      return groupId === group.id && matches(profile);
    });
    if (search && !groupEntries.length) continue;
    const section = make("section", null, "session-group");
    const expanded = !collapsedSessionGroups.has(group.id);
    const heading = make("button", null, "session-list-heading");
    heading.type = "button";
    heading.setAttribute("aria-expanded", String(expanded));
    heading.append(make("span", expanded ? "▾" : "▸", "session-group-chevron"),
      make("span", group.name, "session-group-name"), make("span", String(groupEntries.length)));
    heading.onclick = () => {
      if (collapsedSessionGroups.has(group.id)) collapsedSessionGroups.delete(group.id);
      else collapsedSessionGroups.add(group.id);
      renderSessionList();
      [...list.querySelectorAll(".session-list-heading")].find((button) => button.dataset.groupId === (group.id ?? ""))?.focus();
    };
    heading.dataset.groupId = group.id ?? "";
    section.append(heading);
    const rows = make("div", null, "session-group-items");
    rows.hidden = !expanded;
    for (const { profile, session, saved } of groupEntries) {
      const online = session?.live && session.state !== "disconnected";
      const button = make("button", null, "session-list-item");
      button.type = "button";
      button.setAttribute("aria-current", String(Boolean(session && session.id === currentSession)));
      button.disabled = !platform || closingSessions.has(profile.id) || (!online && (connecting || reconnecting));
      const details = make("span", null, "session-list-details");
      details.append(make("strong", profile.name), make("small", online
        ? session.detached ? "独立窗口" : session.state === "connecting" ? "正在连接" : "已连接"
        : session?.state === "disconnected" ? "已断开" : "待连接"));
      if (!online) {
        const endpoint = profileEndpoint(profile);
        details.append(make("small", endpoint, "session-list-address"));
        button.title = endpoint;
      }
      button.append(rdpIcon("group-icon"), details,
        make("span", null, `session-dot ${online ? "online" : "offline"}`));
      button.onclick = () => online ? void selectSession(session) : void connect(profile);
      const row = make("div", null, "session-list-row");
      if (saved) row.append(sortHandle(row, profile.id, `session:${group.id}:${search}`, profile.name));
      row.append(button);
      if (session) {
        const close = make("button", null, "session-tab-close");
        close.type = "button";
        close.title = `关闭会话 ${session.name}`;
        close.setAttribute("aria-label", close.title);
        close.append(actionIcon("close"));
        close.disabled = connecting || reconnecting || closingSessions.has(session.id);
        close.onclick = () => void disconnectSession(session.id, document.activeElement === close);
        row.append(close);
      }
      rows.append(row);
    }
    if (!groupEntries.length) rows.append(make("p", "暂无连接", "session-list-empty"));
    section.append(rows);
    list.append(section);
  }
  if (!list.children.length) list.append(make("p", "没有匹配的连接", "session-list-empty"));
}
async function selectSession(session) {
  if (closingSessions.has(session.id)) return;
  if (currentSession !== session.id) showFullscreenResolutionProgress("");
  currentSession = session.id;
  renderSessions();
  scheduleSurface();
  if (fullscreen && !session.detached) requestFit(session.id);
  persistWorkspace();
  if (session.detached) {
    try {
      await invoke("detach_embedded", { id: session.id, name: session.name });
    } catch (error) {
      announce(error, true);
    }
  }
  void updateSessionStatus();
}
function cycleSession(direction) {
  const live = sessions.filter(
    (session) => session.live && session.state !== "disconnected",
  );
  if (!live.length) return;
  const index = live.findIndex((session) => session.id === currentSession);
  const next = index < 0 ? 0 : (index + direction + live.length) % live.length;
  if (live[next].id !== currentSession) void selectSession(live[next]);
}
function renderSessions() {
  const busy = connecting || reconnecting;
  const session = sessions.find((item) => item.id === currentSession);
  const closing = closingSessions.has(currentSession);
  $("disconnect-session").disabled = !session || busy || closing;
  $("session-open-mstsc").disabled = !platform || !session || closing;
  $("session-open-mstsc").onclick = () => {
    if (session) void openMstsc(session.profile);
  };
  const savedProfile = session?.saved && config.profiles.find((p) => p.id === session.id);
  const sshButton = $("session-open-ssh");
  sshButton.hidden = !savedProfile;
  sshButton.disabled = !platform || !savedProfile || closing;
  sshButton.setAttribute("aria-label", savedProfile ? `SSH 连接 ${savedProfile.name}` : "SSH 连接");
  sshButton.onclick = savedProfile ? () => void openSsh(savedProfile.id) : null;
  $("reconnect-session").disabled =
    !session ||
    session.detached ||
    session.state === "connecting" ||
    busy ||
    closing ||
    !platform;
  $("reconnect-session").title = session?.detached
    ? "请在独立窗口中重新连接"
    : "按当前窗口大小重新连接";
  $("detach-session").disabled =
    !session?.live ||
    session.state === "disconnected" ||
    busy ||
    closing;
  $("reattach-session").disabled = reconnecting || closing;
  $("detach-session").title = session?.detached
    ? "切换到独立窗口"
    : "在独立窗口中打开";
  $("detach-session").setAttribute("aria-label", $("detach-session").title);
  $("fullscreen-reconnect").disabled = $("reconnect-session").disabled;
  setResolutionPickerDisabled($("reconnect-session").disabled);
  $("fullscreen-detach").disabled = $("detach-session").disabled;
  $("fullscreen-detach").textContent = session?.detached
    ? "切换窗口"
    : "独立窗口";
  const liveCount = sessions.filter(
    (item) => item.live && item.state !== "disconnected",
  ).length;
  $("fullscreen-previous").disabled = $("fullscreen-next").disabled =
    liveCount < 2;
  $("fullscreen-session").disabled =
    reconnecting ||
    (!fullscreen &&
      (!session?.live || session.detached || session.state === "disconnected"));
  $("detached-actions").hidden = !session?.detached;
  if (!session) {
    showFullscreenResolutionProgress("");
    $("session-status").textContent = "待连接";
    $("embedded-message").textContent = "在左侧选择要连接的远程桌面。";
  } else if (session.detached) {
    $("embedded-message").textContent = "此会话在独立窗口中运行。";
  }
  $("sessions-return").hidden = !sessions.length && !config.profiles.length;
  $("sessions-return").textContent = sessions.length ? `远程会话 (${sessions.length})` : "远程会话";
  renderSessionList();
}
async function showSessionView(visible) {
  if (!visible && fullscreen) {
    await setFullscreen(false);
    if (fullscreen) return;
  }
  const revision = ++viewRevision;
  sessionVisible = visible;
  if (!visible) {
    try {
      await enqueueSurface(() =>
        invoke("present_embedded", { id: null, bounds: null }),
      );
    } catch {
      if (revision === viewRevision) sessionVisible = true;
      return;
    }
  }
  if (revision !== viewRevision) return;
  $("connections-view").hidden = visible;
  $("session-view").hidden = !visible;
  renderSessions();
  scheduleSurface();
  persistWorkspace();
  if (visible) {
    void updateSessionStatus();
    void restoreSessions();
  }
}
async function connectEmbedded(
  p,
  password,
  automatic = false,
  reconnect = false,
  { requestedSize = null, rememberResolution = false } = {},
) {
  if (connecting || reconnecting || closingSessions.has(p.id)) return;
  if (automatic && (!shouldRestore() || !savedPasswordIds.has(p.id))) return;
  if (!automatic && (windowSuspended || document.hidden)) return;
  if (
    !automatic &&
    document.querySelector("dialog[open]:not(#editor-dialog)")
  ) {
    announce("请先关闭当前弹窗。");
    return;
  }
  if (!automatic && !sessionVisible && !matchesSelectedGroup(p)) {
    selectedGroup = p.group_id || "ungrouped";
    refresh();
  }
  const existing = sessions.find((session) => session.id === p.id);
  if (
    existing?.live &&
    existing.state !== "disconnected" &&
    !reconnect &&
    sameIdentity(existing.profile, p)
  ) {
    currentSession = p.id;
    await showSessionView(true);
    if (existing.detached) await selectSession(existing);
    return;
  }
  connecting = true;
  $("back-connections").disabled = true;
  refresh();
  renderSessions();
  if (existing?.live) {
    try {
      await enqueueSurface(() =>
        invoke("disconnect_embedded", { id: existing.id }),
      );
      existing.live = false;
    } catch (error) {
      announce(error, true);
      connecting = false;
      $("back-connections").disabled = false;
      refresh();
      renderSessions();
      return;
    }
  }
  if (!automatic) {
    currentSession = existing?.id ?? currentSession;
    await showSessionView(true);
  }
  if (!automatic || currentSession === p.id) {
    const progress = requestedSize && formatReconnectProgress(requestedSize);
    showFullscreenResolutionProgress(progress);
    $("embedded-message").textContent = progress || "正在连接远程桌面…";
    $("session-status").textContent = progress || "正在连接";
  }
  try {
    await new Promise((resolve) => requestAnimationFrame(resolve));
    await enqueueSurface(async () => {
      if ((automatic && !shouldRestore()) || windowSuspended || document.hidden)
        throw new Error("连接已暂停。");
      const bounds = surfaceBounds();
      if (!bounds) throw new Error("远程桌面区域不可用。");
      const args = {
        profile: {
          ...p,
          width: p.width ?? null,
          height: p.height ?? null,
          ...requestedSize,
          engine: "activex",
          fullscreen: false,
          multimon: false,
          advanced: { ...advancedDefaults, ...p.advanced },
        },
        bounds,
      };
      if (password) args.password = password;
      if (automatic) args.savedOnly = true;
      const id = await invoke("connect_embedded", args);
      const restored = sessions.find((session) => session.id === id);
      const session = {
        id,
        name: p.name,
        profile: { ...p },
        live: true,
        detached: false,
        state: "connecting",
        started: performance.now(),
        reconnectSize: requestedSize,
        saved: sameIdentity(
          p,
          config.profiles.find((item) => item.id === id),
        ),
      };
      if (restored) Object.assign(restored, session);
      else sessions.push(session);
      if (!automatic) currentSession = id;
      const visibleBounds = shouldPresent() ? surfaceBounds() : null;
      try {
        await invoke("present_embedded", {
          id: visibleBounds ? currentSession : null,
          bounds: visibleBounds,
        });
      } catch (error) {
        announce(error, true);
      }
      if (rememberResolution && session.saved)
        await saveSelectedResolution(id, requestedSize);
    });
    renderSessions();
    persistWorkspace();
  } catch (error) {
    if (automatic && !shouldRestore()) restoreAttempted.delete(p.id);
    if (!automatic || currentSession === p.id) {
      showFullscreenResolutionProgress("");
      $("session-status").textContent = "连接失败";
      $("embedded-message").textContent = "连接未建立，请重新连接。";
    }
    if (!automatic || shouldRestore()) announce(error, true);
    scheduleSurface();
  } finally {
    connecting = false;
    $("back-connections").disabled = false;
    refresh();
    renderSessions();
    if (currentSession) void updateSessionStatus();
    if (queuedConnection) {
      const requested = queuedConnection;
      queuedConnection = null;
      void connect(requested);
    } else if (!automatic) {
      void restoreSessions();
    }
  }
}
function shouldRestore() {
  return (
    platform &&
    sessionVisible &&
    !windowSuspended &&
    !document.hidden &&
    !dialogOpening &&
    !document.querySelector("dialog[open]")
  );
}
async function restoreSessions() {
  if (restoreRunning || connecting || reconnecting || !shouldRestore()) return;
  restoreRunning = true;
  try {
    for (const session of sessions) {
      if (connecting || reconnecting || !shouldRestore()) break;
      if (
        !sessions.includes(session) ||
        !sameIdentity(
          session.profile,
          config.profiles.find((p) => p.id === session.id),
        )
      )
        continue;
      if (
        session.live ||
        closingSessions.has(session.id) ||
        restoreAttempted.has(session.id) ||
        !savedPasswordIds.has(session.id)
      )
        continue;
      restoreAttempted.add(session.id);
      await connectEmbedded(session.profile, undefined, true);
    }
  } finally {
    restoreRunning = false;
  }
}
async function updateSessionStatus() {
  if (
    !sessionVisible ||
    connecting ||
    reconnecting ||
    document.hidden ||
    statusPolling ||
    !invoke
  )
    return;
  statusPolling = true;
  let changed = false;
  let viewportChanged = false;
  try {
    await Promise.all(
      sessions
        .filter((session) => session.live)
        .map(async (session) => {
          try {
            const started = session.started;
            const state = await invoke("embedded_status", { id: session.id });
            if (
              !sessions.includes(session) || connecting || reconnecting || session.started !== started
            )
              return;
            const initial =
              session.state === "connecting" &&
              performance.now() - session.started < 2000;
            const status =
              state === "disconnected" && initial ? "connecting" : state;
            if (session.state !== status) {
              if (
                session.id === currentSession &&
                (session.state === "disconnected" || status === "disconnected")
              )
                viewportChanged = true;
              session.state = status;
              changed = true;
            }
          } catch {
            // A session can close while its status request is pending.
          }
        }),
    );
    if (changed) renderSessions();
    if (viewportChanged) scheduleSurface();
    if (reconnecting) return;
    const session = sessions.find((item) => item.id === currentSession);
    if (!session) return;
    if (fitSession === session.id && session.state === "connected")
      scheduleFit();
    const status = session.live ? session.state : "offline";
    const progress = !session.detached && status === "connecting" && session.reconnectSize &&
      formatReconnectProgress(session.reconnectSize);
    showFullscreenResolutionProgress(progress);
    $("session-status").textContent = session.detached
      ? "独立窗口"
      : progress || ({
          connected: "已连接",
          connecting: "正在连接",
          disconnected: "已断开",
          offline: "未连接",
        }[status] ?? "状态不可用");
    $("embedded-message").textContent = session.detached
      ? "此会话在独立窗口中运行。"
      : progress || ({
          connected: "远程桌面已连接。",
          connecting: "正在连接远程桌面…",
          disconnected: "远程桌面连接已断开。",
          offline: "点击重新连接以恢复远程桌面。",
        }[status] ?? "远程桌面状态不可用。");
    const started = session.started;
    const size =
      status === "connected" && !session.detached
        ? await invoke("rdp_desktop_size", { id: session.id }).catch(() => null)
        : null;
    if (
      currentSession === session.id && !connecting && !reconnecting && session.started === started
    ) {
      for (const id of ["session-resolution", "fullscreen-resolution"]) {
        const label = $(id);
        label.hidden = !size;
        label.textContent = size ? formatDesktopSize(size) : "";
      }
    }
  } finally {
    statusPolling = false;
  }
}
async function connect(p) {
  if (!platform) return;
  if (connecting || reconnecting) {
    queuedConnection = p;
    return;
  }
  await connectEmbedded(p);
}
async function editGroup(group) {
  groupEdit = group?.id ?? null;
  $("group-dialog-title").textContent = group ? "重命名分组" : "新建分组";
  $("group-name").value = group?.name ?? "";
  await openDialog("group-dialog");
  $("group-name").focus();
}
async function deleteGroup(group) {
  if (!(await confirmAction(`删除分组“${group.name}”？组内连接将移至未分组。`)))
    return;
  const ok = await save({
    ...config,
    groups: config.groups.filter((g) => g.id !== group.id),
    profiles: config.profiles.map((p) =>
      p.group_id === group.id ? { ...p, group_id: null } : p,
    ),
  });
  if (ok && selectedGroup === group.id) {
    selectedGroup = "ungrouped";
    refresh();
    persistWorkspace();
  }
}
function applyStatus(status) {
  const settingsDraft = $("settings-dialog").open
    ? [
        "close-to-tray",
        "minimize-to-tray",
        "silent-start",
        "open-shortcut",
        "autostart",
      ].map((id) => ({ id, value: $(id).value, checked: $(id).checked }))
    : [];
  config = normalize(status.config);
  configRevision = Number.isSafeInteger(status.config_revision)
    ? status.config_revision
    : null;
  const appName = status.app_name === "rdp-quick" ? "rdp-quick" : "RDP快速连接";
  $("app-name").textContent = document.title = appName;
  savedPasswordIds = new Set(status.saved_password_ids ?? []);
  savedSshPasswordIds = new Set(status.saved_ssh_password_ids ?? []);
  canSave = !status.load_error;
  platform = Boolean(status.platform_supported);
  $("hide").disabled = !status.tray_ready;
  $("devtools").hidden = !status.dev_mode;
  $("autostart").disabled = typeof status.autostart !== "boolean";
  $("autostart").checked = status.autostart === true;
  const shortcuts = status.shortcuts ?? [];
  $("shortcut-status").textContent = shortcuts.length
    ? `已注册：${shortcuts.join("、")}`
    : "快捷键未注册；仍可从面板操作。";
  if (
    !["all", "ungrouped"].includes(selectedGroup) &&
    !config.groups.some((group) => group.id === selectedGroup)
  )
    selectedGroup = "all";
  refresh();
  for (const draft of settingsDraft) {
    $(draft.id).value = draft.value;
    $(draft.id).checked = draft.checked;
  }
}
async function refreshSyncStatus() {
  if (!invoke || syncPolling || document.hidden) return;
  syncPolling = true;
  try {
    const status = await invoke("rdp_sync_status");
    const time = status.last_synced_at ? new Date(status.last_synced_at) : null;
    const lastSync =
      time && !Number.isNaN(time.getTime())
        ? time.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })
        : null;
    $("sync-status").textContent = status.running
      ? "正在同步"
      : {
          AGENT_UNAVAILABLE: "等待 AI配置管理器",
          SYNC_NOT_CONFIGURED: "等待配置同步仓库",
        }[status.error_code] ||
        (status.error_code
          ? `同步失败 (${status.error_code})`
          : !status.registered || !status.enabled
            ? "同步未启用"
            : lastSync
              ? `上次同步 ${lastSync}`
              : "尚未同步");
    $("sync-now").disabled =
      !status.registered || !status.enabled || status.running;
    $("sync-status").title =
      status.auto_sync && status.manager_auto_sync
        ? "自动同步已启用"
        : "自动同步未启用";
  } catch {
    $("sync-status").textContent = "同步状态不可用";
    $("sync-now").disabled = true;
  } finally {
    syncPolling = false;
  }
}
$("sync-now").onclick = async () => {
  $("sync-now").disabled = true;
  $("sync-status").textContent = "正在同步";
  try {
    await invoke("rdp_sync_now");
  } catch {
    $("sync-status").textContent = "同步失败";
  } finally {
    void refreshSyncStatus();
  }
};
form.addEventListener("input", (event) => {
  dirty = true;
  for (const [passwordField, forgetField] of [
    ["password", "forget_credential"],
    ["ssh_password", "forget_ssh_credential"],
  ]) {
    if (event.target.name === passwordField && fields[passwordField].value)
      fields[forgetField].checked = false;
    if (event.target.name === forgetField && fields[forgetField].checked)
      fields[passwordField].value = "";
  }
});
form.addEventListener("invalid", (event) => {
  const sshSettings = $("ssh-settings");
  if (sshSettings.contains(event.target)) sshSettings.open = true;
}, true);
function clearEditorPasswords() {
  fields.password.value = fields.ssh_password.value = "";
}
form.addEventListener("submit", (event) => {
  event.preventDefault();
  try {
    const p = profile(),
      password = fields.password.value;
    const savedProfile = config.profiles.find((item) => item.id === p.id);
    if (savedProfile && !sameIdentity(p, savedProfile))
      p.id = crypto.randomUUID();
    clearEditorPasswords();
    dirty = false;
    $("editor-dialog").close();
    void connectEmbedded(p, password, false, Boolean(password));
  } catch (error) {
    announce(error.message, true);
  }
});
$("new").onclick = () => void showProfile(null);
async function saveEditor(connectAfterSave) {
  try {
    if (active && editorProfileSnapshot !== connectionEditSnapshot(active)) {
      announce("此连接已更新。请重新打开编辑窗口后再保存。", true);
      return;
    }
    const p = profile(),
      exists = config.profiles.some((item) => item.id === p.id),
      profiles = exists
        ? config.profiles.map((item) => (item.id === p.id ? p : item))
        : [...config.profiles, p];
    const ssh_profiles = {
      ...config.ssh_profiles,
      [p.id]: {
        port: fields.ssh_port.valueAsNumber,
        username: fields.ssh_username.value.trim(),
        identity_file: fields.ssh_identity_file.value,
        certificate_file: fields.ssh_certificate_file.value,
      },
    };
    const sshCredential = fields.ssh_password.value
      ? { kind: "ssh", action: "set", id: p.id, password: fields.ssh_password.value }
      : fields.forget_ssh_credential.checked
        ? { kind: "ssh", action: "remove", id: p.id }
        : undefined;
    if (
      await save(
        { ...config, profiles, ssh_profiles, default_id: config.default_id ?? p.id },
        p.id,
        fields.password.value
          ? { action: "set", id: p.id, password: fields.password.value }
          : fields.forget_credential.checked
            ? { action: "remove", id: p.id }
            : undefined,
        sshCredential ? [sshCredential] : undefined,
      )
    ) {
      dirty = false;
      clearEditorPasswords();
      $("editor-dialog").close();
      if (connectAfterSave) {
        const savedProfile = config.profiles.find((item) => item.id === p.id);
        if (savedProfile) await connectEmbedded(savedProfile, undefined, false, true);
      }
    }
  } catch (error) {
    announce(error.message, true);
  }
};
$("set-default").onclick = () => void update("default_id", active);
async function deleteProfiles(ids) {
  const selected = new Set(ids.filter((id) => config.profiles.some((p) => p.id === id)));
  if (!selected.size || !(await confirmAction(`删除所选的 ${selected.size} 条连接？`))) return false;
  const profiles = config.profiles.filter((p) => !selected.has(p.id));
  const ssh_profiles = { ...config.ssh_profiles };
  for (const id of selected) delete ssh_profiles[id];
  const deletingActive = selected.has(active);
  if (await save({ ...config, profiles, ssh_profiles,
    default_id: selected.has(config.default_id) ? (profiles[0]?.id ?? null) : config.default_id,
  }, deletingActive ? null : undefined)) {
    batchSelection.clear();
    batchSelecting = false;
    refresh();
    if (deletingActive && $("editor-dialog").open) {
      clearEditorPasswords();
      $("editor-dialog").close();
      dirty = false;
    }
    return true;
  }
  return false;
}
$("delete").onclick = () => { if (active) void deleteProfiles([active]); };
$("batch-delete").onclick = () => { batchSelecting = true; batchSelection.clear(); refresh(); };
$("batch-delete-cancel").onclick = () => { batchSelecting = false; batchSelection.clear(); refresh(); };
$("batch-select-all").onclick = () => {
  for (const card of $("profiles").querySelectorAll("[data-sort-id]"))
    batchSelection.add(card.dataset.sortId);
  renderProfiles();
};
$("batch-delete-confirm").onclick = () => void deleteProfiles([...batchSelection]);
$("group-new").onclick = () => void editGroup(null);
$("group-form").onsubmit = async (event) => {
  event.preventDefault();
  const name = $("group-name").value.trim();
  if (!name) return;
  const groups = groupEdit
    ? config.groups.map((g) => (g.id === groupEdit ? { ...g, name } : g))
    : [...config.groups, { id: crypto.randomUUID(), name }];
  if (await save({ ...config, groups })) $("group-dialog").close();
};
for (const [id, mode] of [
  ["view-list", "list"],
  ["view-grid", "grid"],
])
  $(id).onclick = () => {
    if (config.view_mode !== mode) void update("view_mode", mode);
  };
for (const [id, key] of [
  ["close-to-tray", "close_to_tray"],
  ["minimize-to-tray", "minimize_to_tray"],
  ["silent-start", "silent_start"],
  ["panel-shortcut-enabled", "panel_shortcut_enabled"],
])
  $(id).onchange = (event) => void update(key, event.target.checked);
$("open-shortcut").addEventListener("keydown", (event) => {
  const modifiers = [];
  if (event.ctrlKey) modifiers.push("Ctrl");
  if (event.altKey) modifiers.push("Alt");
  if (event.shiftKey) modifiers.push("Shift");
  if (event.metaKey) modifiers.push("Super");
  let key = null;
  if (/^Key[A-Z]$/.test(event.code)) key = event.code.slice(3);
  else if (/^Digit[0-9]$/.test(event.code)) key = event.code.slice(5);
  else if (/^F([1-9]|1[0-9]|2[0-4])$/.test(event.code)) key = event.code;
  else if (
    [
      "Space",
      "Enter",
      "Escape",
      "Backspace",
      "Delete",
      "Insert",
      "Home",
      "End",
      "PageUp",
      "PageDown",
      "ArrowUp",
      "ArrowDown",
      "ArrowLeft",
      "ArrowRight",
    ].includes(event.code)
  )
    key = event.code.replace("Arrow", "");
  if (!modifiers.length || !key) return;
  event.preventDefault();
  event.stopPropagation();
  event.target.value = [...modifiers, key].join("+");
});
$("save-shortcut").onclick = async () => {
  const shortcut = $("open-shortcut").value;
  if (shortcut && (await update("open_shortcut", shortcut))) {
    try {
      applyStatus(await invoke("status"));
    } catch (error) {
      announce(error, true);
    }
  }
};
$("default-resolution-form").onsubmit = async (event) => {
  event.preventDefault();
  if (await save({
    ...config,
    default_width: $("default-width").valueAsNumber,
    default_height: $("default-height").valueAsNumber,
  })) settings(true);
};
$("autostart").onchange = async (event) => {
  const box = event.target,
    desired = box.checked;
  box.disabled = true;
  try {
    box.checked = await invoke("set_autostart", { enabled: desired });
    announce(box.checked ? "已启用登录后启动。" : "已关闭登录后启动。");
  } catch (error) {
    try {
      box.checked = (await invoke("status")).autostart === true;
    } catch {
      box.checked = !desired;
    }
    announce(error, true);
  } finally {
    box.disabled = false;
  }
};
const settingsTabs = [
  ...document.querySelectorAll('.settings-tabs [role="tab"]'),
];
function selectSettingsTab(selected, focus = false) {
  for (const tab of settingsTabs) {
    const active = tab === selected;
    tab.setAttribute("aria-selected", String(active));
    tab.tabIndex = active ? 0 : -1;
    $(tab.getAttribute("aria-controls")).hidden = !active;
  }
  if (focus) selected.focus();
}
for (const tab of settingsTabs) {
  tab.addEventListener("click", () => selectSettingsTab(tab));
  tab.addEventListener("keydown", (event) => {
    const index = settingsTabs.indexOf(tab);
    let next;
    if (event.key === "ArrowRight") next = (index + 1) % settingsTabs.length;
    else if (event.key === "ArrowLeft")
      next = (index - 1 + settingsTabs.length) % settingsTabs.length;
    else if (event.key === "Home") next = 0;
    else if (event.key === "End") next = settingsTabs.length - 1;
    else return;
    event.preventDefault();
    selectSettingsTab(settingsTabs[next], true);
  });
}
$("settings-open").onclick = () => {
  settings();
  void openDialog("settings-dialog");
};
async function windowCommand(command, args) {
  const suspends =
    command === "hide" ||
    args?.action === "minimize" ||
    args?.action === "close";
  dialogOpening = true;
  if (suspends) {
    windowShown = false;
    windowSuspended = true;
  }
  try {
    await syncSurface();
    if (args?.action === "close") await workspaceQueue;
    await invoke(command, args);
  } catch (error) {
    windowSuspended = false;
    announce(error, true);
  } finally {
    dialogOpening = false;
    scheduleSurface();
  }
}
$("hide").onclick = () => void windowCommand("hide");
for (const [id, action] of [
  ["minimize", "minimize"],
  ["maximize", "toggle_maximize"],
  ["close", "close"],
])
  $(id).onclick = () => void windowCommand("window_action", { action });
$("devtools").onclick = () =>
  void windowCommand("window_action", { action: "toggle_devtools" });
async function setFullscreen(desired) {
  if (reconnecting) return;
  try {
    const previous = fullscreen;
    fullscreen = await invoke("rdp_fullscreen", { fullscreen: desired });
    document.body.classList.toggle("session-fullscreen", fullscreen);
    const label = fullscreen ? "退出全屏" : "全屏";
    $("fullscreen-session").title = label;
    $("fullscreen-session").setAttribute("aria-label", label);
    $("fullscreen-session").setAttribute("aria-pressed", String(fullscreen));
    renderSessions();
    closeFullscreenMenu();
    scheduleSurface();
    if (previous !== fullscreen && currentSession) requestFit(currentSession);
  } catch (error) {
    announce(error, true);
  }
}
async function detachSession() {
  if (connecting || reconnecting) return;
  const session = sessions.find((item) => item.id === currentSession);
  if (!session?.live || closingSessions.has(session.id)) return;
  if (session.detached) {
    try {
      await invoke("detach_embedded", { id: session.id, name: session.name });
    } catch (error) {
      announce(error, true);
    }
    return;
  }
  if (fullscreen) {
    await setFullscreen(false);
    if (fullscreen) return;
  }
  fitSession = null;
  session.detached = true;
  renderSessions();
  try {
    await enqueueSurface(async () => {
      await invoke("present_embedded", { id: null, bounds: null });
      await invoke("detach_embedded", { id: session.id, name: session.name });
    });
  } catch (error) {
    session.detached = false;
    renderSessions();
    scheduleSurface();
    announce(error, true);
  }
}
$("session-search").oninput = () => {
  if ($("session-search").value.trim()) collapsedSessionGroups.clear();
  renderSessionList();
}
$("save").onclick = () => void saveEditor(false);
$("save-connect").onclick = () => void saveEditor(true);
$("fullscreen-session").onclick = () => void setFullscreen(!fullscreen);
$("detach-session").onclick = () => void detachSession();
$("focus-detached").onclick = () => void detachSession();
$("reattach-session").onclick = async () => {
  if (connecting || reconnecting) return;
  const id = currentSession;
  if (!id || closingSessions.has(id)) return;
  try {
    await enqueueSurface(() => invoke("reattach_embedded", { id }));
  } catch (error) {
    announce(error, true);
  }
};
document.addEventListener("keydown", (event) => {
  if (
    event.altKey &&
    !event.ctrlKey &&
    !event.shiftKey &&
    !event.metaKey &&
    ["ArrowLeft", "ArrowRight"].includes(event.key) &&
    sessionVisible &&
    currentSession &&
    !document.querySelector("dialog[open]")
  ) {
    event.preventDefault();
    cycleSession(event.key === "ArrowLeft" ? -1 : 1);
    return;
  }
  if (
    event.key === "Escape" &&
    fullscreen &&
    !document.querySelector("dialog[open]")
  ) {
    event.preventDefault();
    if (!$("fullscreen-menu").hidden) closeFullscreenMenu();
    else void setFullscreen(false);
  }
});
$("back-connections").onclick = () => showSessionView(false);
$("sessions-return").onclick = () => showSessionView(true);
async function saveSelectedResolution(id, desktopSize) {
  try {
    await invoke("rdp_save_resolution", { id, desktopSize });
  } catch (error) {
    announce(`保存分辨率失败。${error}`, true);
  }
}
async function reconnectSession(expectedId = currentSession, selection) {
  const session = sessions.find((item) => item.id === currentSession);
  if (
    !session ||
    session.id !== expectedId ||
    session.detached ||
    (selection && session.state === "connecting") ||
    connecting ||
    reconnecting ||
    closingSessions.has(session.id) ||
    !platform
  )
    return;
  const bounds = surfaceBounds();
  if (!bounds) {
    announce("远程桌面区域不可用。", true);
    return;
  }
  if (selection) {
    fitSession = null;
    clearTimeout(fitTimer);
  }
  const desktopSize = selection?.desktopSize;
  const requestedSize = desktopSize ?? fitDesktopSize(bounds);
  $("session-resolution").hidden = true;
  $("fullscreen-resolution").hidden = true;
  if (!session.live) {
    await connectEmbedded(session.profile, undefined, false, true, {
      requestedSize,
      rememberResolution: Boolean(selection),
    });
    return;
  }
  reconnecting = true;
  renderSessions();
  const progress = formatReconnectProgress(requestedSize);
  showFullscreenResolutionProgress(progress);
  $("session-status").textContent = $("embedded-message").textContent = progress;
  try {
    const size = await enqueueSurface(() =>
      invoke("rdp_reconnect", {
        id: session.id,
        bounds,
        ...(desktopSize && { desktopSize }),
      }),
    );
    session.state = "connecting";
    session.started = performance.now();
    session.reconnectSize = size;
    if (currentSession === session.id) {
      const progress = formatReconnectProgress(size);
      showFullscreenResolutionProgress(progress);
      $("session-status").textContent = $("embedded-message").textContent = progress;
    }
    if (selection && session.saved) await saveSelectedResolution(session.id, size);
  } catch (error) {
    if (currentSession === session.id) {
      showFullscreenResolutionProgress("");
      $("session-status").textContent = String(error);
    }
    announce(error, true);
  } finally {
    reconnecting = false;
    renderSessions();
    scheduleSurface();
    if (queuedConnection) {
      const requested = queuedConnection;
      queuedConnection = null;
      void connect(requested);
    } else {
      void restoreSessions();
    }
  }
}
$("reconnect-session").onclick = () => void reconnectSession();
const setResolutionPickerDisabled = bindResolutionPicker(
  (dialog) => openDialog(dialog.id),
  () => {
    const id = currentSession;
    return (selection) => void reconnectSession(id, selection);
  },
);
function requestFit(id) {
  fitSession = id;
  scheduleFit();
}
function scheduleFit() {
  if (!fitSession) return;
  clearTimeout(fitTimer);
  fitTimer = setTimeout(async () => {
    const id = fitSession;
    const session = sessions.find((item) => item.id === id);
    if (
      !session ||
      id !== currentSession ||
      session.detached ||
      !session.live ||
      session.state === "disconnected"
    ) {
      fitSession = null;
      return;
    }
    if (
      !shouldPresent() ||
      session.state !== "connected" ||
      connecting ||
      reconnecting
    )
      return;
    const bounds = surfaceBounds();
    if (!bounds) return;
    const size = await invoke("rdp_desktop_size", { id }).catch(() => null);
    if (fitSession !== id || currentSession !== id || !shouldPresent()) return;
    const latest = surfaceBounds();
    if (
      !latest ||
      latest.width !== bounds.width ||
      latest.height !== bounds.height
    ) {
      scheduleFit();
      return;
    }
    fitSession = null;
    const { width, height } = fitDesktopSize(bounds);
    if (!size || size.width !== width || size.height !== height)
      await reconnectSession(id);
  }, 350);
}
$("fullscreen-menu-toggle").onclick = () => {
  const menu = $("fullscreen-menu");
  menu.hidden = !menu.hidden;
  $("fullscreen-menu-toggle").setAttribute(
    "aria-expanded",
    String(!menu.hidden),
  );
  scheduleSurface();
};
for (const [id, action] of [
  ["fullscreen-previous", () => cycleSession(-1)],
  ["fullscreen-next", () => cycleSession(1)],
  ["fullscreen-reconnect", () => void reconnectSession()],
  ["fullscreen-detach", () => void detachSession()],
  ["fullscreen-exit", () => void setFullscreen(false)],
])
  $(id).onclick = () => {
    closeFullscreenMenu();
    action();
  };
document.addEventListener("contextmenu", (event) => event.preventDefault());
async function disconnectSession(id = currentSession, focusTab = false) {
  const session = sessions.find((item) => item.id === id);
  if (!session || connecting || reconnecting || closingSessions.has(id)) return;
  closingSessions.add(id);
  renderSessions();
  try {
    await enqueueSurface(async () => {
      if (!sessions.includes(session)) return;
      if (session.live) await invoke("disconnect_embedded", { id });
      const index = sessions.indexOf(session);
      sessions = sessions.filter((item) => item !== session);
      restoreAttempted.delete(id);
      if (fitSession === id) fitSession = null;
      if (currentSession === id) {
        currentSession = sessions[index]?.id ?? sessions.at(-1)?.id ?? null;
        $("session-resolution").hidden = $("fullscreen-resolution").hidden = true;
      }
    });
  } catch {
    // The surface queue reports native errors and leaves the tab open.
  } finally {
    closingSessions.delete(id);
  }
  if (!currentSession && sessionVisible) await showSessionView(false);
  renderSessions();
  scheduleSurface();
  persistWorkspace();
  if (focusTab && sessionVisible && document.activeElement === document.body)
    $("session-list").querySelector('[aria-current="true"]')?.focus();
  void updateSessionStatus();
}
$("disconnect-session").onclick = () => void disconnectSession();
async function closeEditor() {
  if (dirty && !(await confirmAction("当前有未保存的改动，仍要关闭吗？")))
    return;
  dirty = false;
  clearEditorPasswords();
  $("editor-dialog").close();
}
for (const button of document.querySelectorAll("[data-close]"))
  button.onclick = () =>
    button.dataset.close === "editor-dialog"
      ? void closeEditor()
      : $(button.dataset.close).close();
$("editor-dialog").addEventListener("cancel", (event) => {
  event.preventDefault();
  void closeEditor();
});
$("confirm-cancel").onclick = () => $("confirm-dialog").close();
for (const dialog of document.querySelectorAll("dialog"))
  dialog.addEventListener("close", () => {
    scheduleSurface();
    void restoreSessions();
  });
$("editor-dialog").addEventListener("close", clearEditorPasswords);
function viewportResized() {
  scheduleSurface();
  if (fitSession) scheduleFit();
}
window.addEventListener("resize", viewportResized);
window.visualViewport?.addEventListener("resize", viewportResized);
window.addEventListener("blur", closeFullscreenMenu);
window.addEventListener("focus", () => {
  windowShown = true;
  windowSuspended = false;
  scheduleSurface();
  if (fitSession) scheduleFit();
  void restoreSessions();
});
document.addEventListener("visibilitychange", () => {
  if (document.hidden) void syncSurface().catch(() => {});
  else {
    scheduleSurface();
    void restoreSessions();
  }
});
const surfaceObserver = new ResizeObserver(scheduleSurface);
surfaceObserver.observe($("embedded-surface"));
surfaceObserver.observe($("fullscreen-controls"));
const statusTimer = setInterval(updateSessionStatus, 1000);
const syncTimer = setInterval(refreshSyncStatus, 30000);
window.addEventListener("beforeunload", () => {
  cancelAnimationFrame(surfaceFrame);
  clearTimeout(fitTimer);
  clearInterval(statusTimer);
  clearInterval(syncTimer);
  surfaceObserver.disconnect();
});
(async () => {
  if (!invoke) {
    refresh();
    announce("这是页面预览。真实连接和设置需在 Tauri 桌面端使用。", true);
    return;
  }
  try {
    await api.event.listen("rdp-status", (event) => announce(event.payload));
    await api.event.listen("rdp-mstsc-error", (event) => announce(event.payload, true));
    await api.event.listen("rdp-cycle-session", (event) => {
      if (event.payload === -1 || event.payload === 1)
        cycleSession(event.payload);
    });
    await api.event.listen("rdp-config-updated", async () => {
      try {
        while (saving) await new Promise((resolve) => setTimeout(resolve, 100));
        const status = await invoke("status");
        if (status.load_error) throw new Error(status.load_error);
        applyStatus(status);
        reconcileSessions();
        void refreshSyncStatus();
      } catch (error) {
        announce(error, true);
      }
    });
    await api.event.listen("rdp-window-shown", () => {
      windowShown = true;
      windowSuspended = false;
      scheduleSurface();
      void restoreSessions();
    });
    await api.event.listen("rdp-window-hidden", () => {
      windowShown = false;
      windowSuspended = true;
      closeFullscreenMenu();
      void syncSurface().catch(() => {});
    });
    await api.event.listen("rdp-session-location", (event) => {
      const session = sessions.find((item) => item.id === event.payload.id);
      if (!session) return;
      session.detached = event.payload.detached;
      renderSessions();
      scheduleSurface();
      if (fullscreen && !session.detached && session.id === currentSession)
        requestFit(session.id);
      void updateSessionStatus();
    });
    await api.event.listen("rdp-request-embedded", async (event) => {
      try {
        const live = await invoke("status"),
          p = live.config.profiles.find((item) => item.id === event.payload);
        if (p) await connect(p);
      } catch (error) {
        announce(error, true);
      }
    });
    const status = await invoke("status");
    applyStatus(status);
    void refreshSyncStatus();
    windowSuspended = !(status.window_visible || windowShown);
    const workspace = status.workspace ?? {};
    selectedGroup = [
      "all",
      "ungrouped",
      ...config.groups.map((group) => group.id),
    ].includes(workspace.selected_group)
      ? workspace.selected_group
      : "all";
    sessions = [...new Set(workspace.session_ids ?? [])]
      .map((id) => {
        const p = config.profiles.find((item) => item.id === id);
        return (
          p && { id, name: p.name, profile: { ...p }, live: false, saved: true }
        );
      })
      .filter(Boolean);
    currentSession = sessions.some(
      (session) => session.id === workspace.active_session,
    )
      ? workspace.active_session
      : (sessions[0]?.id ?? null);
    workspaceReady = true;
    refresh();
    renderSessions();
    if (workspace.show_sessions && currentSession) await showSessionView(true);
    if (status.load_error) announce(status.load_error, true);
    else if (!platform) announce("此环境可查看界面，RDP 启动仅支持 Windows。");
  } catch (error) {
    refresh();
    announce(error, true);
  }
})();
