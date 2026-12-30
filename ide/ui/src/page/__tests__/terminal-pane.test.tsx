import type { ReactElement, ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'

// The real components are supplied by the Console import map, not Node.
vi.mock('@iii-dev/console-ui', () => ({
  EmptyState: ({ title, description, action }: { title: string; description: string; action: { label: string } }) => (
    <div data-c="EmptyState">
      {title}: {description} [{action.label}]
    </div>
  ),
  StatusBar: ({ children }: { children: ReactNode }) => <div>{children}</div>,
  Tooltip: ({ children }: { children: ReactNode }) => children,
  TooltipTrigger: ({ render }: { render?: ReactElement }) => render ?? null,
  TooltipContent: () => null,
}))

import { type TerminalSession, TerminalPane } from '../TerminalPane'

const noop = () => undefined
const session = (over: Partial<TerminalSession>): TerminalSession => ({
  atBottom: true,
  opened: false,
  cwd: '/project',
  error: null,
  focus: noop,
  jumpToLatest: noop,
  restart: noop,
  startFresh: noop,
  forget: noop,
  close: async () => null,
  setContainer: noop,
  status: 'ready',
  ...over,
})
const html = (over: Partial<TerminalSession>) => renderToStaticMarkup(<TerminalPane session={session(over)} />)

describe('TerminalPane', () => {
  it('gives the pane to the reason when no terminal opened', () => {
    const refused = html({ status: 'error', error: 'No shell there.' })
    expect(refused).toContain('Unable to open a terminal: No shell there. [Try again]')
    expect(refused).not.toContain('shui-terminal-status')
    expect(refused).not.toContain('shui-terminal-error')
    // Mounted all the same: the session it opens on a retry draws in it.
    expect(refused).toMatch(/class="shui-xterm"[^>]*hidden=""/)
  })

  it('keeps the output of a session that failed later', () => {
    const failed = html({ status: 'error', error: 'Write failed.', opened: true })
    expect(failed).not.toContain('EmptyState')
    expect(failed).toContain('Session failed')
    expect(failed).toContain('Write failed.')
    expect(failed).not.toContain('hidden=""')
  })
})
