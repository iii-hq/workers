/** The words on the row of a call that makes or reads a picture. */

import type { FunctionCallMessage, FunctionCallRowSummary } from '@iii-dev/console-ui'
import { actionTitle, callState, namedFiles } from '@iii-dev/console-ui/row-words'

/** `saved`: where the answer says the picture is. */
export function imageRowSummary(message: FunctionCallMessage, saved?: string): FunctionCallRowSummary | null {
  const state = callState(message)
  // One call makes one picture: the worker asks for no more.
  if (message.functionId.endsWith('::image::generate')) {
    const title = actionTitle(state, ['make', 'making', 'made'], 'a picture')
    return saved ? { title, link: { text: 'a picture', to: { file: saved } } } : { title }
  }
  const input = message.input as { path?: unknown } | null | undefined
  const file = namedFiles([saved ?? input?.path])
  if (!file) return null
  const title = actionTitle(state, ['look at', 'looking at', 'looked at'], file.thing)
  // The answer has the whole path; the one asked for may be a bare name.
  return saved && file.link ? { title, link: file.link } : { title }
}
