import { buildWorkerUi } from '@iii-dev/console-ui/build-worker-ui'

await buildWorkerUi({
  scope: 'control-plane',
  lint: { strict: true },
  // The sheet of @iii-dev/native-ui-web/parts, all under its own root class.
  allowUnscopedSelectors: ['.nui-root'],
})
