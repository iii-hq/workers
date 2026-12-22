import { describe, expect, it } from 'vitest'
import type { FunctionCallMessage } from '@/types/chat'
import { CoderFunctionView } from '../index'

function pending(input: unknown): FunctionCallMessage {
  return {
    functionId: 'coder::update-file',
    input,
    pendingApproval: true,
  } as unknown as FunctionCallMessage
}

describe('CoderFunctionView.tryRenderPreview', () => {
  it('returns null for a request the preview cannot parse, so the raw request shows', () => {
    expect(
      CoderFunctionView.tryRenderPreview(
        pending({
          files: [
            {
              path: 'a',
              ops: [{ from_line: 1, to_line: 2, new_content: 'x' }],
            },
          ],
        }),
      ),
    ).toBeNull()
    expect(
      CoderFunctionView.tryRenderPreview(pending({ path: 'a', ops: [] })),
    ).toBeNull()
  })

  it('renders the preview for an op whose missing `op` the worker infers', () => {
    expect(
      CoderFunctionView.tryRenderPreview(
        pending({
          files: [{ path: 'a', ops: [{ from_line: 1, to_line: 40 }] }],
        }),
      ),
    ).not.toBeNull()
  })
})
