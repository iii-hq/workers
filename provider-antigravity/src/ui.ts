/**
 * The ADE setup screen on the bus, the way claude-code serves its page: one content function
 * serving both assets, and one `ade::ui::asset` observer per asset (args `{ kind, path }`, target
 * the content function). The observers live with this worker's connection, so the screen appears
 * and disappears with the worker.
 */

import type { IIIClient } from 'iii-sdk'
import { INSTALL_COMMAND } from './antigravity.ts'
import { CONFIG_ID } from './configuration.ts'
import { PAGE_JS, STYLES_CSS } from './ui-page.ts'

const WORKER = 'provider-antigravity'
const ASSET_FN = 'ade::ui::asset'

export function registerUi(iii: IIIClient): void {
  // The provider card links to the Settings entry, whose id Compose picks.
  const prelude = `const CONFIG_ID = ${JSON.stringify(CONFIG_ID)};\nconst INSTALL_COMMAND = ${JSON.stringify(INSTALL_COMMAND)};\n`
  const files: Record<string, { content: string; content_type: string }> = {
    [`${WORKER}/page.js`]: { content: `${prelude}${PAGE_JS}`, content_type: 'text/javascript' },
    [`${WORKER}/styles.css`]: { content: STYLES_CSS, content_type: 'text/css' },
  }

  iii.registerFunction(
    `${WORKER}::ui-content`,
    async ({ path }: { path: string }) => {
      const file = files[path]
      if (!file) throw new Error(`unknown ui asset: ${path}`)
      return file
    },
    {
      description: 'Console UI asset content (console plumbing).',
      request_format: { type: 'object', required: ['path'], properties: { path: { type: 'string' } } },
      response_format: {
        type: 'object',
        required: ['content'],
        properties: { content: { type: 'string' }, content_type: { type: 'string' } },
      },
      metadata: { internal: true, trace_hidden: true },
    },
  )

  // Styles first, so the form never paints unstyled.
  const observed = [
    { kind: 'style', path: `${WORKER}/styles.css` },
    { kind: 'script', path: `${WORKER}/page.js` },
  ]
  for (const args of observed) {
    iii.observe({ function_id: ASSET_FN, args }, `${WORKER}::ui-content`).onStateChange((state, reason) => {
      if (state !== 'error') return
      console.warn(
        `console ui asset ${args.path} rejected: ${reason?.code ?? 'OBSERVER_ERROR'} ${reason?.message ?? ''}`,
      )
    })
  }
}
