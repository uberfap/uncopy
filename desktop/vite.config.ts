import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";
export default defineConfig({
  plugins: [svelte()],
  server: {
    strictPort: true,
    port: 5173,
    // Tauri watches Rust sources. Cargo binaries can be locked on Windows.
    watch: { ignored: ["**/src-tauri/**"] },
  },
});
