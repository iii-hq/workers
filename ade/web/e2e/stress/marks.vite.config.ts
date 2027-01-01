import { fileURLToPath, URL } from 'node:url'
import { mergeConfig } from 'vite'
import base from '../../vite.config'

/** The transcript page as a production build: what `marks.config.ts` serves. */
export default mergeConfig(base, {
  build: {
    outDir: fileURLToPath(
      new URL('../../../../target/console-marks/dist', import.meta.url),
    ),
    emptyOutDir: true,
    reportCompressedSize: false,
    rollupOptions: {
      input: fileURLToPath(
        new URL('../../transcript-stress.html', import.meta.url),
      ),
    },
  },
  // The page has no engine, so nothing it asks for may reach a running one.
  preview: { proxy: {} },
})
