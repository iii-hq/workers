import { useCallback, useEffect, useRef, useState } from 'react'
import { getIiiClient } from '@/lib/iii-client'
import {
  listWays,
  onWaysChanged,
  sameActivation,
  sameWay,
  type Way,
  type Ways,
} from '@/lib/notices/ways'
import { subscribeObserved } from '@/lib/observe-events'

/** Only while Settings is open. Replies, including failures, can follow an event. */
export function useNotificationWays() {
  const [value, setValue] = useState<Ways>()
  const [delivery, setDelivery] = useState<{
    way: Way
    result: NonNullable<Ways['sent']> | 'test-refused'
  }>()
  const [failed, setFailed] = useState(false)
  const [readFailed, setReadFailed] = useState(false)
  const retry = useRef<ReturnType<typeof setTimeout>>(undefined)
  const [busy, setBusy] = useState(false)
  const writing = useRef(false)
  const refreshAfterWrite = useRef(false)
  const sequence = useRef(0)

  const read = useCallback(async function refresh() {
    clearTimeout(retry.current)
    if (writing.current) {
      refreshAfterWrite.current = true
      return
    }
    const request = ++sequence.current
    try {
      const next = await listWays()
      if (sequence.current !== request) return
      setReadFailed(false)
      setValue(next)
    } catch {
      if (sequence.current !== request) return
      setReadFailed(true)
      retry.current = setTimeout(refresh, 5_000)
    }
  }, [])

  useEffect(() => {
    let stopped = false
    const stop = onWaysChanged(read)
    let offConnection = () => {}
    let offCatalogue = () => {}
    let settle: ReturnType<typeof setTimeout> | undefined
    void getIiiClient()
      .then((client) => {
        if (stopped) return
        let connected = true
        offConnection = client.addConnectionStateListener((state) => {
          if (!connected && state === 'connected') void read()
          connected = state === 'connected'
        })
        // A worker can offer or withdraw a way without changing the one that's on.
        return subscribeObserved(
          'engine::on-functions-changed',
          {},
          () => {
            clearTimeout(settle)
            settle = setTimeout(read, 300)
          },
          { client },
        ).then((off) => {
          if (stopped) off()
          else offCatalogue = off
        })
      })
      .catch(() => {})
    // Quiet hours have no switch event. Pick up edits from another console.
    window.addEventListener('focus', read)
    void read()
    return () => {
      stopped = true
      sequence.current++
      clearTimeout(retry.current)
      stop()
      offConnection()
      offCatalogue()
      clearTimeout(settle)
      window.removeEventListener('focus', read)
    }
  }, [read])

  const save = async (
    write: () => Promise<Ways>,
    about?: { way: Way; test?: boolean },
  ) => {
    if (writing.current) return
    writing.current = true
    const request = ++sequence.current
    clearTimeout(retry.current)
    setReadFailed(false)
    setBusy(true)
    setFailed(false)
    setDelivery(undefined)
    try {
      const next = await write()
      if (request !== sequence.current) return
      setValue(next)
      if (about && next.sent && next.on && sameWay(about.way, next.on)) {
        if (about.test && !sameActivation(about.way, next.on)) return
        setDelivery({
          way: next.on,
          result:
            about.test && next.sent === 'refused' ? 'test-refused' : next.sent,
        })
      }
    } catch {
      // The write can have taken effect even if its reply never made it.
      setFailed(true)
      refreshAfterWrite.current = true
    } finally {
      writing.current = false
      setBusy(false)
      if (request === sequence.current && refreshAfterWrite.current) {
        refreshAfterWrite.current = false
        void read()
      }
    }
  }

  // Keep the first answer through our own switch event, never across activations.
  const result =
    delivery && sameActivation(delivery.way, value?.on)
      ? delivery.result
      : undefined
  return { value, result, busy, failed: failed || readFailed, save }
}
