import { defineConfig, searchForWorkspaceRoot } from "vite";
import { fileURLToPath } from "node:url";
import { svelte } from "@sveltejs/vite-plugin-svelte";
export default defineConfig({
  plugins: [svelte()],
  server: {
    fs: { allow: [searchForWorkspaceRoot(process.cwd()), fileURLToPath(new URL("../docs/assets", import.meta.url))] },
    strictPort: true,
    port: 5173,
    // Tauri watches Rust sources. Cargo binaries can be locked on Windows.
    watch: { ignored: ["**/src-tauri/**"] },
  },
});
