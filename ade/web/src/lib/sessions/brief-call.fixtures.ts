import { briefOf } from '@iii-dev/console-ui/result-brief'
import { applyEntryUpsert, transcriptToMessages } from './entry-mapper'
import type { ContentBlock, TranscriptItem } from './types'

/** The same call as a full read, a page asking for briefs and a range read. */
export function briefCall(
  functionId: string,
  details: unknown,
  calledAs = functionId,
  content: ContentBlock[] = [{ type: 'text', text: JSON.stringify(details) }],
) {
  const call: TranscriptItem = {
    entry_id: 'e_assistant',
    message: {
      role: 'assistant',
      stop_reason: 'function_call',
      model: 'model',
      provider: 'provider',
      timestamp: 1,
      content: [
        {
          type: 'function_call',
          id: 'call',
          function_id: calledAs,
          arguments: { command: 'make' },
        },
      ],
    },
  }
  const message = {
    role: 'function_result' as const,
    function_id: functionId,
    function_call_id: 'call',
    content,
    details,
    is_error: false,
    timestamp: 2,
  }
  const result = { entry_id: 'e_result', message }
  const brief = briefOf(message)
  const page = brief
    ? {
        ...result,
        elided: true,
        brief,
        message: { ...message, content: [], details: null },
      }
    : result
  const [whole] = transcriptToMessages([call, result])
  const [closed] = transcriptToMessages([call, page])
  const [opened] = applyEntryUpsert(applyEntryUpsert([closed], call), result)
  if (
    whole.role !== 'function-call' ||
    closed.role !== 'function-call' ||
    opened.role !== 'function-call'
  )
    throw new Error('expected a call')
  return { whole, closed, opened }
}
