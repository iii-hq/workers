// @vitest-environment jsdom
import { existsSync } from 'node:fs'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { RunningVersions } from '@/lib/release-stage'
import { BrandMark } from './BrandMark'

let root: Root
let host: HTMLDivElement

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  document.head.innerHTML = '<link rel="icon" href="./icons/icon.svg">'
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

const show = (versions: Omit<RunningVersions, 'devPage'>) =>
  act(() =>
    root.render(<BrandMark versions={{ devPage: false, ...versions }} />),
  )
const icon = () =>
  document.querySelector<HTMLLinkElement>('link[rel="icon"]')?.href

it('shows a stable release as the bare mark', () => {
  show({ ade: '1.18.4', engine: '0.28.2' })
  expect(host.querySelector('[role="img"][aria-label="iii"]')).toBeTruthy()
  expect(host.querySelector('[data-stage]')).toBeNull()
  expect(icon()).toMatch(/\/icons\/icon\.svg$/)
})

it.each([
  ['1.18.4+dev', 'Dev', 'blueprint'],
  ['1.19.0-alpha.4', 'Alpha', 'night'],
  ['1.19.0-rc.1', 'RC', 'sunrise'],
])('names %s, colours the corner and changes the icon', (ade, label, art) => {
  show({ ade, engine: '0.28.2' })
  const mark = host.querySelector('[data-stage]')
  expect(mark?.textContent).toBe(label)
  expect(mark?.getAttribute('title')).toBe(`ADE ${ade} · engine 0.28.2`)
  expect(mark?.querySelector(`[data-stage-art="${art}"]`)).toBeTruthy()
  expect(icon()).toMatch(new RegExp(`/icons/icon-${art}\\.svg$`))
  expect(existsSync(`public/icons/icon-${art}.svg`)).toBe(true)
})

it('goes back to the bare mark and icon once a stable engine runs', () => {
  show({ engine: '0.28.2-rc.1' })
  expect(host.textContent).toBe('RC')
  show({ engine: '0.28.2' })
  expect(host.querySelector('[data-stage]')).toBeNull()
  expect(icon()).toMatch(/\/icons\/icon\.svg$/)
})
