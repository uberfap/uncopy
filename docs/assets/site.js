"use strict";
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
