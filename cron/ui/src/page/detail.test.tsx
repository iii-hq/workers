import type { ReactElement, ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it, vi } from 'vitest'
import type { SessionCronTask } from '../lib/api'

vi.mock('@iii-dev/console-ui', () => ({
  Button: ({ variant, children }: { variant: string; children: ReactNode }): ReactElement => (
    <button type="button" data-variant={variant}>
      {children}
    </button>
  ),
  ConfirmDialog: () => null,
  IconButton: ({ label }: { label: string }) => <button type="button" aria-label={label} />,
  JsonHighlight: () => null,
  StatusDot: () => null,
  uiClasses: {},
}))

const { TaskDetail } = await import('./detail')

const task: SessionCronTask = { sessionId: 's', observerId: 'sub_1', expression: '0 0 3 * * *', label: 'Nightly copy', conditions: [], once: false, fires: 0, createdAt: 0 }

it('Remove is the quietest thing a schedule offers, and the last', () => {
  const nothing = () => undefined
  const html = renderToStaticMarkup(
    <TaskDetail task={task} now={new Date(0)} onReplace={nothing} onRemove={nothing} onCopyId={nothing} onOpenConversation={nothing} />,
  )
  const buttons = [...html.matchAll(/data-variant="(\w+)">([^<]+)</g)].map((m) => [m[2], m[1]])
  expect(buttons).toEqual([
    ['Open conversation', 'secondary'],
    ['Replace', 'ghost'],
    ['Remove', 'ghost'],
  ])
})
