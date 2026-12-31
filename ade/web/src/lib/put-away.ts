/**
 * The rows of the new chat that were put away. Kept with the engine, so they
 * are gone on every device; this browser's copy shows at once and stands in
 * where there is no state worker.
 */
import { useEffect } from 'react'
import { browserListState } from '@/lib/browser-list-state'
import { getIiiClient } from '@/lib/iii-client'
import {
  joinPutAway,
  type NewChatRow,
  type PutAway,
  parsePutAway,
} from './new-chat-rows'

const STORAGE_KEY = 'iii-new-chat-put-away'
const PLACE = { scope: 'ade_new_chat', key: 'put_away' }
const CHANGED_HANDLER = 'iii::console::new_chat_put_away'

const putAway = browserListState<PutAway>(
  STORAGE_KEY,
  () => {
    try {
      return parsePutAway(
        JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? '{}'),
      )
    } catch {
      return {}
    }
  },
  (value) => {
    try {
      window.localStorage.setItem(STORAGE_KEY, JSON.stringify(value))
    } catch {
      /* Private mode or a full store: it lasts as long as the page. */
    }
  },
)

/** What was put away, here or on another device, while `live`. */
export function usePutAway(live: boolean): PutAway {
  useEffect(() => {
    if (!live) return
    let over = false
    let stop: (() => void) | undefined
    void getIiiClient()
      .then((client) => {
        if (over) return
        const read = () =>
          client.call('state::get', PLACE).then(
            (stored) => {
              if (over) return
              const theirs = parsePutAway(stored)
              const mine = putAway.read()
              const all = joinPutAway(mine, theirs)
              putAway.update(() => all)
              // What was put away while the engine was not there to hear it.
              const owed = Object.entries(all).filter(
                ([key]) => !(key in theirs),
              )
              if (owed.length > 0) write(Object.fromEntries(owed), [])
            },
            // No state worker, or no answer: this browser's copy stands.
            () => undefined,
          )
        const off = client.on(CHANGED_HANDLER, () => void read())
        const unobserve = client.observe(
          {
            function_id: 'state::on-changed',
            filters: {
              'input.scope': { $eq: PLACE.scope },
              'input.key': { $eq: PLACE.key },
            },
          },
          `${CHANGED_HANDLER}::${client.browserId}`,
        )
        stop = () => {
          unobserve()
          off()
        }
        void read()
      })
      .catch(() => undefined)
    return () => {
      over = true
      stop?.()
    }
  }, [live])
  return putAway.use()
}

export function putRowAway(row: NewChatRow): void {
  const entry = { [row.key]: Date.now() }
  const before = Object.keys(putAway.read())
  putAway.update((mine) => joinPutAway(mine, entry))
  const kept = putAway.read()
  write(
    entry,
    before.filter((key) => !(key in kept)),
  )
}

/** Merged, so another device's at the same moment is not lost. */
function write(added: PutAway, forgotten: string[]): void {
  void getIiiClient()
    .then((client) =>
      client.call('state::update', {
        ...PLACE,
        ops: [
          { type: 'merge', path: [], value: added },
          ...forgotten.map((path) => ({ type: 'remove', path })),
        ],
      }),
    )
    // Kept here meanwhile; the next read tells the engine.
    .catch(() => undefined)
}
