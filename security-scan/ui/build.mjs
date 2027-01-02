import { buildWorkerUi } from '@iii-dev/console-ui/build-worker-ui'

await buildWorkerUi({ scope: 'security-scan', pageModules: { 'page-body.tsx': [] }, lint: { strict: true } })
