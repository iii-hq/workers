import type { ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it, vi } from 'vitest'
import type { SessionCronTask } from '../lib/api'

vi.mock('@iii-dev/console-ui', async () => {
  const { createElement } = await import('react')
  const none = () => null
  const known: Record<string, unknown> = {
    Button: ({ variant, children }: { variant: string; children?: ReactNode }) =>
      createElement('button', { type: 'button', 'data-variant': variant }, children),
  }
  return new Proxy(known, {
    get: (t, k) => (k === 'then' ? undefined : (t[k as string] ?? none)),
    has: (_, k) => k !== 'then',
  })
})

import { TaskDetail } from './detail'

it('Remove is the last button of a schedule and never its main one', () => {
  const task: SessionCronTask = {
    sessionId: 's',
    observerId: 'o',
    expression: '0 */5 * * * *',
    label: 'Backup',
    conditions: [],
    once: false,
    fires: 3,
    createdAt: 0,
  }
  const none = () => undefined
  const html = renderToStaticMarkup(
    <TaskDetail
      task={task}
      now={new Date(0)}
      onReplace={none}
      onRemove={none}
      onCopyId={none}
      onOpenConversation={none}
    />,
  )
  const buttons = [...html.matchAll(/data-variant="(\w+)">([^<]+)</g)].map(([, variant, name]) => [name, variant])
  expect(buttons).toEqual([
    ['Open conversation', 'ghost'],
    ['Copy id', 'ghost'],
    ['Replace', 'ghost'],
    ['Remove', 'ghost'],
  ])
})
