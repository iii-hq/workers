import { useLayoutEffect } from 'react'
import {
  attachmentsFromFiles,
  splitOversized,
} from '@/lib/attachments/from-files'
import { standInForComposer } from '@/lib/composer-insert'
import type { MessageAddition } from './message-draft'

/**
 * Nothing a page hands over is the person's answer: it joins the message, or
 * goes out as one of its own when that is what was asked. While a question
 * waits for a pause the box still holds the message, and only such a send is
 * kept from it.
 */
export function useInsertsIntoMessage({
  composerId,
  asking,
  waiting,
  addToMessage,
  sendMessage,
  notify,
}: {
  composerId: string
  /** A question has the composer. */
  asking: boolean
  /** One waits until the person pauses, or a card takes messages. */
  waiting: boolean
  addToMessage: (addition: MessageAddition) => void
  sendMessage: (text: string) => void
  notify: (text: string) => void
}): void {
  useLayoutEffect(() => {
    if (!asking && !waiting) return
    return standInForComposer(composerId, {
      insert: ({ text, inline, submit }) => {
        if (submit) sendMessage(text)
        else if (!asking) return false
        else {
          const join = inline ? 'inline' : 'line'
          addToMessage({ text, join, attachments: [] })
        }
        return true
      },
      attach: (files) => {
        if (!asking) return false
        void attachmentsFromFiles(files).then((picked) => {
          const { fit, notice } = splitOversized(picked)
          if (fit.length > 0) addToMessage({ text: '', attachments: fit })
          if (notice) notify(notice)
        })
        return true
      },
    })
  }, [asking, waiting, composerId, addToMessage, sendMessage, notify])
}
