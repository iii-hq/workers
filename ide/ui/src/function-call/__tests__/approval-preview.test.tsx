import type { FunctionCallMessage, Host } from '@iii-dev/console-ui'
import type { ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it, vi } from 'vitest'

vi.mock('@iii-dev/console-ui', () => {
  const tag = ({ children }: { children?: ReactNode }) => <span>{children}</span>
  return {
    Chip: tag,
    MetaRow: () => null,
    TerminalCommandLine: ({ command }: { command: string }) => (
      <code>{command}</code>
    ),
    TerminalStream: () => null,
    uiClasses: {},
  }
})

import { createShellCallRenderer } from '../index'

it.each(['shell::exec', 'shell::exec_bg'])(
  'the approval card of %s shows all of the command',
  (functionId) => {
    const renderer = createShellCallRenderer({} as Host)
    const message: FunctionCallMessage = {
      id: 'm',
      role: 'function-call',
      functionId,
      description: 'Clean up',
      input: { command: 'rm', args: ['-rf', 'build', 'x'.repeat(300)] },
      pendingApproval: true,
      createdAt: 0,
    }
    const card = renderToStaticMarkup(renderer.tryRenderPreview?.(message))
    expect(card).toContain(`rm -rf build ${'x'.repeat(300)}`)
    expect(card).not.toContain('Clean up')
  },
)
