import { buildWorkerUi } from '@iii-dev/console-ui/build-worker-ui'

await buildWorkerUi({
  scope: 'eval',
  // The palette uses the same client factory and row labels.
  pageModules: {
    'page-body.tsx': [
      'src/api.ts',
      'src/model.ts',
      'src/page/monitor/settings-model.ts',
      'src/page/monitor/shell-state.ts',
      'src/page/monitor/time.ts',
    ],
  },
  lint: { strict: true },
})
