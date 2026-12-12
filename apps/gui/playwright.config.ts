import { defineConfig, devices } from "@playwright/test";

// The catalogue is the page the accessibility checks run against (decision 0010 section 11).
// It is served from the static build, the way the control plane will serve it.
export default defineConfig({
  testDir: "tests/e2e",
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  reporter: process.env.CI ? "github" : "list",
  use: { baseURL: "http://127.0.0.1:4173", trace: "retain-on-failure" },
  projects: [{ name: "chromium", use: { ...devices["Desktop Chrome"] } }],
  webServer: {
    command: "npx vite preview --host 127.0.0.1 --port 4173 --strictPort",
    url: "http://127.0.0.1:4173/catalogue.html",
    reuseExistingServer: !process.env.CI,
  },
});
