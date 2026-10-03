import { defineConfig } from "@playwright/test";
export default defineConfig({
  testDir: "./tests",
  timeout: 30000,
  use: {
    baseURL: "http://127.0.0.1:1420",
    viewport: { width: 1000, height: 850 },
  },
  webServer: [
    {
      command: "npm run dev",
      url: "http://127.0.0.1:1420",
      reuseExistingServer: !process.env.CI,
    },
    {
      command: "cargo run -p nico-server",
      url: "http://127.0.0.1:3000/health",
      reuseExistingServer: !process.env.CI,
    },
  ],
});
