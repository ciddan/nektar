// Unit tests (src/**/*.test.ts) of the page's plain functions, in Node: `pnpm test`. They read
// the build's own configuration, so a module's imports resolve as they do in the page. What
// needs a browser is tested in one (e2e/, playwright.config.ts).
import { defineConfig, mergeConfig } from 'vitest/config'
import viteConfig from './vite.config.ts'

export default mergeConfig(
  viteConfig,
  defineConfig({
    // Svelte's own modules as a browser gets them (vitest.environment.ts)
    resolve: { conditions: ['browser'] },
    test: {
      environment: './vitest.environment.ts',
      include: ['src/**/*.test.ts'],
      coverage: {
        provider: 'v8',
        include: ['src/lib/**/*.{ts,js}'],
        exclude: [
          'src/**/*.test.ts',
          'src/**/*.test-*.ts',
          'src/**/*.d.ts',
          'src/lib/server-types.ts',
        ],
        reporter: ['text-summary', 'html'],
        reportsDirectory: 'coverage',
      },
    },
  }),
)
