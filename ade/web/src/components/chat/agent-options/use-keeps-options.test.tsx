// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'
import { useKeepsOptions } from './use-keeps-options'

vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)

let keeps = false
function Probe(props: { harness: string; answers: boolean }) {
  keeps = useKeepsOptions(props.harness, props.answers)
  return null
}

it('remembers a harness whose worker is away, also in a chat opened meanwhile', async () => {
  const show = async (harness: string, answers: boolean) => {
    const root = createRoot(document.createElement('div'))
    await act(async () => root.render(<Probe {...{ harness, answers }} />))
    const result = keeps
    await act(async () => root.unmount())
    return result
  }
  expect(await show('acp-codex', false)).toBe(false)
  expect(await show('acp-codex', true)).toBe(true)
  expect(await show('acp-codex', false)).toBe(true)
  expect(await show('acp-opencode', false)).toBe(false)
})
