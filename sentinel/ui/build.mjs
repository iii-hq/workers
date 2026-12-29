import { buildWorkerUi } from '@iii-dev/console-ui/build-worker-ui'

await buildWorkerUi({
  scope: 'sentinel',
  pageModules: {
    'page-body.tsx': ['src/api.ts', 'src/shared.ts', 'src/settings/catalog.js', 'src/settings/useModelCatalog.ts'],
  },
  lint: { strict: true },
})
