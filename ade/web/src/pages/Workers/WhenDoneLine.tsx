import { errorMessage } from '@iii-dev/console-ui/format'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import { useCallback, useEffect, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import type { ExtensionIii } from '@/types/injectable-ui'
import { Notice } from './components/kit'
import { type Change, type Pending, pendingText } from './when-done'

const prefix = 'ade::compose::when-done::'

export function useWhenDone(iii: ExtensionIii) {
  const { data, refresh, error } = useWorkerLive<{ current: Pending | null }>({
    iii,
    sources: [`${prefix}on-changed`],
    handlerId: 'iii::console::workers::when-done',
    fetch: () => iii.call(`${prefix}get`, {}),
  })
  const [failure, setFailure] = useState<string | null>(null)
  const [sending, setSending] = useState(false)
  useEffect(
    () =>
      iii.addConnectionStateListener((state) => {
        if (state === 'connected') refresh()
      }),
    [iii, refresh],
  )
  const send = useCallback(
    async (
      action: 'start' | 'now' | 'cancel',
      input: Change | { id: string },
    ) => {
      setFailure(null)
      setSending(true)
      try {
        await iii.call(`${prefix}${action}`, input)
      } catch (cause) {
        setFailure(errorMessage(cause))
      } finally {
        setSending(false)
        refresh()
      }
    },
    [iii, refresh],
  )
  const start = useCallback(
    (change: Change) => void send('start', change),
    [send],
  )
  const current = data?.current
  const message = current && pendingText(current)
  const line = (
    <>
      {failure ? (
        <Notice
          variant="alert"
          role="alert"
          headline={failure}
          className="mx-3 my-2"
          action={
            <Button variant="secondary" onClick={() => setFailure(null)}>
              Dismiss
            </Button>
          }
        />
      ) : null}
      {current && message ? (
        <div className="flex max-h-48 shrink-0 flex-wrap items-center gap-2 overflow-y-auto border-b bg-muted px-4 py-2 font-inter text-body text-foreground">
          <span className="min-w-0 flex-1 basis-64 wrap-anywhere" role="status">
            {message.text}
          </span>
          <div className="ml-auto flex shrink-0 items-center gap-2">
            {current.phase === 'waiting' ? (
              <Button
                size="lg"
                variant="secondary"
                disabled={sending}
                onClick={() => void send('now', { id: current.id })}
              >
                {message.now}
              </Button>
            ) : null}
            {current.phase !== 'running' ? (
              <Button
                size="lg"
                variant="ghost"
                disabled={sending}
                onClick={() => void send('cancel', { id: current.id })}
              >
                {current.phase === 'failed' ? 'Dismiss' : 'Cancel'}
              </Button>
            ) : null}
          </div>
        </div>
      ) : null}
    </>
  )
  return { line, start: data && !error && !sending ? start : undefined }
}
