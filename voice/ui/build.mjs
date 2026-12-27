import { buildWorkerUi } from '@iii-dev/console-ui/build-worker-ui'

await buildWorkerUi({ scope: 'voice', lint: { strict: true },
  // The words that are read stand in the console's own messages.
  allowUnscopedSelectors: ['::highlight(voice-read-'],
})
