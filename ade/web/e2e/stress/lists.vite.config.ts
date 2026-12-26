import { fileURLToPath, URL } from 'node:url'
import { mergeConfig } from 'vite'
import base from '../../vite.config'

/**
 * The stress page of the two lists as a production build, with the console's
 * own plugins: what `lists.config.ts` serves to the browser. An unbundled dev
 * page costs several seconds of processor time per load, and React's
 * development build draws slower than the one people use.
 */
export default mergeConfig(base, {
  build: {
    outDir: fileURLToPath(
      new URL('../../../../target/console-lists/dist', import.meta.url),
    ),
    emptyOutDir: true,
    // Vite's own size report, over every code highlighter: nobody reads it.
    reportCompressedSize: false,
    rollupOptions: {
      input: fileURLToPath(
        new URL('../../transcript-stress.html', import.meta.url),
      ),
    },
  },
})
