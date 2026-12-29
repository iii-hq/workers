/* The console's own rules (`pnpm lint:new`, run by CI's ade-web job). They
 * have a config of their own, apart from the design system's, because only
 * what a change adds counts, and that only warns: scripts/check-new.mjs. */
import tsParser from '@typescript-eslint/parser'
import { defineConfig } from 'eslint/config'
import consoleRules from './eslint-rules/console-rules.mjs'

export default defineConfig([
  {
    files: ['src/**/*.{ts,tsx}'],
    ignores: [
      'src/**/*.test.{ts,tsx}',
      'src/**/*.stories.tsx',
      'src/test/**',
      'src/**/__fixtures__/**',
    ],
    linterOptions: { reportUnusedDisableDirectives: 'off' },
    languageOptions: {
      parser: tsParser,
      parserOptions: { ecmaFeatures: { jsx: true } },
    },
    plugins: { console: consoleRules },
    rules: {
      'console/no-copied-state': 'error',
      'console/no-native-tooltip': 'error',
      'console/no-untranslated-copy': 'error',
      'console/suppression-reason': 'error',
    },
  },
  {
    // Made-up data, in English only.
    files: ['src/{demo,stories}/**'],
    rules: { 'console/no-untranslated-copy': 'off' },
  },
])
