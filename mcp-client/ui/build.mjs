import { buildWorkerUi } from '@iii-dev/console-ui/build-worker-ui'

await buildWorkerUi({
  scope: 'mcp-client',
  pageModules: { 'page-body.tsx': [] },
  lint: { strict: true },
})
