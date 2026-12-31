// @vitest-environment jsdom

import { afterEach, describe, expect, it, vi } from 'vitest'
import type { IiiClient } from '@/lib/iii-client'
import {
  answeringFromHere,
  describeBrowser,
  loadDeviceName,
  parseSentFrom,
  saveDeviceName,
  sentFromText,
  thisDevice,
} from './sent-from'

const MAC =
  'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36'
const SAFARI =
  'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15'
const PIXEL =
  'Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Mobile Safari/537.36'

afterEach(() => {
  localStorage.clear()
  vi.restoreAllMocks()
})

describe('describeBrowser', () => {
  it.each([
    [{ userAgent: MAC }, 'computer', 'macOS', 'iii in Chrome'],
    [{ userAgent: SAFARI }, 'computer', 'macOS', 'iii in Safari'],
    // An iPad asks for desktop pages under a Mac's name.
    [
      { userAgent: SAFARI, maxTouchPoints: 5 },
      'tablet',
      'iPadOS',
      'iii in Safari',
    ],
    [{ userAgent: PIXEL }, 'phone', 'Android', 'iii in Chrome'],
    [
      { userAgent: PIXEL.replace(' Mobile', '') },
      'tablet',
      'Android',
      'iii in Chrome',
    ],
    [
      { userAgent: `${MAC.replace(/\(.*?\)/, '(Windows NT 10.0)')} Edg/143.0` },
      'computer',
      'Windows',
      'iii in Edge',
    ],
    [
      {
        userAgent:
          'Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0',
      },
      'computer',
      'Linux',
      'iii in Firefox',
    ],
  ])('reads %o', (facts, form, system, app) => {
    expect(describeBrowser(facts)).toEqual({ device: { form }, system, app })
  })

  it('leaves out what the browser does not say', () => {
    expect(describeBrowser({ userAgent: 'Something/1.0' })).toEqual({
      app: 'iii',
    })
    const tv = PIXEL.replace('Android 10; K', 'Android 14; Android TV')
    const samsung = 'Mozilla/5.0 (SMART-TV; Linux; Tizen 8.0) Version/8.0 TV'
    for (const userAgent of [tv, samsung])
      expect(describeBrowser({ userAgent }).device).toBeUndefined()
  })
})

describe('the name of this device', () => {
  it('goes along once the person gave one, on one short line', () => {
    expect(thisDevice().device?.name).toBeUndefined()
    saveDeviceName('  Studio\n Mac ')
    expect(thisDevice().device?.name).toBe('Studio Mac')
    saveDeviceName('📱'.repeat(50))
    expect([...loadDeviceName()]).toHaveLength(40)
    saveDeviceName('   ')
    expect(thisDevice().device?.name).toBeUndefined()
  })

  it('is left out when the browser keeps nothing', () => {
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
      throw new Error('blocked')
    })
    expect(thisDevice().device?.name).toBeUndefined()
  })
})

describe('a stored device', () => {
  it('reads what it knows and nothing else', () => {
    const from = parseSentFrom({
      device: { name: 'Studio Mac', form: 'computer', later: 1 },
      system: 'macOS',
      app: 7,
    })
    expect(from).toEqual({
      device: { name: 'Studio Mac', form: 'computer' },
      system: 'macOS',
    })
    expect(sentFromText(from ?? {})).toBe('Studio Mac · macOS')
    expect(sentFromText({ device: { form: 'phone' }, app: 'iii Mobile' })).toBe(
      'phone · iii Mobile',
    )
    for (const nothing of [
      undefined,
      null,
      'mac',
      {},
      { device: { name: '' } },
    ])
      expect(parseSentFrom(nothing)).toBeUndefined()
  })
})

describe('answeringFromHere', () => {
  it('says this device with an answer, and changes no other call', async () => {
    const inner = vi.fn(async () => 'ok')
    const iii = { browserId: 'b1', call: inner } as unknown as IiiClient
    const page = answeringFromHere(iii)
    saveDeviceName('Studio Mac')
    const answer = { session_id: 's', question_id: 'q', dismissed: true }

    expect(await page.call('harness::ask::answer', answer)).toBe('ok')
    await page.trigger('harness::ask::answer', {
      ...answer,
      from: { app: 'x' },
    })
    await page.call('kanban::question::answer', { comment_id: 'c' })
    await page.call('session::get', { session_id: 's' }, { timeoutMs: 5 })

    expect(inner.mock.calls).toEqual([
      ['harness::ask::answer', { ...answer, from: thisDevice() }],
      ['harness::ask::answer', { ...answer, from: { app: 'x' } }],
      ['kanban::question::answer', { comment_id: 'c', from: thisDevice() }],
      ['session::get', { session_id: 's' }, { timeoutMs: 5 }],
    ])
    expect(thisDevice().device?.name).toBe('Studio Mac')
    expect(page.browserId).toBe('b1')
  })
})
