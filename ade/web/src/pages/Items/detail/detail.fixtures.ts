import type { ItemAction, ItemAnswer, Talk } from '../types'

export const HEAD = 'a'.repeat(40)
export const NEWER = 'b'.repeat(40)

export const act = (
  action: string,
  more: Partial<ItemAction> = {},
): ItemAction => ({
  action,
  function_id: `made-up::${action}`,
  input: { number: 12 },
  asks: false,
  ...more,
})

export const said = (id: string, more: Partial<Talk> = {}): Talk => ({
  id,
  at: '2026-12-01T10:00:00Z',
  kind: 'comment',
  who: { id: 'mira', name: 'Mira Holt' },
  body: { markup: 'markdown', value: `Words of ${id}` },
  ...more,
})

export function answerWith(
  more: Partial<Omit<ItemAnswer, 'item'>> = {},
  item: Partial<ItemAnswer['item']> = {},
): ItemAnswer {
  return {
    item: {
      id: 'pull_request:code.example/harbor/ferry#12',
      kind: 'pull_request',
      provider: 'made-up',
      host: 'code.example',
      scope: 'harbor/ferry',
      key: '12',
      label: '#12',
      url: 'https://code.example/harbor/ferry/pull/12',
      title: 'Read the winter plan',
      state: { category: 'open' },
      created_at: '2026-12-01T09:00:00Z',
      updated_at: '2026-12-02T09:00:00Z',
      branch: { head: 'winter', base: 'main', head_sha: HEAD },
      ...item,
    },
    body: { markup: 'markdown', value: 'It reads the plan.' },
    talk: [],
    can: [],
    unread: [],
    problems: [],
    read_at: '2026-12-02T09:00:00Z',
    refresh_after_ms: 60_000,
    ...more,
  }
}
