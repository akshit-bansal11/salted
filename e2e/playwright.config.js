import { defineConfig, devices } from "@playwright/test";

// The page runs in WebView2 (Chromium) on Windows and WebKit on macOS and Linux,
// so both engines run. The app's smallest window is 640 × 480 (tauri.conf.json).
export default defineConfig({
  testDir: ".",
  forbidOnly: true,
  retries: 0,
  workers: 2,
  reporter: [["list"]],
  use: {
    baseURL: "http://127.0.0.1:4173",
    viewport: { width: 960, height: 700 },
    trace: "retain-on-failure",
    video: "retain-on-failure",
    screenshot: "only-on-failure",
  },
  projects: [
    {
      name: "chromium",
      use: { ...devices["Desktop Chrome"], viewport: { width: 960, height: 700 } },
    },
    {
      name: "webkit",
      use: { ...devices["Desktop Safari"], viewport: { width: 960, height: 700 } },
    },
  ],
  webServer: {
    // Python's stdlib server: serves ui/ as files, as Tauri's asset protocol does.
    command: "python3 -m http.server 4173 --bind 127.0.0.1 --directory ../ui",
    url: "http://127.0.0.1:4173/index.html",
    reuseExistingServer: false,
  },
});
