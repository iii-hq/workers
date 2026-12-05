// node test/build-bundle.mjs <entry> <outfile> <ns>: buildNativeUi in a process of its own (esbuild cannot
// run inside a jsdom test environment).
import { buildNativeUi } from '@iii-dev/native-ui/build'

const [entry, outfile, ns] = process.argv.slice(2)
await buildNativeUi({ entry, outfile, ns, smoke: false, log: { ...console, warn: () => {} } })
