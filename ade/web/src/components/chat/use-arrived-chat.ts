import { useEffect } from 'react'

export interface ArrivedStart {
  model?: string
  workingDir?: string
}

/** What was decided for each, by chat: it outlives a look at another one.
 *  `own` is the model it came with, while another stands in for it. */
const decided = new Map<string, { own: string | null; now: string }>()

/**
 * The model of an unsent chat that came along from another engine. Decided
 * once: it keeps its own when this engine has it, else gets the one a new
 * chat starts on. Its own comes back if its provider only started later and
 * the person picked no other meanwhile.
 */
export function useArrivedModel({
  id,
  model,
  ready,
  options,
  startingModel,
  onStart,
}: {
  /** The arrived chat, `null` while this is no such chat. */
  id: string | null
  model: string | null
  /** The list is this chat's harness's, and has been read. */
  ready: boolean
  options: readonly { id: string }[]
  startingModel: string | null
  onStart: (id: string, start: ArrivedStart) => void
}): void {
  useEffect(() => {
    if (!id || !ready) return
    const has = (wanted: string | null) =>
      options.some((option) => option.id === wanted)
    const last = decided.get(id)
    if (!last) {
      const next = has(model) ? model : startingModel
      if (!next) return
      decided.set(id, { own: next === model ? null : model, now: next })
      if (next !== model) onStart(id, { model: next })
      return
    }
    if (!last.own) return
    // Another one was picked: that is the person's word from then on.
    if (model !== last.now && model !== last.own) {
      decided.set(id, { ...last, own: null })
    } else if (has(last.own)) {
      decided.set(id, { own: null, now: last.own })
      if (model !== last.own) onStart(id, { model: last.own })
    }
  }, [id, model, ready, options, startingModel, onStart])
}
