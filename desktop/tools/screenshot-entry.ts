// Documentation-only entrypoint. This is not included in the production build.
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";

type Bridge = (command: string, args: unknown) => Promise<{ value?: unknown; binary?: string }>;
const bridge = (window as unknown as { captureIPC: Bridge }).captureIPC;
if (!bridge) throw Error("Documentation capture requires a local test bridge");
mockWindows("main");
mockIPC(async (command, args) => {
  const started = performance.now();
  const result = await bridge(command, args);
  if (command === "open_report" || command === "compress_library_report") {
    const name = "uncopy-test-" + command.replaceAll("_", "-");
    performance.measure(name, { start: started, end: performance.now() });
  }
  if (result.binary !== undefined) {
    return Uint8Array.from(atob(result.binary), (c) => c.charCodeAt(0)).buffer;
  }
  return result.value;
});
await import("../src/main");
