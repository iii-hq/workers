// @vitest-environment jsdom

/**
 * The forms on Functions and Observers, whose pages stay mounted behind
 * another workspace: what was typed is there on return, and goes when another
 * function, topic or endpoint is picked.
 */

import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { KeptWorkspace } from '@/components/workspace/kept-workspaces'

// Only the components the console hands to a page; the forms are the real ones.
vi.mock('@iii-dev/console-ui', async () => {
  const { componentNames } = await import('@iii-dev/console-ui/component-names')
  const Shown = ({ children }: { children?: ReactNode }) => <>{children}</>
  return {
    ...Object.fromEntries(componentNames.map((name) => [name, Shown])),
    Button: ({
      children,
      onClick,
    }: {
      children?: ReactNode
      onClick?: () => void
    }) => (
      <button type="button" onClick={onClick}>
        {children}
      </button>
    ),
    CodeEditor: ({
      value,
      onChange,
    }: {
      value: string
      onChange: (value: string) => void
    }) => (
      <textarea
        value={value}
        onChange={(event) => onChange(event.target.value)}
      />
    ),
  }
})

import { HttpTester } from '../../../ui/src/catalog/HttpTester'
import { InvokePanel } from '../../../ui/src/catalog/InvokePanel'
import { QueuePublish } from '../../../ui/src/catalog/QueuePublish'

const host = {
  iii: { call: async () => ({ id: 'http', value: { port: 3111 } }) },
} as never
const typed = '{"half": "a thought"}'

const invoke = (functionId: string, more: object = {}) => (
  <InvokePanel
    host={host}
    functionId={functionId}
    namespace="default"
    requestSchema={undefined}
    {...more}
  />
)
const endpoint = (path: string) => (
  <HttpTester host={host} binding={{ method: 'POST', path, params: [] }} />
)

let root: Root
let page: HTMLElement
const show = (form: ReactNode, shown = true) =>
  act(async () =>
    root.render(<KeptWorkspace shown={shown}>{form}</KeptWorkspace>),
  )
const body = () => page.querySelector('textarea')?.value
const type = (text: string) =>
  act(async () => {
    const field = page.querySelector('textarea')
    Object.getOwnPropertyDescriptor(
      HTMLTextAreaElement.prototype,
      'value',
    )?.set?.call(field, text)
    field?.dispatchEvent(new Event('input', { bubbles: true }))
  })

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  page = document.body.appendChild(document.createElement('div'))
  root = createRoot(page)
})
afterEach(async () => {
  await act(async () => root.unmount())
  page.remove()
  vi.unstubAllGlobals()
})

it.each([
  ['call a function', invoke('a::one'), invoke('a::two')],
  [
    'publish to a queue',
    <QueuePublish key="1" host={host} topic="one" />,
    <QueuePublish key="1" host={host} topic="two" />,
  ],
  ['send a request', endpoint('/one'), endpoint('/two')],
])('keeps what was typed to %s', async (_, form, other) => {
  await show(form)
  expect(body()).toBe('{}')
  await type(typed)
  await show(form, false)
  await show(form)
  expect(body()).toBe(typed)
  await show(other)
  expect(body()).toBe('{}')
})

it('keeps what was changed in a replayed call, and takes the next one', async () => {
  const replay = (value: unknown) => ({ prefill: { value, nonce: 0 } })
  const first = invoke('a::one', replay({ id: 1 }))
  await show(first)
  expect(JSON.parse(body() ?? '')).toEqual({ id: 1 })
  await type(typed)
  await show(first, false)
  await show(first)
  expect(body()).toBe(typed)
  await show(invoke('a::one', replay({ id: 2 })))
  expect(JSON.parse(body() ?? '')).toEqual({ id: 2 })
})

it('still runs from the page command after coming back', async () => {
  const runRef = { current: null }
  const form = invoke('a::one', { runRef })
  await show(form)
  await show(form, false)
  expect(runRef.current).toBeNull()
  await show(form)
  expect(runRef.current).not.toBeNull()
})
