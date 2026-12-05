// Browser tests (e2e/): the built page, served by the backend in front of a stand-in FLM.
// `pnpm e2e` builds the page first; `pnpm e2e:rust` runs them against the Rust server. Chromium by
// default; `pnpm e2e --project webkit` once Playwright's WebKit runs on this system.
//
// App tests (e2e/app/): the desktop app in WebKitGTK, driven through WebKitWebDriver.
// `pnpm e2e:app` builds the page and the app first.
import { defineConfig, devices } from '@playwright/test'

export default defineConfig({
  testDir: 'e2e',
  globalSetup: './e2e/global-setup.ts',
  timeout: 20_000,
  expect: { timeout: 5_000 },
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  reporter: process.env.CI ? 'github' : 'list',
  outputDir: 'test-results',
  use: { trace: 'retain-on-failure' },
  projects: [
    { name: 'chromium', testIgnore: 'app/**', use: { ...devices['Desktop Chrome'] } },
    { name: 'webkit', testIgnore: 'app/**', use: { ...devices['Desktop Safari'] } },
    // a few app windows at a time
    { name: 'app', testDir: 'e2e/app', workers: 3, timeout: 40_000 },
  ],
})
