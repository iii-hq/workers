// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  resetChatSettingsForTests,
  seedChatSettingsForTests,
} from '@/hooks/use-chat-settings'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  noteNoticesRefused,
  resetNoticePermissionForTests,
} from '@/lib/notices/permission'
import { getNoticeSettings, updateNoticeSettings } from '@/lib/notices/settings'
import {
  GENERAL_ANCHOR,
  generalSearchFields,
} from '../lib/general-settings-index'
import { NotificationsSection } from './NotificationsSection'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({ call: vi.fn() }))
vi.mock('@/lib/backend', () => ({ getDefaultBackend: () => ({ id: 'real' }) }))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'tab',
    call: mocks.call,
    on: () => () => {},
    observe: () => () => {},
    addConnectionStateListener: () => () => {},
  }),
}))

let root: Root
let host: HTMLElement
let permission: NotificationPermission
const requestPermission = vi.fn(async () => permission)

const settings = (notices?: Record<string, unknown>) => ({
  descriptions: { agent_writes: true },
  ...(notices ? { notices } : {}),
})

async function mount(notices?: Record<string, unknown>) {
  mocks.call.mockResolvedValue(settings(notices))
  seedChatSettingsForTests(settings(notices))
  await act(async () => root.render(<NotificationsSection />))
}
const row = (id: string) => document.getElementById(id)
const trigger = (label: string) =>
  document.querySelector<HTMLElement>(
    `[role="combobox"][aria-label="${label}"]`,
  )
const toggle = (label: string) =>
  document.querySelector<HTMLElement>(`[role="switch"][aria-label="${label}"]`)
const options = () => [
  ...document.querySelectorAll<HTMLElement>('[role="option"]'),
]

async function open(label: string) {
  await act(async () => {
    const element = trigger(label)
    element?.focus()
    element?.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }),
    )
  })
}
async function choose(label: string, option: string) {
  await open(label)
  await act(async () => {
    const element = options().find(({ textContent }) => textContent === option)
    element?.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }))
    element?.dispatchEvent(new MouseEvent('mousemove', { bubbles: true }))
    element?.click()
  })
}

/** As a person does: React hears of it. */
function typeInto(input: HTMLInputElement, value: string) {
  Object.getOwnPropertyDescriptor(
    HTMLInputElement.prototype,
    'value',
  )?.set?.call(input, value)
  input.dispatchEvent(new Event('input', { bubbles: true }))
}

beforeEach(() => {
  localStorage.clear()
  resetNoticePermissionForTests()
  vi.clearAllMocks()
  permission = 'default'
  requestPermission.mockImplementation(async () => permission)
  vi.stubGlobal('isSecureContext', true)
  vi.stubGlobal('Notification', {
    get permission() {
      return permission
    },
    requestPermission,
  })
  setChatCapabilitiesForTests({ notices: true, chatSettings: true })
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  setChatCapabilitiesForTests(null)
  resetChatSettingsForTests()
  updateNoticeSettings({ mode: 'sound', onlyNeedsYou: false, showNames: false })
  vi.unstubAllGlobals()
})

