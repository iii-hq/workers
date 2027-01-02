import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { ALL_HARNESS_CAPABILITIES, type HarnessEntry } from '@/lib/harnesses'
import type { Message } from '@/types/chat'
import {
  HarnessSwitchLine,
  repliesAroundSwitch,
  type SwitchReplies,
} from './HarnessSwitchLine'
import { ReplyHarnessContext } from './reply-harness'

const reply = (id: string, model?: string): Message => ({
  id,
  role: 'assistant',
  content: id,
  createdAt: 0,
  ...(model ? { model } : {}),
})
const moved = (id: string): Message => ({
  id,
  role: 'system',
  kind: 'harness-switch',
  content: '',
  harnessSwitch: { from: 'iii', to: 'claude-code' },
  createdAt: 0,
})

// Prevents: a model named beside the wrong harness.
describe('repliesAroundSwitch', () => {
  it('takes the nearest reply on each side that names its model', () => {
    const chat = [
      reply('a', 'gpt-6.3-astra'),
      reply('b'),
      moved('s'),
      reply('c'),
      reply('d', 'claude-opus-5-6'),
    ]
    const { before, after } = repliesAroundSwitch(chat, 's')
    expect([before?.model, after?.model]).toEqual([
      'gpt-6.3-astra',
      'claude-opus-5-6',
    ])
  })

  it('takes none from beyond another switch', () => {
    const chat = [
      reply('a', 'gpt-6.3-astra'),
      moved('s1'),
      moved('s2'),
      reply('b', 'claude-opus-5-6'),
    ]
    expect(repliesAroundSwitch(chat, 's1').after).toBeUndefined()
    expect(repliesAroundSwitch(chat, 's2').before).toBeUndefined()
    expect(repliesAroundSwitch(chat, 'gone')).toEqual({})
  })
})

describe('HarnessSwitchLine', () => {
  const row = (id: string, name: string): HarnessEntry => ({
    id,
    name,
    description: '',
    worker: 'acp-client',
    state: 'ready',
    capabilities: ALL_HARNESS_CAPABILITIES,
  })
  const harnesses = [row('iii', 'iii'), row('claude-code', 'Claude Code')]
  const line = (replies?: SwitchReplies) =>
    renderToStaticMarkup(
      <ReplyHarnessContext.Provider
        value={{
          id: 'claude-code',
          name: 'Claude Code',
          modelOptions: [],
          catalog: { default: 'iii', harnesses },
        }}
      >
        <HarnessSwitchLine from="iii" to="claude-code" replies={replies} />
      </ReplyHarnessContext.Provider>,
    )

  it('says both harnesses and their models, once to a screen reader', () => {
    const html = line({
      before: { model: 'openai/gpt-6.3-astra' },
      after: { model: 'claude-opus-5-6', provider: 'claude-code' },
    })
    expect(html).toContain(
      'aria-label="Switched from iii, GPT-6.3 Astra to Claude Code, Opus 5.6"',
    )
    expect(html).toContain(' · GPT-6.3 Astra')
    expect(html).toContain(' · Opus 5.6')
  })

  it('names no model it does not know', () => {
    const plain = 'aria-label="Switched from iii to Claude Code"'
    expect(line()).toContain(plain)
    // The harness's own id stands there when it reported none.
    expect(line({ after: { model: 'claude-code' } })).toContain(plain)
    expect(
      line({ after: { model: 'claude-opus-5-6', agent: 'codex' } }),
    ).toContain(plain)
  })
})
