import type { FunctionCallRenderer, PageRegistration } from '@iii-dev/console-ui'
import { act, Activity } from 'react'
import { expect, it, vi } from 'vitest'
import setup from '../../page'
import { alerts } from '../fixtures/alerts'
import { base, following } from '../fixtures/base'
import type { Alerts } from '../types'
import * as components from './console-ui-mock'
import { fakeHost } from './host'
import { click, el, root, text, usePage } from './util'

usePage()

it('loads on open, sharing one status observer with the card, and checks the remembered bell before use', async () => {
  const read = vi.fn(async (): Promise<Alerts> => ({ alerts }))
  const h = fakeHost(base, { 'iii-cloud::alerts': read })
  const load = vi.fn(() => import('../../page-body'))
  Object.assign(h.host, { components, importModule: load })
  setup(h.host)
  expect(load).not.toHaveBeenCalled()
  const { render: Page } = vi.mocked(h.host.pages.register).mock.calls[0][0] as PageRegistration
  const renderer: FunctionCallRenderer = vi.mocked(h.host.functionCalls.register).mock.calls[0][0]
  const card = renderer.tryRender({
    id: 'm1',
    role: 'function-call',
    functionId: 'iii-cloud::deploy',
    input: {},
    output: { content: [], details: following },
    createdAt: 0,
  })
  const show = (mode: 'visible' | 'hidden') =>
    act(async () => {
      root.render(
        <Activity mode={mode}>
          {card}
          <Page panelSide="left" tabId="cloud" />
        </Activity>,
      )
    })
  await show('visible')
  await act(async () => void (await load.mock.results[0].value))
  expect(load).toHaveBeenCalledWith('iii-cloud/page-body.js')
  expect(h.observed.filter((o) => o.source === 'iii-cloud::on-change')).toHaveLength(1)
  const bell = () => el.querySelector('button[aria-label^="Alerts:"]')
  await click(bell())
  const push = [...h.handlers].find(([id]) => id.includes('::alerts::bell::'))?.[1]
  act(() => {
    push?.({ kind: 'alerts', rev: 5, record: { alerts: alerts.slice(0, 1) } })
    push?.({ kind: 'alerts', rev: 4, record: { alerts: [] } })
  })
  expect(bell()?.textContent).toBe('1')
  expect(read).toHaveBeenCalledTimes(1)

  await show('hidden')
  expect(h.handlers.size).toBe(0)
  let answer!: (data: Alerts) => void
  read.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        answer = resolve
      }),
  )
  await show('visible')
  expect(load).toHaveBeenCalledTimes(1)
  expect(bell()?.textContent).toBe('1')
  expect(text()).toContain('Updating…')
  const row = () => el.querySelector<HTMLButtonElement>('.cl-bellmenu [role=menuitem]')
  expect(row()?.disabled).toBe(true)
  await act(async () => answer({ alerts }))
  expect(row()?.disabled).toBe(false)
  expect([...h.handlers.keys()].filter((id) => id.includes('::alerts::bell::'))).toHaveLength(1)
})
