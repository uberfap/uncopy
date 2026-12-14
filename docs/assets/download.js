"use strict";
// Discover a published installer, including prereleases. Never download a
// candidate artifact or trust an arbitrary URL supplied in API data.
(async () => {
  const button = document.getElementById("windows-download");
  const status = document.getElementById("download-status");
  if (!button || !status) return;
  const filename = "uncopy-windows-x64-setup.exe";
  const base = "https://github.com/uberfap/uncopy/releases/";
  try {
    const response = await fetch("https://api.github.com/repos/uberfap/uncopy/releases?per_page=30", {
      credentials: "omit",
      headers: {Accept: "application/vnd.github+json"},
      signal: AbortSignal.timeout(6000),
    });
    if (!response.ok) return;
    const releases = await response.json();
    if (!Array.isArray(releases)) return;
    const eligible = releases.filter(release =>
      release && release.draft === false &&
      typeof release.tag_name === "string" &&
      /^v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(release.tag_name) &&
      typeof release.published_at === "string" &&
      Number.isFinite(Date.parse(release.published_at)) &&
      Array.isArray(release.assets) &&
      release.assets.some(asset => asset && asset.name === filename && asset.state === "uploaded" && asset.size > 0)
    ).sort((a,b) => Date.parse(b.published_at)-Date.parse(a.published_at));
    const release = eligible[0];
    if (!release) return;
    button.href = base + "download/" + release.tag_name + "/" + filename;
    button.textContent = "Download Windows installer ↓";
    status.textContent = release.tag_name + (release.prerelease ? " · Prerelease" : "") + " · Windows x64";
  } catch {
    // Network, rate limits, disabled JavaScript or no asset: retain the
    // normal Releases link; never present a guessed direct download.
  }
})();