describe('Settings › Notifications', () => {
  it('an engine without notices: the bell as before, and no word of notices', async () => {
    setChatCapabilitiesForTests({ notices: false, chatSettings: true })
    await mount({ phone_available: true, phone: 'all' })
    expect(toggle('Completion bell')).not.toBeNull()
    expect(trigger('Chat notifications')).toBeNull()
    expect(trigger('Phone')).toBeNull()
    expect(host.textContent).toContain('Sounds only.')
    const labels = generalSearchFields(true, { notices: false }).map(
      ({ label }) => label,
    )
    expect(labels).toContain('Completion bell')
    expect(labels).not.toContain('Chat notifications')
  })

  it('N28: four choices; who had the bell on has the sound', async () => {
    await mount()
    expect(trigger('Chat notifications')?.textContent).toContain('Sound only')
    await open('Chat notifications')
    expect(options().map(({ textContent }) => textContent)).toEqual([
      'Off',
      'Sound only',
      'Notifications only',
      'Notifications with sound',
    ])
  })

  it('N26: nothing asks the browser until notifications are chosen', async () => {
    await mount()
    await choose('Chat notifications', 'Off')
    expect(getNoticeSettings().mode).toBe('off')
    expect(requestPermission).not.toHaveBeenCalled()
    requestPermission.mockImplementation(async () => {
      permission = 'granted'
      return permission
    })
    await choose('Chat notifications', 'Notifications with sound')
    expect(requestPermission).toHaveBeenCalledOnce()
    expect(getNoticeSettings().mode).toBe('notifications-and-sound')
  })

  it('N27: refused: the old choice stays, and it says what to do', async () => {
    requestPermission.mockImplementation(async () => {
      permission = 'denied'
      return permission
    })
    await mount()
    await choose('Chat notifications', 'Notifications only')
    expect(getNoticeSettings().mode).toBe('sound')
    expect(row(GENERAL_ANCHOR.chatNotices)?.textContent).toContain(
      'Allow notifications in your browser or system settings',
    )
  })

  it('N27: taken away later: it says so, and the choice is still there', async () => {
    permission = 'granted'
    updateNoticeSettings({ mode: 'notifications-and-sound' })
    await mount()
    expect(host.querySelector('[role="alert"]')).toBeNull()
    await act(async () => {
      permission = 'denied'
      window.dispatchEvent(new Event('focus'))
    })
    expect(host.querySelector('[role="alert"]')?.textContent).toContain(
      'no longer allows notifications',
    )
    expect(trigger('Chat notifications')?.textContent).toContain(
      'Notifications with sound',
    )
  })

  it('N27: taken away with the sound off: it does not promise a sound', async () => {
    updateNoticeSettings({ mode: 'notifications' })
    permission = 'denied'
    await mount()
    const said = host.querySelector('[role="alert"]')?.textContent
    expect(said).toContain('no longer allows notifications')
    expect(said).not.toContain('sound')
    expect(said).toContain('only while the ADE is in front')
  })

  it('N27: a browser that threw instead of showing one: it says so', async () => {
    permission = 'granted'
    updateNoticeSettings({ mode: 'notifications-and-sound' })
    await mount()
    await act(async () => noteNoticesRefused())
    const said = host.querySelector('[role="alert"]')?.textContent
    expect(said).toContain('Notifications are unavailable in this browser.')
    expect(said).toContain('The sound still works.')
    await choose('Chat notifications', 'Notifications only')
    expect(getNoticeSettings().mode).toBe('notifications-and-sound')
  })

  it('N27: a browser without notifications says so and keeps the sound', async () => {
    vi.stubGlobal('Notification', undefined)
    await mount()
    await choose('Chat notifications', 'Notifications only')
    expect(getNoticeSettings().mode).toBe('sound')
    expect(host.textContent).toContain('need a supported browser over HTTPS')
  })

  it('N22, N28: the two switches, idle while everything is off', async () => {
    await mount()
    const names = () => toggle('Show chat names in system notifications')
    // With sounds alone there is nothing to show a name in.
    expect(names()?.hasAttribute('data-disabled')).toBe(true)
    await act(async () => updateNoticeSettings({ mode: 'notifications' }))
    await act(async () => names()?.click())
    await act(async () => toggle('Only when a chat needs me')?.click())
    expect(getNoticeSettings()).toMatchObject({
      showNames: true,
      onlyNeedsYou: true,
    })
    await act(async () => updateNoticeSettings({ mode: 'off' }))
    expect(
      toggle('Only when a chat needs me')?.hasAttribute('data-disabled'),
    ).toBe(true)
  })

  it('N30, N31: no way to a phone: none is promised, and it says what that means', async () => {
    await mount({ phone: 'all' })
    expect(trigger('Phone')).toBeNull()
    expect(host.textContent).toContain(
      'With the ADE closed on every device, nothing arrives.',
    )
  })

  it('N29: the phone, once for all devices, and its quiet hours', async () => {
    await mount({ phone_available: true, phone: 'off', quiet_hours: null })
    expect(toggle('Quiet hours')).toBeNull()
    await open('Phone')
    expect(options().map(({ textContent }) => textContent)).toEqual([
      'Off',
      'When a chat needs me',
      'Everything',
    ])
    mocks.call.mockResolvedValue(
      settings({ phone_available: true, phone: 'all', quiet_hours: null }),
    )
    await choose('Phone', 'Everything')
    expect(mocks.call).toHaveBeenCalledWith('harness::chat-settings::set', {
      patch: { notices: { phone: 'all' } },
    })
    expect(host.textContent).not.toContain('nothing arrives')
    await act(async () => toggle('Quiet hours')?.click())
    expect(mocks.call).toHaveBeenLastCalledWith('harness::chat-settings::set', {
      patch: {
        notices: {
          quiet_hours: {
            from: '22:00',
            to: '07:00',
            time_zone: expect.any(String),
          },
        },
      },
    })
  })

  it('N29: from one time to the other with Tab: the focus gets there', async () => {
    const night = { from: '22:00', to: '07:00', time_zone: 'UTC' }
    await mount({ phone_available: true, phone: 'all', quiet_hours: night })
    mocks.call.mockResolvedValue(
      settings({
        phone_available: true,
        phone: 'all',
        quiet_hours: { ...night, from: '23:00' },
      }),
    )
    const field = (label: string) =>
      host.querySelector<HTMLInputElement>(`input[aria-label="${label}"]`)
    const from = field('Quiet from')
    const to = field('Quiet until')
    await act(async () => {
      from?.focus()
      if (from) typeInto(from, '23:00')
    })
    await act(async () => to?.focus())
    expect(mocks.call).toHaveBeenLastCalledWith('harness::chat-settings::set', {
      patch: {
        notices: {
          quiet_hours: {
            from: '23:00',
            to: '07:00',
            time_zone: expect.any(String),
          },
        },
      },
    })
    expect(field('Quiet until')).toBe(to)
    expect(document.activeElement).toBe(to)
    expect(field('Quiet from')?.value).toBe('23:00')
  })

  it('N29: a choice the harness refuses is put back, and it says so', async () => {
    await mount({ phone_available: true, phone: 'off' })
    mocks.call.mockImplementation(async (id: string) => {
      if (id === 'harness::chat-settings::set') throw new Error('disk full')
      return settings({ phone_available: true, phone: 'off' })
    })
    await choose('Phone', 'Everything')
    expect(host.textContent).toContain('Not saved: disk full')
    expect(trigger('Phone')?.textContent).toContain('Off')
  })
})
