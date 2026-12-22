/** What every page test starts from: a host that is closed after each, with nothing thrown and nothing against the rules. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, expect } from 'vitest'
import { app, type Options, type World, world } from './fake'

let open: TestHost | null = null
afterEach(() => {
  if (!open) return
  const { exceptions, violations } = open
  open.dispose()
  open = null
  expect([exceptions, violations]).toEqual([[], []])
})

export const WIDE: Options = { env: { windowClass: 'wide', width: 1440, height: 900 } }

export async function on(
  page: string,
  params: object = {},
  w: World = world(),
  options: Options = {},
): Promise<TestHost> {
  open = await app(w, options)
  await open.mount(page, params as never)
  return open
}

const CELLS = {
  S: { size: 'S', w: 170, h: 118 },
  M: { size: 'M', w: 352, h: 118 },
  L: { size: 'L', w: 352, h: 300 },
  XL: { size: 'XL', w: 716, h: 300 },
} as const
export type Size = keyof typeof CELLS
export const cell = (size: Size) => CELLS[size]

export async function home(
  id: string,
  size: Size,
  params: object = {},
  w: World = world(),
  options: Options = {},
): Promise<TestHost> {
  open = await app(w, options)
  await open.mountWidget(id, params as never, CELLS[size])
  return open
}

export const shown = (host: TestHost, tag: string): boolean => host.findAll(tag).length > 0
export const isOpen = (host: TestHost, sheet: string): boolean => host.find(sheet).props?.open === true
/** The titles of a Steps. */
export const steps = (host: TestHost, tag: string): string[] =>
  (host.find(tag).props?.items as { title: string }[]).map((s) => s.title)
