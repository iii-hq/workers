import { buildWorkerUi } from '@iii-dev/console-ui/build-worker-ui'

// Asset paths keep console/…; the content function uses the ade:: namespace.
await buildWorkerUi({
  scope: 'console',
  entryPoints: ['config-form.tsx', 'catalog-page.tsx', 'workspace-proposal.tsx', 'styles.css'],
  lint: { strict: true },
  // The live lists draw only what changed. The forms gained nothing from it, so
  // they stay as they are. `leftOut` may only go down.
  reactCompiler: { files: ['catalog-page.tsx', 'src/catalog'], leftOut: 9 },
})
