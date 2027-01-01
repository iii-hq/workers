// Copyright (c) 2026 T3 Tools Inc. (MIT, see ade/NOTICE)
// From packages/client-runtime/src/diffFileOrder.test.ts.
import { describe, expect, it } from 'vitest'

import { classifyChangedFile } from './change-kinds'
import { orderDiffFilesForReview } from './file-order'

const order = (paths: ReadonlyArray<string>) =>
  orderDiffFilesForReview(paths, (path) => path)

describe('orderDiffFilesForReview', () => {
  it('places source before tests and generated files across path conventions', () => {
    const source = ['src/app.ts', 'src/dist.ts', 'src/testing.ts']
    const tests = [
      'src/__tests__/app.ts',
      'src/app_test.go',
      'src/app.spec.tsx',
      'src/app.test.ts',
      'src/test_app.py',
      'test/app.ts',
      'tests/helpers/app.ts',
    ]
    const generated = [
      'apps/web/package-lock.json',
      'dist/app.js',
      'packages/core/vendor/lib.js',
      'pnpm-lock.yaml',
      'public/app.min.js',
      'src/__snapshots__/app.ts',
      'src/api.generated.ts',
      'src/app.test.ts.snap',
    ]
    expect(order([...generated, ...tests, ...source].reverse())).toEqual([
      ...source,
      ...tests.slice(0, 5),
      // Generated files under src/ stay in src/ so the list matches the tree.
      'src/__snapshots__/app.ts',
      'src/api.generated.ts',
      'src/app.test.ts.snap',
      ...tests.slice(5),
      ...generated.slice(0, 5),
    ])
  })

  it('pulls a test listed last into its directory', () => {
    expect(
      order([
        'server/device/Host.ts',
        'web/settings.ts',
        'server/ws.ts',
        'server/device/Host.test.ts',
        'web/settings.test.ts',
      ]),
    ).toEqual([
      'server/device/Host.ts',
      'server/device/Host.test.ts',
      'server/ws.ts',
      'web/settings.ts',
      'web/settings.test.ts',
    ])
  })
})

it('knows what newer tools generate, and what tests need', () => {
  expect(
    [
      'gradlew',
      'drizzle/meta/0001_snapshot.json',
      'app/schemas/com.shop.AppDatabase/3.json',
      'src/userTestFixtures.ts',
      'src/contest.ts',
      'API_SPEC.md',
    ].map(classifyChangedFile),
  ).toEqual(['generated', 'generated', 'generated', 'mocks', 'code', 'docs'])
})
