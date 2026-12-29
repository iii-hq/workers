import { buildWorkerUi } from '@iii-dev/console-ui/build-worker-ui'

await buildWorkerUi({
  scope: 'iii-directory',
  pageModules: {
    'page-body.tsx': [
      'src/kits/api.ts',
      'src/kits/model.ts',
      'src/kits/parts.tsx',
      'src/lib/format.ts',
      'src/page/library-model.ts',
      'src/page/title.ts',
    ],
  },
  lint: { strict: true },
})
