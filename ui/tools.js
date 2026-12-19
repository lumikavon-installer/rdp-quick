"use strict";

(() => {
  const maxEntries = 100;
  const maxFileBytes = 1024 * 1024;
  const advancedKeys = [
    "terminal", "show_after_login", "true_color", "lan_profile",
    "throughput_optimized", "avc444", "av1", "font_antialias", "audio_capture",
    ...Object.keys(advancedDefaults),
  ];
  const profileKeys = [
    "id", "group_id", "name", "host", "port", "user", "domain", "width",
    "height", "fullscreen", "multimon", "engine", "advanced",
  ];
  const textValid = (value, max, required = false) =>
    typeof value === "string" && [...value].length <= max &&
    !/[\u0000-\u001f\u007f-\u009f]/u.test(value) && (!required || !!value.trim());
  const idValid = (value) => typeof value === "string" && /^[a-z\d-]{1,52}$/i.test(value);
  const objectWithKeys = (value, keys) => value && typeof value === "object" &&
    !Array.isArray(value) && Object.keys(value).every((key) => keys.includes(key));

  function validAdvancedValue(key, value) {
    if (key === "scale_percent") return Number.isInteger(value) && value >= 100 && value <= 500;
    if (key === "color_depth") return [15, 16, 24, 32].includes(value);
    return typeof value === "boolean";
  }

  function hostValue(value) {
    if (typeof value !== "string" || value !== value.trim() || value.length > 253) throw 0;
    let host = value;
    if (host.startsWith("[") && host.endsWith("]")) {
      host = host.slice(1, -1);
      if (!host.includes(":")) throw 0;
    }
    if (host.includes(":")) {
      if (!/^[\da-f:.]+$/i.test(host)) throw 0;
      const parsed = new URL(`http://[${host}]/`);
      return parsed.hostname.slice(1, -1);
    }
    const dns = host.endsWith(".") ? host.slice(0, -1) : host;
    if (!dns || !dns.split(".").every((label) =>
      label.length <= 63 && /^[a-z\d](?:[a-z\d-]*[a-z\d])?$/i.test(label))) throw 0;
    return host.toLowerCase();
  }
  function identity(profile) {
    return JSON.stringify([
      hostValue(profile.host).replace(/\.$/, ""), profile.port,
      profile.user.trim(), profile.domain.trim(),
    ]);
  }
  function parseRdpUrl(line) {
    if (line.length > 4096 || /\s/u.test(line)) throw 0;
    const match = /^rdp:\/\/([^/?#]+)\/?$/i.exec(line);
    if (!match) throw 0;
    const authority = match[1];
    const separator = authority.lastIndexOf("@");
    if (separator < 1 || authority.indexOf("@") !== separator) throw 0;
    const account = authority.slice(0, separator);
    const colon = account.indexOf(":");
    if (colon < 1) throw 0;
    const user = decodeURIComponent(account.slice(0, colon));
    const password = decodeURIComponent(account.slice(colon + 1));
    if (!textValid(user, 128, true) || user !== user.trim() ||
        !password || !textValid(password, 512) || new TextEncoder().encode(password).length > 1024) throw 0;
    const endpoint = authority.slice(separator + 1);
    const parts = /^(\[[^\]]+\]|[^:]+)(?::(\d{1,5}))?$/.exec(endpoint);
    if (!parts || (parts[1].includes(":") && !parts[1].startsWith("["))) throw 0;
    const host = hostValue(parts[1]);
    const port = parts[2] === undefined ? 3389 : Number(parts[2]);
    if (port < 1 || port > 65535) throw 0;
    return { host, port, user, password };
  }
  function portableProfile(profile) {
    const result = Object.fromEntries(profileKeys.filter((key) => key !== "advanced")
      .map((key) => [key, profile[key]]));
    result.width ??= null;
    result.height ??= null;
    result.advanced = Object.fromEntries(advancedKeys.map((key) => {
      const value = profile.advanced?.[key];
      return [key, validAdvancedValue(key, value) ? value : (advancedDefaults[key] ?? false)];
    }));
    return result;
  }
  function checkedProfile(value, groupIds) {
    const advanced = value?.advanced === undefined ? {} : value.advanced;
    if (!objectWithKeys(value, profileKeys) || !idValid(value.id) ||
        !(value.group_id === null || (idValid(value.group_id) && groupIds.has(value.group_id))) ||
        !textValid(value.name, 80, true) || !textValid(value.user, 128) ||
        !textValid(value.domain, 128) || /[\\@]/u.test(value.domain) ||
        (value.domain.trim() && (!value.user.trim() || /[\\@]/u.test(value.user))) ||
        !Number.isInteger(value.port) || value.port < 1 || value.port > 65535 ||
        !((value.width === null && value.height === null) ||
          ([value.width, value.height].every((size) => Number.isInteger(size) && size >= 1 && size <= 8192))) ||
        typeof value.fullscreen !== "boolean" || typeof value.multimon !== "boolean" ||
        !["windows", "rdpc", "activex"].includes(value.engine) ||
        !objectWithKeys(advanced, advancedKeys) ||
        !Object.entries(advanced).every(([key, entry]) => validAdvancedValue(key, entry))) throw 0;
    return { ...portableProfile(value), host: hostValue(value.host), name: value.name.trim(),
      user: value.user.trim(), domain: value.domain.trim() };
  }
  function checkedImport(value) {
    if (!objectWithKeys(value, ["format", "version", "groups", "profiles", "default_id", "view_mode"]) ||
        value.format !== "rdp-quick" || value.version !== 1 ||
        !Array.isArray(value.groups) || value.groups.length > maxEntries ||
        !Array.isArray(value.profiles) || value.profiles.length > maxEntries ||
        !["list", "grid"].includes(value.view_mode)) throw 0;
    const groupIds = new Set(), groupNames = new Set();
    const groups = value.groups.map((group) => {
      if (!objectWithKeys(group, ["id", "name"]) || !idValid(group.id) ||
          ["all", "ungrouped"].includes(group.id) || !textValid(group.name, 80, true) ||
          groupIds.has(group.id) || groupNames.has(group.name.trim().toLowerCase())) throw 0;
      groupIds.add(group.id);
      groupNames.add(group.name.trim().toLowerCase());
      return { id: group.id, name: group.name.trim() };
    });
    const profileIds = new Set();
    const profiles = value.profiles.map((entry) => {
      const profile = checkedProfile(entry, groupIds);
      if (profileIds.has(profile.id)) throw 0;
      profileIds.add(profile.id);
      return profile;
    });
    if (!(value.default_id === null || profileIds.has(value.default_id))) throw 0;
    return { groups, profiles, default_id: value.default_id, view_mode: value.view_mode };
  }

  const bulkDialog = document.createElement("dialog");
  bulkDialog.id = "bulk-add-dialog";
  bulkDialog.setAttribute("aria-labelledby", "bulk-add-title");
  bulkDialog.innerHTML = `<h2 id="bulk-add-title">批量添加连接</h2>
    <p class="muted">每行输入一个 rdp://用户名:密码@主机:端口。端口可省略。重复的目标和账号将跳过。</p>
    <label for="bulk-urls">连接地址</label>
    <textarea id="bulk-urls" rows="8" autocomplete="off" spellcheck="false"></textarea>
    <p id="bulk-error" class="tools-error" role="alert"></p>
    <div class="actions"><button id="bulk-add-confirm" type="button">添加</button>
    <button id="bulk-add-cancel" class="soft" type="button">取消</button></div>`;
  const searchDialog = document.createElement("dialog");
  searchDialog.id = "quick-search-dialog";
  searchDialog.setAttribute("aria-labelledby", "quick-search-title");
  searchDialog.innerHTML = `<h2 id="quick-search-title">快速搜索</h2>
    <label for="quick-search-input">搜索名称、主机、用户或分组</label>
    <input id="quick-search-input" type="search" autocomplete="off" />
    <div id="quick-search-results" role="listbox" aria-label="搜索结果"></div>
    <div class="actions"><button id="quick-search-cancel" class="soft" type="button">取消</button></div>`;
  const fileInput = document.createElement("input");
  fileInput.id = "import-file";
  fileInput.type = "file";
  fileInput.accept = ".json,application/json";
  fileInput.hidden = true;
  document.body.append(bulkDialog, searchDialog, fileInput);
  for (const dialog of [bulkDialog, searchDialog]) {
    dialog.addEventListener("close", () => {
      scheduleSurface();
      void restoreSessions();
    });
  }
  const bulkUrls = $("bulk-urls"), bulkError = $("bulk-error");
  let bulkSaving = false;
  bulkDialog.addEventListener("close", () => {
    bulkUrls.value = "";
    bulkError.textContent = "";
  });
  bulkDialog.addEventListener("cancel", (event) => { if (bulkSaving) event.preventDefault(); });
  $("bulk-add-cancel").onclick = () => { if (!bulkSaving) bulkDialog.close(); };
  $("bulk-add").onclick = async () => {
    if (!canSave || saving || dialogOpening || document.querySelector("dialog[open]")) return;
    await openDialog("bulk-add-dialog");
    if (bulkDialog.open) bulkUrls.focus();
  };
  $("bulk-add-confirm").onclick = async () => {
    if (bulkSaving || saving || !canSave) return;
    const lines = bulkUrls.value.split(/\r?\n/u);
    if (bulkUrls.value.length > maxFileBytes || lines.length > maxEntries) {
      bulkError.textContent = "最多输入 100 行，且总长度不超过 1 MiB。";
      return;
    }
    const entries = [], invalid = [];
    lines.forEach((line, index) => {
      if (!line.trim()) return;
      try { entries.push(parseRdpUrl(line.trim())); } catch { invalid.push(index + 1); }
    });
    if (invalid.length || !entries.length) {
      bulkError.textContent = invalid.length ? `无效行：${invalid.join("、")}。请检查格式。` : "请输入连接地址。";
      return;
    }
    const seen = new Set(config.profiles.map(identity));
    const additions = [], credentials = [];
    const groupId = config.groups.some((group) => group.id === selectedGroup) ? selectedGroup : null;
    for (const entry of entries) {
      const key = identity({ ...entry, domain: "" });
      if (seen.has(key)) continue;
      seen.add(key);
      const id = crypto.randomUUID();
      additions.push({ id, group_id: groupId, name: entry.host.slice(0, 80), host: entry.host,
        port: entry.port, user: entry.user, domain: "", width: null, height: null,
        fullscreen: false, multimon: false, engine: "activex", advanced: { ...newProfileAdvancedDefaults } });
      credentials.push({ action: "set", id, password: entry.password });
    }
    if (!additions.length) { bulkError.textContent = "所有连接均已存在。"; return; }
    if (config.profiles.length + additions.length > maxEntries) {
      bulkError.textContent = "添加后连接总数不能超过 100。"; return;
    }
    bulkSaving = true;
    $("bulk-add-confirm").disabled = $("bulk-add-cancel").disabled = true;
    try {
      if (await save({ ...config, profiles: [...config.profiles, ...additions],
        default_id: config.default_id ?? additions[0].id }, undefined, undefined, credentials)) {
        bulkUrls.value = "";
        bulkDialog.close();
        announce(`已添加 ${additions.length} 个连接，跳过 ${entries.length - additions.length} 个重复项。`);
      }
    } finally {
      credentials.length = 0;
      bulkSaving = false;
      $("bulk-add-confirm").disabled = $("bulk-add-cancel").disabled = false;
    }
  };

  $("export-connections").onclick = () => {
    const portable = { format: "rdp-quick", version: 1,
      groups: config.groups.map(({ id, name }) => ({ id, name })),
      profiles: config.profiles.map(portableProfile), default_id: config.default_id,
      view_mode: config.view_mode };
    const url = URL.createObjectURL(new Blob([JSON.stringify(portable, null, 2)], { type: "application/json" }));
    const link = document.createElement("a");
    link.href = url;
    link.download = "rdp-quick-connections.json";
    link.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
    announce("已发起连接配置导出。密码由凭据管理器保管。");
  };
  $("import-connections").onclick = () => {
    if (canSave && !saving && !dialogOpening && !document.querySelector("dialog[open]")) fileInput.click();
  };
  fileInput.onchange = async () => {
    const file = fileInput.files[0];
    fileInput.value = "";
    if (!file || !canSave || saving) return;
    try {
      if (file.size > maxFileBytes) throw 0;
      const imported = checkedImport(JSON.parse(await file.text()));
      if (!canSave || saving) return;
      const groups = [...config.groups], groupMap = new Map();
      for (const group of imported.groups) {
        let existing = groups.find((item) => item.name.toLowerCase() === group.name.toLowerCase());
        if (!existing) { existing = { id: crypto.randomUUID(), name: group.name }; groups.push(existing); }
        groupMap.set(group.id, existing.id);
      }
      const profiles = [...config.profiles], existingProfiles = new Map();
      const profileKey = (profile) => {
        const portable = portableProfile(profile);
        delete portable.id;
        portable.host = hostValue(portable.host);
        return JSON.stringify(portable);
      };
      for (const profile of profiles) {
        const key = profileKey(profile);
        if (!existingProfiles.has(key)) existingProfiles.set(key, []);
        existingProfiles.get(key).push(profile.id);
      }
      const profileMap = new Map();
      for (const profile of imported.profiles) {
        const mapped = { ...profile, group_id: profile.group_id ? groupMap.get(profile.group_id) : null };
        const existingId = existingProfiles.get(profileKey(mapped))?.shift();
        if (existingId) {
          profileMap.set(profile.id, existingId);
          continue;
        }
        const id = crypto.randomUUID();
        profileMap.set(profile.id, id);
        profiles.push({ ...mapped, id });
      }
      if (groups.length > maxEntries || profiles.length > maxEntries) throw 0;
      const added = profiles.length - config.profiles.length;
      const next = { ...config, groups, profiles,
        default_id: config.default_id ?? profileMap.get(imported.default_id) ?? profiles[0]?.id ?? null,
        view_mode: config.profiles.length ? config.view_mode : imported.view_mode };
      if (await save(next)) announce(`已导入 ${added} 个连接，跳过 ${imported.profiles.length - added} 个重复项。密码未导入。`);
    } catch {
      announce("导入失败：文件格式无效或超出 100 个分组、100 个连接或 1 MiB 的限制。", true);
    }
  };

  const searchInput = $("quick-search-input"), searchResults = $("quick-search-results");
  let matches = [], selected = -1;
  function renderSearch() {
    const query = searchInput.value.trim().toLowerCase();
    matches = config.profiles.filter((profile) => {
      const group = config.groups.find((item) => item.id === profile.group_id)?.name ?? "未分组";
      return [profile.name, profile.host, profile.user, group].some((value) => value.toLowerCase().includes(query));
    });
    selected = matches.length ? 0 : -1;
    paintSearch();
  }
  function paintSearch() {
    searchResults.replaceChildren();
    if (!matches.length) searchResults.append(make("p", "没有匹配的连接。", "muted"));
    matches.forEach((profile, index) => {
      const button = make("button", null, "quick-search-result");
      button.type = "button";
      button.setAttribute("role", "option");
      button.setAttribute("aria-selected", String(index === selected));
      const group = config.groups.find((item) => item.id === profile.group_id)?.name ?? "未分组";
      button.append(make("strong", profile.name), make("span", `${profileEndpoint(profile)} · ${profile.user || "无用户名"} · ${group}`));
      button.onclick = () => { selected = index; openSelection(); };
      searchResults.append(button);
    });
    if (selected >= 0) searchResults.children[selected]?.scrollIntoView({ block: "nearest" });
  }
  function openSelection() {
    const chosen = matches[selected];
    if (!chosen) return;
    const profile = config.profiles.find((item) => item.id === chosen.id);
    if (!profile) { renderSearch(); return; }
    searchDialog.close();
    void connect(profile);
  }
  async function openSearch() {
    if (searchDialog.open) { searchInput.focus(); return; }
    if (dialogOpening || document.querySelector("dialog[open]")) return;
    searchInput.value = "";
    renderSearch();
    await openDialog("quick-search-dialog");
    if (searchDialog.open) searchInput.focus();
  }
  $("quick-search").onclick = () => void openSearch();
  $("quick-search-cancel").onclick = () => searchDialog.close();
  searchInput.oninput = renderSearch;
  searchDialog.addEventListener("keydown", (event) => {
    if (["ArrowDown", "ArrowUp"].includes(event.key) && matches.length) {
      event.preventDefault();
      selected = selected < 0 ? (event.key === "ArrowDown" ? 0 : matches.length - 1) :
        (selected + (event.key === "ArrowDown" ? 1 : -1) + matches.length) % matches.length;
      paintSearch();
    } else if (event.key === "Enter" && event.target === searchInput) {
      event.preventDefault();
      openSelection();
    }
  });
  document.addEventListener("keydown", (event) => {
    if (event.ctrlKey && !event.altKey && !event.shiftKey && !event.metaKey && event.key.toLowerCase() === "p") {
      event.preventDefault();
      event.stopPropagation();
      void openSearch();
    }
  }, true);
  if (api?.event?.listen) void api.event.listen("rdp-quick-search", () => void openSearch());
})();
