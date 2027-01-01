import { type MouseEvent, useEffect, useState } from 'react'
import { useKnownChatCapabilities } from '@/lib/chat-capabilities'
import { engineIsHere } from '@/lib/engines'
import { errText } from '@/lib/errors'
import { getIiiClient, type IiiClient } from '@/lib/iii-client'
import { requestPanelOpen } from '@/lib/panel-context'
import { serversLocalhost } from '@/lib/running-servers'

const isMac = () => /mac|iphone|ipad/i.test(navigator.platform)

/** Whether `localhost` here is the engine's: this is its computer. */
function useEngineIsHere(): boolean {
  const [here, setHere] = useState(false)
  useEffect(() => {
    let over = false
    getIiiClient()
      .then(({ connection }) => {
        if (!over && connection) setHere(engineIsHere(connection))
      })
      .catch(() => {})
    return () => {
      over = true
    }
  }, [])
  return here
}

/**
 * Opens an address of the servers' computer: in iii's browser, if it runs
 * there, or with Cmd, Ctrl or the middle button in the person's own, which is
 * only right on that same computer.
 */
export function useOpenServer(): {
  open: (url: string, event: MouseEvent) => void
  /** What a click does, for the tooltip. */
  hint: string
  error: string | null
} {
  const { browser: iii } = useKnownChatCapabilities()
  const here = useEngineIsHere()
  const [error, setError] = useState<string | null>(null)
  const beside = "Open in iii's browser, beside the chat"
  return {
    error,
    hint: iii
      ? here
        ? `${beside}. ${isMac() ? '⌘-click' : 'Ctrl-click'} for your own.`
        : beside
      : here
        ? 'Open in your browser'
        : '',
    open: (url, event) => {
      // The right button opens the panel's list.
      if (event.button > 1) return
      const wantsOwn = event.metaKey || event.ctrlKey || event.button === 1
      if (here && (wantsOwn || !iii)) {
        window.open(url, '_blank', 'noopener,noreferrer')
        return
      }
      setError(
        iii
          ? null
          : 'It runs on another computer. Install the browser worker to open it from here.',
      )
      if (!iii) return
      openInIiiBrowser(url).then(setError, (err: unknown) =>
        setError(`Couldn't open it: ${errText(err)}`),
      )
    },
  }
}

/**
 * Whether iii's browser is known to mean another `localhost`. A browser worker
 * that doesn't name its own says nothing about it.
 */
async function meansAnotherLocalhost(client: IiiClient): Promise<boolean> {
  const servers = serversLocalhost()
  if (!servers) return false
  const { localhost } = await client
    .call<{ localhost?: string }>('browser::sessions::list', {})
    .catch(() => ({ localhost: undefined }))
  return localhost !== undefined && localhost !== servers
}

/**
 * Open `url` in a new tab of iii's browser, beside the chat; why not, when
 * another program could answer there.
 */
async function openInIiiBrowser(url: string): Promise<string | null> {
  const client = await getIiiClient()
  if (await meansAnotherLocalhost(client))
    return "iii's browser runs on another machine or in another container than this server, so it can't open it."
  const { session_id } = await client.call<{ session_id: string }>(
    'browser::sessions::start',
    // The page shows it, so no preview of it floats up as well.
    { url, preview: false },
  )
  requestPanelOpen({ pageId: 'browser', context: { sessionId: session_id } })
  return null
}
