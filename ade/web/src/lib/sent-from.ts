import { useSyncExternalStore } from 'react'
import type { IiiClient } from '@/lib/iii-client'

/**
 * Which device and app a message is written on, so that the agent knows what
 * "here" means. Goes with every message as `options.from` of `harness::send`:
 * what the browser says of itself, and the name the person gave this device in
 * Settings. No address, no place, no version. The harness bounds the texts,
 * tells the model when the device changes, and drops all of it while the Chat
 * setting `tell_device` is off.
 */
export interface SentFrom {
  device?: { name?: string; form?: string }
  system?: string
  app?: string
}

/** What of `navigator` this reads. */
export interface BrowserFacts {
  userAgent: string
  maxTouchPoints?: number
  /** Chromium's: it tells an Android tablet asking for desktop pages. */
  userAgentData?: { platform?: string; mobile?: boolean }
}

/** The harness cuts a name there too. */
export const DEVICE_NAME_MAX = 40

const KEY = 'iii-device-name'
const CHANGE_EVENT = 'iii:device-name'

/** Most specific first: Edge and Opera call themselves Chrome, Chrome Safari. */
const BROWSERS: [RegExp, string][] = [
  [/\bEdg(e|A|iOS)?\//, 'Edge'],
  [/\bOPR\//, 'Opera'],
  [/\bSamsungBrowser\//, 'Samsung Internet'],
  [/\b(Firefox|FxiOS)\//, 'Firefox'],
  [/\b(Headless)?Chrome\/|\bCriOS\//, 'Chrome'],
  [/\bVersion\/.*\bSafari\//, 'Safari'],
]

/** None of the forms: what else it says of itself would mislead. */
const TV = /\b(TV|SmartTV|SMART-TV|Tizen|Web0S|AFT\w*|CrKey|PlayStation|Xbox)\b/

function machine(facts: BrowserFacts): { system?: string; form?: string } {
  const agent = facts.userAgent
  if (TV.test(agent)) return {}
  if (/\b(iPhone|iPod)\b/.test(agent)) return { system: 'iOS', form: 'phone' }
  // An iPad says it is a Mac; no Mac has a touch screen.
  if (
    /\biPad\b/.test(agent) ||
    (/\bMacintosh\b/.test(agent) && (facts.maxTouchPoints ?? 0) > 1)
  )
    return { system: 'iPadOS', form: 'tablet' }
  if (
    /\bAndroid\b/.test(agent) ||
    facts.userAgentData?.platform === 'Android'
  ) {
    const phone = facts.userAgentData?.mobile ?? /\bMobile\b/.test(agent)
    return { system: 'Android', form: phone ? 'phone' : 'tablet' }
  }
  if (/\bMacintosh\b/.test(agent)) return { system: 'macOS', form: 'computer' }
  if (/\bWindows NT\b/.test(agent))
    return { system: 'Windows', form: 'computer' }
  if (/\bCrOS\b/.test(agent)) return { system: 'ChromeOS', form: 'computer' }
  if (/\bLinux\b/.test(agent)) return { system: 'Linux', form: 'computer' }
  return {}
}

/** What a browser says of itself; what it doesn't say is left out. */
export function describeBrowser(facts: BrowserFacts, name = ''): SentFrom {
  const { system, form } = machine(facts)
  const browser = BROWSERS.find(([mark]) => mark.test(facts.userAgent))?.[1]
  const device = { ...(name ? { name } : {}), ...(form ? { form } : {}) }
  return {
    ...(name || form ? { device } : {}),
    ...(system ? { system } : {}),
    app: browser ? `iii in ${browser}` : 'iii',
  }
}

/** This device, as the next message says it. */
export function thisDevice(): SentFrom {
  if (typeof navigator === 'undefined') return { app: 'iii' }
  return describeBrowser(navigator, loadDeviceName())
}

/** What a card calls with the person's answer; the board hands it on. */
const ANSWERS = ['harness::ask::answer', 'kanban::question::answer']

/**
 * `iii` for a worker's page, whose question cards say this device with the
 * answer: it is the person's next message. Here for all of them, as only the
 * console knows the name the person gave the device.
 */
export function answeringFromHere<T extends Pick<IiiClient, 'call'>>(
  iii: T,
): T {
  const call: IiiClient['call'] = (functionId, payload, ...options) =>
    iii.call(
      functionId,
      ANSWERS.includes(functionId)
        ? { from: thisDevice(), ...payload }
        : payload,
      ...options,
    )
  return { ...iii, call, trigger: call }
}

/** "Studio Mac · macOS · iii in Chrome", for a person to read. */
export function sentFromText(from: SentFrom): string {
  const { name, form } = from.device ?? {}
  return [name ?? form, from.system, from.app].filter(Boolean).join(' · ')
}

/** A stored `from`; undefined when it says nothing this page can show. */
export function parseSentFrom(raw: unknown): SentFrom | undefined {
  if (!raw || typeof raw !== 'object') return undefined
  const { device, system, app } = raw as Record<string, unknown>
  const text = (value: unknown) =>
    typeof value === 'string' && value.trim() ? value.trim() : undefined
  const said = (device && typeof device === 'object' ? device : {}) as Record<
    string,
    unknown
  >
  const name = text(said.name)
  const form = text(said.form)
  const from: SentFrom = {
    ...(name || form
      ? { device: { ...(name && { name }), ...(form && { form }) } }
      : {}),
    ...(text(system) ? { system: text(system) } : {}),
    ...(text(app) ? { app: text(app) } : {}),
  }
  return Object.keys(from).length > 0 ? from : undefined
}

/** The name the person gave this device, kept in this browser alone. */
export function loadDeviceName(): string {
  try {
    return localStorage.getItem(KEY) ?? ''
  } catch {
    return ''
  }
}

export function saveDeviceName(name: string): void {
  const kept = [...name.replace(/\s+/g, ' ').trim()]
    .slice(0, DEVICE_NAME_MAX)
    .join('')
    .trim()
  try {
    if (kept) localStorage.setItem(KEY, kept)
    else localStorage.removeItem(KEY)
  } catch {
    // Without storage the device stays without a name.
  }
  window.dispatchEvent(new Event(CHANGE_EVENT))
}

function subscribe(onChange: () => void): () => void {
  const onStorage = (event: StorageEvent) => {
    if (event.key === KEY || event.key === null) onChange()
  }
  window.addEventListener(CHANGE_EVENT, onChange)
  window.addEventListener('storage', onStorage)
  return () => {
    window.removeEventListener(CHANGE_EVENT, onChange)
    window.removeEventListener('storage', onStorage)
  }
}

export function useDeviceName(): string {
  return useSyncExternalStore(subscribe, loadDeviceName, () => '')
}
