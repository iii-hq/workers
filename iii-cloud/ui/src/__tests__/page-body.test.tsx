import type { FunctionCallRenderer, PageRegistration } from '@iii-dev/console-ui'
import { act, Activity } from 'react'
import { expect, it, vi } from 'vitest'
import setup from '../../page'
import { alerts } from '../fixtures/alerts'
import { base, connected, signedOut } from '../fixtures/base'
import type { Alerts, Connection } from '../types'
import * as components from './console-ui-mock'
import { fakeHost } from './host'
import { click, el, mount, root, text, usePage } from './util'

usePage()

it('loads on open, sharing one status observer with the card, and reads alerts on change', async () => {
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
    functionId: 'iii-cloud::connect',
    input: {},
    output: { content: [], details: connected },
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
  const filtered = () => h.observed.filter((o) => o.target.includes('::alerts::bell::'))
  expect(filtered()).toHaveLength(1)
  expect(filtered()[0].source).toEqual({
    function_id: 'iii-cloud::on-change',
    filters: { 'input.kind': { $eq: 'alerts' } },
  })
  const cardText = () => el.querySelector('.iii-cloud-fcard')?.textContent
  const account = () => el.querySelector('[aria-label^="Account:"]')?.getAttribute('aria-label')
  expect(cardText()).toContain('iii-cloud::connect')
  expect(account()).toContain('team iii')
  await act(async () => {
    h.handlers.get('iii::iii-cloud-ui::events::console-test')?.({
      kind: 'connection',
      id: 'current',
      record: { ...connected, teams: [{ ...connected.teams[0], name: 'Orchard' }] },
    })
  })
  expect(cardText()).toContain('Orchard')
  expect(account()).toContain('team Orchard')

  const bell = () => el.querySelector('button[aria-label^="Alerts:"]')
  await click(bell())
  const push = [...h.handlers].find(([id]) => id.includes('::alerts::bell::'))?.[1]
  read.mockResolvedValueOnce({ alerts: [] })
  await act(async () => push?.({ kind: 'alerts', rev: 4, record: { alerts } }))
  expect(read).toHaveBeenCalledTimes(2)
  expect(text()).toContain('Nothing from iii cloud right now')

  await show('hidden')
  expect(h.handlers.size).toBe(0)
  read.mockRejectedValueOnce(new Error('Cannot read alerts'))
  await show('visible')
  expect(load).toHaveBeenCalledTimes(1)
  expect(text()).toContain('Cannot read alerts')
  expect(text()).not.toContain('Nothing from iii cloud right now')
  await click(el.querySelector('.cl-bellmenu [role=menuitem]'))
  expect(bell()?.textContent).toBe(String(alerts.length))
  expect(filtered()).toHaveLength(2)
  expect([...h.handlers.keys()].filter((id) => id.includes('::alerts::bell::'))).toHaveLength(1)

  await act(async () => root.render(null))
  let answer!: (data: Alerts) => void
  read.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        answer = resolve
      }),
  )
  await show('visible')
  await click(bell())
  expect(text()).toContain('Updating…')
  expect(el.querySelector('.cl-bellmenu [role=menuitem]')).toBeNull()
  await act(async () => answer({ alerts }))
  expect(bell()?.textContent).toBe(String(alerts.length))
})

it('the bell belongs to the connected account', async () => {
  let answer!: (data: Alerts) => void
  const read = vi.fn(async (): Promise<Alerts> => ({ alerts: [] }))
  read.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        answer = resolve
      }),
  )
  const h = await mount(base, {}, { 'iii-cloud::alerts': read })
  const bell = () => el.querySelector('button[aria-label^="Alerts:"]')
  const connect = (record: Connection) =>
    act(async () => {
      h.handlers.get('iii::iii-cloud-ui::events::console-test')?.({ kind: 'connection', id: 'current', record })
    })

  expect(bell()?.getAttribute('aria-label')).toBe('Alerts: updating')
  const next = { ...connected, user: { id: 'u2', email: 'other@example.com', name: null } }
  await connect(next)
  expect(read).toHaveBeenCalledTimes(2)
  await act(async () => answer({ alerts }))
  expect(bell()?.getAttribute('aria-label')).toBe('Alerts: none')

  read.mockResolvedValueOnce({ alerts })
  await connect({ ...next, teams: [{ ...next.teams[0], id: 'another-team' }] })
  expect(bell()?.textContent).toBe(String(alerts.length))
  await connect(signedOut)
  expect(bell()).toBeNull()
  expect([...h.handlers.keys()].some((id) => id.includes('::alerts::bell::'))).toBe(false)
  expect(read).toHaveBeenCalledTimes(3)
})
