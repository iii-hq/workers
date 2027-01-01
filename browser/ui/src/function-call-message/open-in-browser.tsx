import { Button, type Host } from '@iii-dev/console-ui'
import { ExternalLink } from '@iii-workers/icons'
import { useState } from 'react'
import { startBrowserSession } from '../lib/browser'

/**
 * "Open in browser" on a scrape result, the way the shell offers "View
 * file": one click brings up the browser page, which opens a tab on the URL
 * for its own chat. The transcript's chat is not known here, and the page that
 * comes up is the one beside it. A console without panels has no page to
 * bring up: there the tab opens by itself.
 */
export function OpenInBrowser({ host, url }: { host: Host; url: string }) {
  const [state, setState] = useState<'idle' | 'opening' | 'failed'>('idle')
  return (
    <Button
      variant="ghost"
      size="sm"
      className="br-ui-open-in-browser"
      disabled={state === 'opening'}
      aria-label={`Open ${url} in the browser page`}
      title={
        state === 'failed'
          ? 'Could not start a session; try again'
          : `Open ${url} in the browser page`
      }
      onClick={() => {
        if (host.panels) {
          host.panels.open({ pageId: 'browser', context: { type: 'new-tab', url } })
          return
        }
        setState('opening')
        startBrowserSession(host.iii, { url })
          .then(() => setState('idle'))
          .catch(() => setState('failed'))
      }}
    >
      <ExternalLink size={16} aria-hidden />
      <span>{state === 'opening' ? 'Opening…' : 'Open in browser'}</span>
    </Button>
  )
}
