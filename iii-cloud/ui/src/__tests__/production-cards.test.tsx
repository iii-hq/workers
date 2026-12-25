// An agent that may act on production, over any screen of the console: at once, with who allowed it and Stop, and it
// stays when it is over until the person puts it away, in the browser that said it. On a phone, one line above the pane.
import { act } from 'react'
import { beforeEach, describe, expect, it } from 'vitest'
import { alerts } from '../fixtures/alerts'
import { base } from '../fixtures/base'
import { applyChange } from '../hub'
import { CloudOverlay } from '../ProductionCards'
import type { InProduction } from '../types'
import { fakeHost } from './host'
import { flush, root, usePage } from './util'

usePage()
beforeEach(() => {
  localStorage.clear()
  window.matchMedia = (() => ({
    matches: false,
    addEventListener: () => undefined,
    removeEventListener: () => undefined,
  })) as unknown as typeof window.matchMedia
})

const given: InProduction = {
  handoff_id: 'h-1',
  title: 'no connection in the pool after 31 s',
  name: 'Fix the live app · production',
  environment_id: 'e-1',
  environment: 'production',
  cloud_project_id: 'p-1',
  project: 'courier',
  session_id: 's-1',
  now: true,
  given: { at: new Date().toISOString(), reach: 'production', by: 'browser:0a1b2c3d', screen: 'web' },
}
const over = { ...given, now: false }
const STOP = 'iii-cloud::handoff::stop'

const mount = async (production: InProduction[], answers: Record<string, unknown> = {}) => {
  const h = fakeHost({ ...base, production }, { 'iii-cloud::alerts': { alerts: [] }, ...answers })
  await act(async () => root.render(<CloudOverlay host={h.host} />))
  await flush()
  return h
}
const push = (h: ReturnType<typeof fakeHost>, handoffs: InProduction[], rev?: number) =>
  act(() =>
    h.handlers.get('iii::iii-cloud-ui::production::console-test')?.({ kind: 'production', record: { handoffs }, rev }),
  )
const text = () => document.querySelector('.iii-cloud-alerts')?.textContent ?? ''
const button = (label: string) =>
  [...document.querySelectorAll('.iii-cloud-alerts button')].find(
    (b) => b.textContent?.trim() === label || b.getAttribute('aria-label') === label,
  ) as HTMLElement
const press = (label: string) => act(async () => button(label).click())

