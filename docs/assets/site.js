"use strict";
const root = document.documentElement;
const mediaTheme = matchMedia("(prefers-color-scheme: dark)");
const selector = document.querySelector("#theme-select");
let preference = "system";
try {
  const saved = localStorage.getItem("uncopy:appearance");
  if (saved === "light" || saved === "dark") preference = saved;
} catch { /* No persistent storage available. */ }
function applyAppearance() {
  const theme = preference === "system" ? (mediaTheme.matches ? "dark" : "light") : preference;
  root.dataset.theme = theme;
  if (selector) selector.value = preference;
  document.querySelector('meta[name="theme-color"]').content =
    getComputedStyle(root).getPropertyValue("--bg").trim();
}
selector?.addEventListener("change", () => {
  preference = selector.value;
  try {
    if (preference === "system") localStorage.removeItem("uncopy:appearance");
    else localStorage.setItem("uncopy:appearance", preference);
  } catch { /* Session-only appearance. */ }
  applyAppearance();
});
mediaTheme.addEventListener("change", applyAppearance);
applyAppearance();
document.documentElement.classList.add("js");
document.querySelectorAll("[data-copy]").forEach((button) => {
  button.addEventListener("click", async () => {
    const source = document.getElementById(button.dataset.copy);
    if (!source) return;
    const status = document.getElementById("copy-status");
    try {
      await navigator.clipboard.writeText(source.textContent);
      button.textContent = "Copied";
      status.textContent = "Command copied to clipboard.";
      setTimeout(() => { button.textContent = "Copy"; }, 1800);
    } catch {
      const selection = window.getSelection();
      if (selection) {
        const range = document.createRange();
        range.selectNodeContents(source);
        selection.removeAllRanges();
        selection.addRange(range);
      }
      status.textContent = "Clipboard unavailable. Select and copy the command.";
      button.textContent = "Select & copy";
    }
  });
});
