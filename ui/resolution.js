"use strict";

function bindResolutionPicker(show, captureApply) {
  const dialog = document.getElementById("rdp-resolution-dialog");
  const options = document.getElementById("rdp-resolution-options");
  const width = document.getElementById("rdp-resolution-width");
  const height = document.getElementById("rdp-resolution-height");
  const form = width.form;
  const triggers = document.querySelectorAll('[aria-controls="rdp-resolution-dialog"]');
  let opening = false;
  let apply;

  for (const trigger of triggers) {
    trigger.onclick = async () => {
      if (trigger.disabled || opening || dialog.open) return;
      apply = captureApply();
      options.value = "";
      form.reset();
      form.hidden = true;
      opening = true;
      try {
        await show(dialog);
      } finally {
        opening = false;
      }
    };
  }

  function select(desktopSize) {
    if (!dialog.open) return;
    dialog.close();
    apply({ desktopSize });
  }

  options.onchange = () => {
    if (options.value === "custom") {
      form.hidden = false;
      width.focus();
    } else if (options.value === "fit") {
      select(null);
    } else if (options.value) {
      const [width, height] = options.value.split("x").map(Number);
      select({ width, height });
    }
  };
  form.onsubmit = (event) => {
    event.preventDefault();
    if (!form.hidden && form.reportValidity())
      select({ width: width.valueAsNumber, height: height.valueAsNumber });
  };
  document.getElementById("rdp-resolution-cancel").onclick = () => dialog.close();

  return (disabled) => {
    for (const trigger of triggers) trigger.disabled = disabled;
  };
}

function fitDesktopSize({ width, height }) {
  return {
    width: Math.min(8192, Math.max(200, width)),
    height: Math.min(8192, Math.max(200, height)),
  };
}

function formatDesktopSize({ width, height }) {
  return `${width} × ${height}`;
}

function formatReconnectProgress(size) {
  return `正在重新连接 ${formatDesktopSize(size)}`;
}

function showFullscreenResolutionProgress(progress) {
  const label = document.getElementById("fullscreen-resolution-progress");
  label.textContent = progress || "";
  label.hidden = !progress;
}