describe('an agent that may act on production', () => {
  it('is on the screen the moment it may, with who allowed it, and Stop ends it in one press', async () => {
    const h = await mount([])
    expect(text()).toBe('')
    expect(h.observed.map((o) => o.source)).toContainEqual({
      function_id: 'iii-cloud::on-change',
      filters: { 'input.kind': { $eq: 'production' } },
    })
    push(h, [given])
    expect(text()).toContain('courier · production · now')
    expect(text()).toContain('An agent may act on production')
    expect(text()).toContain('no connection in the pool after 31 s')
    expect(text()).toContain("Allowed from the web page. If that wasn't you, stop it.")
    await press('Stop')
    expect(h.calls.filter((c) => c.id === STOP).map((c) => c.payload)).toEqual([{ id: 'h-1' }])
    push(h, [over])
    expect(text()).toContain('An agent could act on production')
    expect(text()).toContain('The agent no longer can.')
    expect(button('Stop')).toBeUndefined()
  })

  it('says that the screen connected after the agent started', async () => {
    await mount([{ ...given, given: { ...given.given, screen: 'android', new_connection: true } }])
    expect(text()).toContain('Allowed from the iii app on Android. That screen connected after the agent started.')
  })

  it('says nothing of the connection of the device that started the agent, and names another device', async () => {
    const from = { ...given.given, screen: 'android' as const, new_connection: true }
    const h = await mount([{ ...given, given: { ...from, known_device: true } }])
    expect(text()).toContain("Allowed from the iii app on Android. If that wasn't you, stop it.")
    push(h, [{ ...given, given: { ...from, known_device: false } }])
    expect(text()).toContain('Allowed from the iii app on Android. The agent was started on another device.')
    expect(text()).not.toContain('connected after')
  })

  it('what is over is news only in the browser that said it, a reload included (R29)', async () => {
    const h = await mount([over])
    expect(text()).toBe('')
    push(h, [given])
    push(h, [over])
    expect(text()).toContain('An agent could act on production')
    act(() => root.render(null))
    await mount([over])
    expect(text()).toContain('An agent could act on production')
  })

  it('goes when the person puts it away, each time it was given', async () => {
    const h = await mount([given])
    push(h, [over])
    expect(text()).toContain('An agent could act on production')
    await press('Dismiss')
    expect(text()).toBe('')
    push(h, [over])
    expect(text()).toBe('')
    // Given again: another card.
    push(h, [{ ...given, given: { ...given.given, at: '2099-01-01T00:00:00.000Z' } }])
    expect(text()).toContain('An agent may act on production')
  })

  it('goes by the name of its chat, with the error under it (R16)', async () => {
    await mount([given])
    const said = [
      ...document.querySelectorAll('.iii-cloud-alert-title, .iii-cloud-alert-name, .iii-cloud-alert-detail'),
    ]
    expect(said.slice(0, 3).map((n) => n.textContent)).toEqual([
      'An agent may act on production',
      'Fix the live app · production',
      'no connection in the pool after 31 s',
    ])
  })

  it('says when it did not stop, and keeps Stop', async () => {
    await mount([given], { [STOP]: new Error('no') })
    await press('Stop')
    expect(text()).toContain('The agent did not stop. Try again.')
    expect(button('Stop')).toBeTruthy()
  })

  it('leaves out none that may act now, and is drawn above what iii cloud says', async () => {
    const many = [1, 2, 3, 4].map((n) => ({ ...given, handoff_id: `h-${n}` }))
    const past = [5, 6, 7].map((n) => ({ ...over, handoff_id: `h-${n}` }))
    localStorage.setItem('iii-cloud:said-production', JSON.stringify(past.map((p) => `${p.handoff_id}@${p.given.at}`)))
    await mount([...past, ...many], { 'iii-cloud::alerts': { alerts } })
    const cards = document.querySelectorAll('.iii-cloud-alertcard')
    expect(cards).toHaveLength(2)
    expect(cards[0].querySelectorAll('.iii-cloud-alert')).toHaveLength(6)
    expect(cards[0].textContent?.match(/An agent may act/g)).toHaveLength(4)
    expect(cards[0].textContent?.indexOf('may act')).toBeLessThan(cards[0].textContent?.indexOf('could act') ?? 0)
  })

  describe('on a phone', () => {
    const line = () => document.querySelector('.iii-cloud-alertline')
    const opener = () => line()?.querySelector<HTMLElement>('button[aria-expanded]')
    const cards = () => document.querySelectorAll('.iii-cloud-alerts .iii-cloud-alert')
    beforeEach(() => {
      window.matchMedia = ((q: string) => ({
        matches: q.includes('639'),
        addEventListener: () => undefined,
        removeEventListener: () => undefined,
      })) as unknown as typeof window.matchMedia
    })

    it('all of it is one line with Stop in it, in the room the console makes (R29)', async () => {
      const h = await mount([given], { 'iii-cloud::alerts': { alerts }, [STOP]: {} })
      expect(cards()).toHaveLength(0)
      expect(line()?.closest('[data-overlay-strip]')).toBeTruthy()
      expect(opener()?.textContent).toBe(`An agent may act on production+${alerts.length}`)
      await press('Stop')
      expect(h.calls.filter((c) => c.id === STOP).map((c) => c.payload)).toEqual([{ id: 'h-1' }])
      // Nobody may act there any more: it is said, without a button.
      push(h, [over])
      expect(opener()?.textContent).toContain('An agent could act on production')
      expect(button('Stop')).toBeUndefined()
    })

    it('several have their Stop in the list the line opens, and Hide brings the line back', async () => {
      const many = [1, 2, 3].map((n) => ({ ...given, handoff_id: `h-${n}` }))
      const h = await mount(many, { 'iii-cloud::alerts': { alerts } })
      expect(opener()?.textContent).toBe(`3 agents may act on production+${alerts.length + 2}`)
      expect(button('Stop')).toBeUndefined()
      await act(async () => opener()?.click())
      expect(cards()).toHaveLength(3 + alerts.length)
      expect(text().match(/Stop/g)).toHaveLength(3)
      await press('Hide')
      expect(cards()).toHaveLength(0)
      expect(document.activeElement).toBe(opener())
      // A card that leads to a page is not left over it.
      await act(async () => opener()?.click())
      await press('Open')
      expect(h.open).toHaveBeenCalled()
      expect(cards()).toHaveLength(0)
    })

    it('what this browser showed already is a tab in the gutter, and nothing else', async () => {
      localStorage.setItem('iii-cloud:alerts:shown', JSON.stringify(alerts.map((a) => a.id)))
      await mount([over], { 'iii-cloud::alerts': { alerts } })
      expect(document.querySelector('.iii-cloud-alerts')).toBeNull()
      expect(document.querySelector('.iii-cloud-alerttab')).toBeTruthy()
    })
  })

  it('drops an event older than the last one', async () => {
    const h = await mount([given])
    push(h, [over], 20)
    push(h, [given], 10)
    expect(text()).toContain('The agent no longer can.')
  })

  it('reaches the page’s own status too', () => {
    const next = applyChange(base, {
      kind: 'production',
      id: 'current',
      terminal: false,
      summary: '',
      record: { handoffs: [given] },
    })
    expect(next.production).toEqual([given])
  })
})
