import { fileURLToPath } from 'node:url'
import { mergeConfig } from 'vitest/config'
import base from './vite.config'
const pkg = (p: string) => fileURLToPath(new URL(`../../packages/${p}`, import.meta.url))
export default mergeConfig(typeof base === 'function' ? (base as any)({ command: 'serve', mode: 'test' }) : base, {
  resolve: { alias: [
    { find: /^@iii-dev\/console-ui\/(format|hooks|ui-classes|configuration|agent-symbol|token-names|component-names)$/, replacement: pkg('console-ui') + '/$1.mjs' },
    { find: /^@iii-dev\/console-ui$/, replacement: pkg('console-ui/index.js') },
  ] },
})
