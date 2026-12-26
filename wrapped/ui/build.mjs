import { buildWorkerUi } from '@iii-dev/console-ui/build-worker-ui'

await buildWorkerUi({
  scope: 'wrapped',
  // The story is a poster in its own colours and its own large, bold type, the
  // same in both themes, so the rules for controls do not fit it.
  lint: { disable: ['font-weight', 'hex-color', 'motion-literal', 'no-inline-svg', 'radius', 'shadow', 'keyframes-shared'] },
})
