// @vitest-environment jsdom

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act as settle } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { SOONEST_MS } from '@/components/pull-request/use-second-click'
import { settled } from '../api/settled.fixtures'
import type { ItemAnswer, Talk, TalkReply } from '../types'
import { act, answerWith, HEAD, NEWER, said } from './detail.fixtures'
import { ItemDetail } from './ItemDetail'

const calls = vi.hoisted(() => ({
  callWorker: vi.fn(),
  runAction: vi.fn(),
}))
type Told = (event: { items: string[] }) => void
const observed = vi.hoisted(() => [] as { args: object; tell: Told }[])
vi.mock('@/lib/observe-events', () => ({
  subscribeObserved: async (
    _: string,
    { args }: { args: object },
    tell: Told,
  ) => {
    observed.push({ args, tell })
    return () => {}
  },
}))
vi.mock('../api/calls', async (original) => ({
  ...(await original<typeof import('../api/calls')>()),
  ...calls,
}))
const usual = vi.hoisted(() => ({
  settings: null as object | null,
  isReading: false,
  isUnsure: false,
}))
// It has tests of its own, and would ask who writes.
vi.mock('./writing/WritingHelp', () => ({
  WritingHelp: () => null,
  readAnswer: () => () => '',
}))
vi.mock('@/hooks/use-repository-settings', () => ({
  useRepositorySettings: () => ({ ...usual }),
}))
vi.mock('./files/FilesTab', () => ({ FilesTab: () => null }))

let root: Root
let queries: QueryClient
let answer: ItemAnswer | Error
/** What a worker answers beside it: its accounts, its reports. */
let others: Record<string, object>

const text = () => document.body.textContent ?? ''
const button = (name: string | RegExp) => {
  const found = [...document.querySelectorAll<HTMLElement>('button, a')].find(
    (node) => {
      const label = node.getAttribute('aria-label') ?? node.textContent ?? ''
      return typeof name === 'string' ? label === name : name.test(label)
    },
  )
  if (!found) throw new Error(`No button ${name}`)
  return found
}
const wait = () => settled(queries)
const press = async (name: string | RegExp) => {
  // A busy machine takes longer than one look.
  await vi.waitFor(async () => {
    await wait()
    button(name)
  })
  await settle(async () => button(name).click())
  await wait()
}
/** Sooner a second click doesn't count. */
const confirm = async (name: string) => {
  await settle(() => new Promise((done) => setTimeout(done, SOONEST_MS)))
  await press(name)
}
const readAgain = async () => {
  await settle(() => queries.invalidateQueries({ queryKey: ['items', 'item'] }))
  await wait()
}

async function open(first: ItemAnswer) {
  answer = first
  await settle(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <ItemDetail
          worker="made-up"
          id={first.item.id}
          visible
          onClose={() => {}}
        />
      </QueryClientProvider>,
    ),
  )
  await wait()
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
  Object.assign(usual, { settings: null, isReading: false, isUnsure: false })
  others = { sources: { sources: [] } }
  calls.runAction.mockReset().mockResolvedValue({})
  calls.callWorker.mockReset().mockImplementation(async (_, name: string) => {
    if (others[name]) return others[name]
    if (answer instanceof Error) throw answer
    return answer
  })
  queries = new QueryClient()
  const host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})
afterEach(async () => {
  await settle(async () => root.unmount())
  queries.clear()
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

const approve = (sha = HEAD) =>
  act('approve', { input: { number: 12, commit_sha: sha } })
const checks = [
  { id: '1', name: 'build', state: 'failed' as const },
  { id: '2', name: 'lint', state: 'passed' as const },
]

it('names what it is about before it does it, and does it once', async () => {
  await open(answerWith({ can: [approve()], checks }))
  await press('Approve')
  expect(calls.runAction).not.toHaveBeenCalled()
  const dialog = document.querySelector('[role=dialog]')?.textContent ?? ''
  for (const fact of [
    'harbor/ferry',
    '#12',
    'Read the winter plan',
    HEAD.slice(0, 7),
    'winter into main',
    '1 failed of 2',
  ])
    expect(dialog).toContain(fact)

  expect(
    document
      .querySelector('[data-agent-confirm]')
      ?.getAttribute('data-agent-confirm'),
  ).toBe('Approve #12 in harbor/ferry')

  const [confirm] = [
    ...document.querySelectorAll<HTMLElement>('[role=dialog] button'),
  ].filter((node) => node.textContent === 'Approve')
  await settle(async () => {
    confirm.click()
    confirm.click()
  })
  await wait()
  expect(calls.runAction).toHaveBeenCalledTimes(1)
  expect(calls.runAction).toHaveBeenCalledWith(approve(), {})
  expect(document.querySelector('[role=dialog]')).toBeNull()
  expect(text()).toContain('You approved it.')
})

it('says that it may have been done, looks, and never repeats it', async () => {
  const can = [act('draft')]
  await open(answerWith({ can }, { state: { category: 'open' } }))
  calls.runAction.mockRejectedValue({ code: 'timeout', message: 'Too slow.' })
  await press('More')
  await settle(async () =>
    [...document.querySelectorAll<HTMLElement>('[role=menuitem]')]
      .find((node) => node.textContent === 'Convert to draft')
      ?.click(),
  )
  await wait()
  expect(text()).toContain('may have been done')

  // A later look shows it after all.
  answer = answerWith(
    { can: [], read_at: '2026-12-02T09:01:00Z' },
    { state: { category: 'draft' } },
  )
  await readAgain()
  expect(text()).toContain('It is a draft now.')
  expect(text()).not.toContain('may have been done')
  expect(calls.runAction).toHaveBeenCalledTimes(1)
})

it('keeps the commit on the screen until the newer one is loaded', async () => {
  await open(answerWith({ can: [approve()] }))
  answer = answerWith(
    { can: [approve(NEWER)] },
    { branch: { head: 'winter', base: 'main', head_sha: NEWER } },
  )
  await readAgain()
  expect(text()).toContain('New commits were pushed')
  await press('Approve')
  const dialog = () =>
    document.querySelector('[role=dialog]')?.textContent ?? ''
  expect(dialog()).toContain(HEAD.slice(0, 7))
  await press('Cancel')
  await press('Load new commits')
  expect(text()).not.toContain('New commits were pushed')
  await press('Approve')
  expect(dialog()).toContain(NEWER.slice(0, 7))
})

const says = (
  value: string,
  more: Partial<ItemAnswer['body']> = {},
  item: Partial<ItemAnswer['item']> = {},
) =>
  answerWith(
    {
      body: { markup: 'markdown', value, ...more },
      can: [
        act('edit', {
          input: { number: 12, was: value },
          needs: [
            { field: 'title', name: 'Title', required: false },
            ...(more.cut
              ? []
              : [{ field: 'body', name: 'Description', required: false }]),
          ],
        }),
      ],
    },
    item,
  )
const field = () =>
  document.querySelector<HTMLTextAreaElement>('textarea:not([readonly])')
const theirs = () =>
  document.querySelector<HTMLTextAreaElement>('textarea[readonly]')?.value
const type = (value: string) =>
  settle(async () => {
    Object.getOwnPropertyDescriptor(
      HTMLTextAreaElement.prototype,
      'value',
    )?.set?.call(field(), value)
    field()?.dispatchEvent(new Event('input', { bubbles: true }))
  })
const changed = () =>
  calls.runAction.mockRejectedValueOnce(
    new Error('invocation_failed: changed: It is not what `was` says.'),
  )

const dialog = () => document.querySelector('[role=dialog] form')?.parentElement
const inDialog = async (name: string) => {
  const [found] = [
    ...(dialog()?.querySelectorAll<HTMLElement>('button') ?? []),
  ].filter((node) => node.textContent === name)
  await settle(async () => found.click())
  await wait()
}

it('asks before a text is saved, where that does more than save it', async () => {
  const first = says('It reads the plan.')
  const [edit] = first.can
  const can = [{ ...edit, asks: true, also: ['It can start the merge.'] }]
  await open({ ...first, can })
  await press('Edit the description')
  await type('')
  expect(text()).toContain('It can start the merge.')
  await press('Save')
  expect(calls.runAction).not.toHaveBeenCalled()
  expect(dialog()?.textContent).toContain('It can start the merge.')
  // It is written already: nothing to fill in a second time.
  expect(dialog()?.querySelector('input, textarea')).toBeNull()

  // A no leaves it where it was written.
  await inDialog('Cancel')
  expect(field()?.value).toBe('')
  expect(calls.runAction).not.toHaveBeenCalled()

  await press('Save')
  await inDialog('Save')
  // An emptied text is a change as well.
  expect(calls.runAction.mock.calls).toEqual([[can[0], { body: '' }]])
  expect(dialog()).toBeUndefined()
  expect(field()).toBeNull()
})

it('asks before labels are changed, where that does more than that', async () => {
  const needs = [{ field: 'add', name: 'Add', required: false }]
  const labels = act('labels', { needs, asks: true, also: ['It tells Quay.'] })
  others.choices = { choices: [{ id: 'bug', name: 'bug' }] }
  await open(answerWith({ can: [labels] }))
  await press('Change labels')
  expect(text()).toContain('It tells Quay.')
  await press('bug')
  await press('Change labels')
  expect(calls.runAction).not.toHaveBeenCalled()
  await inDialog('Change labels')
  expect(calls.runAction.mock.calls).toEqual([[labels, { add: ['bug'] }]])
})

it('takes the edit that has the field, where a service has two', async () => {
  const one = (field: string, more: object) =>
    act('edit', {
      input: { number: 12, ...more },
      needs: [{ field, name: field, required: false }],
    })
  const can = [one('title', {}), one('description', { was: 'Old' })]
  await open(answerWith({ can }))
  await press('Edit the description')
  await type('It reads the plan twice.')
  await press('Save')
  await wait()
  expect(calls.runAction.mock.lastCall).toEqual([
    can[1],
    { description: 'It reads the plan twice.' },
  ])
  // The other way round the title still finds its own.
  await open(answerWith({ can: [can[1], can[0]] }))
  expect(button('Edit the title').getAttribute('aria-disabled')).toBeNull()
})

it('saves a description under the name the service has for it', async () => {
  const needs = ['title', 'description'].map((name) => ({
    field: name,
    name,
    required: false,
  }))
  await open(answerWith({ can: [act('edit', { needs })] }))
  await press('Edit the description')
  await type('It reads the plan twice.')
  await press('Save')
  await wait()
  expect(calls.runAction.mock.lastCall?.[1]).toEqual({
    description: 'It reads the plan twice.',
  })
})

/** An issue as Jira's worker offers it: other names, and ways of its own. */
const need = (field: string, more: object = {}) => ({
  field,
  name: field,
  required: true,
  ...more,
})
const choose = async (label: string, name: string) => {
  const id = [...document.querySelectorAll('label')].find(
    (node) => node.textContent === label,
  )?.htmlFor
  await settle(async () => document.getElementById(id ?? '')?.click())
  const option = await vi.waitFor(() => {
    const found = [...document.querySelectorAll('[role=option]')].find(
      (node) => node.textContent === name,
    )
    if (!found) throw new Error(`No option ${name}`)
    return found
  })
  await settle(async () => (option as HTMLElement).click())
  await wait()
}

it('asks where an issue moves to, and sends that way with its own fields', async () => {
  const way = (id: string, name: string, more: object = {}) => ({
    id,
    name,
    input: { to: id, names: { transition: name } },
    ...more,
  })
  const move = act('move', {
    asks: true,
    choices: [
      way('11', 'Start'),
      way('21', 'Finish', {
        needs: [
          need('fields.resolution.name', { values: ['Done', 'Dropped'] }),
        ],
      }),
      way('31', 'Bill', { blocked: { why: 'Jira asks for a sum with it.' } }),
    ],
  })
  await open(answerWith({ can: [move] }))
  await press('More')
  await settle(async () => {
    ;[...document.querySelectorAll<HTMLElement>('[role=menuitem]')]
      .find((node) => node.textContent?.startsWith('Move to'))
      ?.click()
  })
  await wait()
  const send = () =>
    dialog()?.querySelector<HTMLButtonElement>('button[type=submit]')
  // Nothing is chosen beforehand, and nothing goes out without a choice.
  expect(send()?.disabled).toBe(true)
  expect(dialog()?.textContent).toContain('Bill: Jira asks for a sum with it.')
  await choose('Move to', 'Finish')
  expect(send()?.disabled).toBe(true)
  await choose('fields.resolution.name', 'Done')
  expect(send()?.disabled).toBe(false)
  await settle(async () => send()?.click())
  await wait()
  expect(calls.runAction.mock.calls).toEqual([
    [
      {
        ...move,
        input: { number: 12, to: '21', names: { transition: 'Finish' } },
      },
      { 'fields.resolution.name': 'Done' },
    ],
  ])
})

it('changes the title of an issue, and never its text, where it is called a summary', async () => {
  const can = [
    act('edit', {
      needs: [need('summary', { value: 'Read the winter plan' })],
    }),
  ]
  await open(answerWith({ can }))
  expect(() => button('Edit the description')).toThrow()
  await press('Edit the title')
  const box = document.querySelector<HTMLInputElement>(
    'input[aria-label=Title]',
  )
  await settle(async () => {
    Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set?.call(box, 'Read it twice')
    box?.dispatchEvent(new Event('input', { bubbles: true }))
  })
  await press('Save')
  expect(calls.runAction.mock.calls).toEqual([
    [can[0], { summary: 'Read it twice' }],
  ])
})

it('changes a text in another markup from the plain words its worker gives', async () => {
  const body = { markup: 'adf', value: '{"type":"doc","content":[]}' }
  const edit = (value?: string) =>
    act('edit', { needs: [need('description', { value })] })
  await open(answerWith({ body, can: [edit()] }))
  expect(() => button('Edit the description')).toThrow()
  answer = answerWith({ body, can: [edit('The roof leaks.')] })
  await readAgain()
  await press('Edit the description')
  expect(field()?.value).toBe('The roof leaks.')
  expect(theirs()).toBeUndefined()
  await type('The roof leaks a lot.')
  await press('Save')
  expect(calls.runAction.mock.lastCall?.[1]).toEqual({
    description: 'The roof leaks a lot.',
  })
})

it('gives an issue to one person, or to nobody by the action for that', async () => {
  const person = need('assignee_id', { of: 'person' })
  const can = [
    act('assignees', { needs: [person] }),
    act('assignees', { input: { number: 12, assignee_id: null } }),
  ]
  const ada = { id: 'u-1', name: 'Ada' }
  const bob = { id: 'u-2', name: 'Bob' }
  others.choices = { choices: [ada, bob] }
  const held = answerWith({ can }, { assignees: [ada] })
  const pick = async (name: string) => {
    await open(held)
    await press('Change assignees')
    await settle(async () => {
      ;[...document.querySelectorAll<HTMLElement>('[data-choice]')]
        .find((node) => node.textContent?.includes(name))
        ?.click()
    })
    const marked = [...document.querySelectorAll('[data-choice]')].filter(
      (node) => node.getAttribute('aria-pressed') === 'true',
    )
    await press('Change assignees')
    return marked.length
  }
  // Another one takes the place: an id alone, and no list.
  expect(await pick('Bob')).toBe(1)
  expect(calls.runAction.mock.lastCall).toEqual([
    can[0],
    { assignee_id: 'u-2' },
  ])
  expect(await pick('Ada')).toBe(0)
  expect(calls.runAction.mock.lastCall).toEqual([can[1], {}])
})

it('keeps what was typed when somebody else changed the description', async () => {
  await open(says('It reads the plan.'))
  await press('Edit the description')
  await type('It reads the plan twice.')
  changed()
  answer = says('It reads the plan aloud.')
  await press('Save')
  await wait()
  expect(text()).toContain('yours was not saved')
  expect(text()).not.toContain('may have been done')
  expect(text()).not.toContain('`was`')
  expect(field()?.value).toBe('It reads the plan twice.')
  expect(theirs()).toBe('It reads the plan aloud.')

  // Saved again it is over theirs, which was seen.
  answer = says('It reads the plan twice.')
  await press('Save')
  await wait()
  expect(calls.runAction.mock.lastCall?.[0].input.was).toBe(
    'It reads the plan aloud.',
  )
  expect(field()).toBeNull()
})

it('keeps what was typed when new commits came with the other text', async () => {
  await open(says(`Reviewed at ${HEAD}.`))
  await press('Edit the description')
  await type('Mine.')
  const branch = { head: 'winter', base: 'main', head_sha: NEWER }
  answer = says(`Reviewed at ${NEWER}, all good.`, {}, { branch })
  await readAgain()
  expect(text()).toContain('New commits were pushed')
  expect(field()?.value).toBe('Mine.')
  await press('Save')
  expect(calls.runAction.mock.lastCall?.[0].input.was).toContain(NEWER)
})

it('keeps what was typed when their text is too long to be saved over', async () => {
  await open(says('It reads the plan.'))
  await press('Edit the description')
  await type('Mine.')
  answer = says('A very long', { cut: true })
  await readAgain()
  expect(field()?.value).toBe('Mine.')
  expect(theirs()).toBe('A very long')
  expect(text()).toContain('too long to be read whole')
  expect((button('Save') as HTMLButtonElement).disabled).toBe(true)
})

it('takes the own text for no other person’s when its answer got lost', async () => {
  await open(says('It reads the plan.'))
  await press('Edit the description')
  await type('Mine.')
  calls.runAction.mockRejectedValueOnce({ code: 'timeout', message: 'Slow.' })
  await press('Save')
  await wait()
  await type('Mine, and more.')
  answer = { ...says('Mine.\r\n'), read_at: '2026-12-02T09:01:00Z' }
  await readAgain()
  // Also when the editor is drawn anew and no longer knows what it sent.
  await press('Description')
  await press('Description')
  expect(field()?.value).toBe('Mine, and more.')
  expect(text()).not.toContain('Somebody has changed')
})

it('says when the title is another one by now, and keeps the typed one', async () => {
  await open(says('It reads the plan.'))
  await press('Edit the title')
  const box = () => document.querySelector<HTMLInputElement>('input')
  await settle(async () => {
    Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set?.call(box(), 'Mine')
    box()?.dispatchEvent(new Event('input', { bubbles: true }))
  })
  expect(text()).not.toContain('by now')
  answer = says('It reads the plan.', {}, { title: 'Theirs' })
  await readAgain()
  expect(box()?.value).toBe('Mine')
  expect(text()).toContain('The title is “Theirs” by now.')
  answer = says('It reads the plan.', {}, { title: 'Mine' })
  await press('Save')
  await wait()
  expect(calls.runAction.mock.lastCall?.[1]).toEqual({ title: 'Mine' })
  expect(box()).toBeNull()
})

it('takes a text back to its start for unchanged, whatever its line ends', async () => {
  await open(says('One.\r\nTwo.'))
  await press('Edit the description')
  const start = field()?.value ?? ''
  await type(`${start}!`)
  await type(start)
  expect((button('Save') as HTMLButtonElement).disabled).toBe(true)
  const kept = () => localStorage.getItem('iii::items-review-drafts') ?? ''
  expect(kept()).not.toContain('Two.')
  await type('Two. And more.')
  expect(kept()).toContain('Two.')
})

it('knows the start of the own long text again', async () => {
  await open(says('It reads the plan.'))
  await press('Edit the description')
  await type('Mine, which is very long.')
  answer = says('Mine, which', { cut: true })
  await readAgain()
  expect(text()).not.toContain('Somebody has changed')
  expect(theirs()).toBeUndefined()
})

it('can put the first text back over another one', async () => {
  await open(says('It reads the plan.'))
  await press('Edit the description')
  await type('Mine.')
  answer = says('Theirs.')
  await readAgain()
  await type('It reads the plan.')
  await press('Save')
  expect(calls.runAction.mock.lastCall?.[1]).toEqual({
    body: 'It reads the plan.',
  })
})

it('closes the editor once a text without an answer is there', async () => {
  await open(says('It reads the plan.'))
  await press('Edit the description')
  await type('Mine.')
  calls.runAction.mockRejectedValueOnce({ code: 'timeout', message: 'Slow.' })
  await press('Save')
  await wait()
  expect(field()?.value).toBe('Mine.')
  answer = { ...says('Mine.'), read_at: '2026-12-02T09:01:00Z' }
  await readAgain()
  expect(text()).toContain('It is saved.')
  expect(field()).toBeNull()
})

it('keeps what was typed while its place is folded or can’t be changed', async () => {
  await open(says('It reads the plan.'))
  await press('Edit the description')
  await type('Mine.')
  await press('Description')
  expect(field()).toBeNull()
  await press('Description')
  expect(field()?.value).toBe('Mine.')
  // As after a reload.
  await settle(async () => root.unmount())
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await open(says('It reads the plan.'))
  expect(field()?.value).toBe('Mine.')
  answer = { ...says('It reads the plan.'), can: [] }
  await readAgain()
  expect(field()?.value).toBe('Mine.')
  expect(text()).toContain("It can't be changed here any more")
  expect((button('Save') as HTMLButtonElement).disabled).toBe(true)
  await press('Cancel')
  expect(field()).toBeNull()
})

it('keeps a comment open that is resolved or hidden while it is changed', async () => {
  const edit = (id: string) =>
    act('edit', {
      input: { comment_id: id },
      needs: [{ field: 'body', name: 'Comment', required: true }],
    })
  const thread = (more: Partial<Talk>, reply: Partial<TalkReply> = {}) =>
    answerWith({
      talk: [
        said('one', {
          kind: 'thread',
          can: [edit('one')],
          replies: [{ ...said('two'), can: [edit('two')], ...reply }],
          ...more,
        }),
      ],
    })
  const first = async (at: number) =>
    settle(async () =>
      document
        .querySelectorAll<HTMLElement>('[aria-label="Edit the comment"]')
        [at].click(),
    )
  await open(thread({}))
  await first(0)
  await type('Mine.')
  answer = thread({ resolved: true })
  await readAgain()
  expect(field()?.value).toBe('Mine.')
  await press('Cancel')
  // Nothing is changed in it any more: folded like the others.
  expect(text()).not.toContain('Words of two')

  answer = thread({})
  await readAgain()
  await first(1)
  await type('Mine too.')
  answer = thread({}, { hidden: 'spam' })
  await readAgain()
  expect(field()?.value).toBe('Mine too.')
  expect(field()?.closest('details')?.open).toBe(true)
})

it('keeps a comment that somebody else changed, and deletes none', async () => {
  const comment = (value: string) =>
    answerWith({
      talk: [
        said('one', {
          body: { markup: 'markdown', value },
          can: [
            act('edit', {
              input: { comment_id: 'one', was: value },
              needs: [{ field: 'body', name: 'Comment', required: true }],
            }),
            act('delete', {
              input: { comment_id: 'one', was: value },
              asks: true,
            }),
          ],
        }),
      ],
    })
  await open(comment('First.'))
  await press('Edit the comment')
  await type('Mine.')
  // As GitHub's part sends it: the code beside the words.
  const refused = { code: 'changed', message: 'It is not what `was` says.' }
  calls.runAction.mockRejectedValueOnce(refused)
  answer = comment('Second.')
  await press('Save')
  await wait()
  expect(field()?.value).toBe('Mine.')
  expect(theirs()).toBe('Second.')
  await press('Cancel')

  await press('Delete the comment')
  calls.runAction.mockRejectedValueOnce(refused)
  answer = comment('Third.')
  const confirm = () =>
    [
      ...document.querySelectorAll<HTMLButtonElement>('[role=dialog] button'),
    ].find((node) => node.textContent === 'Delete')
  await settle(async () => confirm()?.click())
  await wait()
  expect(document.querySelector('[role=dialog]')?.textContent).toContain(
    'nothing was done',
  )
  expect(confirm()?.disabled).toBe(true)
})

it('keeps what is there when a refresh fails, and says so', async () => {
  await open(answerWith({ talk: [said('one')] }))
  answer = Object.assign(new Error('Harbor does not answer.'), {
    code: 'unavailable',
  })
  await readAgain()
  expect(text()).toContain('Words of one')
  expect(text()).toContain('Harbor does not answer. This is from')
})

const METHODS = {
  needs: [
    {
      field: 'method',
      name: 'How',
      required: true,
      values: ['squash', 'rebase'],
    },
  ],
}
const seenNow = { input: { head_sha: HEAD, base: 'main' } }

it('merges the commit on the screen, with the second click', async () => {
  const merge = act('merge', { ...METHODS, ...seenNow, asks: true })
  await open(answerWith({ can: [merge] }, { merge: { state: 'ready' } }))
  button('Squash and merge').focus()
  await press('Squash and merge')
  expect(calls.runAction).not.toHaveBeenCalled()
  answer = answerWith({}, { state: { category: 'merged' } })
  await confirm('Squash aaaaaaa into main?')
  expect(calls.runAction.mock.calls).toEqual([[merge, { method: 'squash' }]])
  expect(text()).toContain('It is merged.')
  // The button is gone, the focus isn't.
  expect(document.activeElement).toBe(button('More'))
})

it('says it when a merge only joins the queue', async () => {
  const merge = act('merge', { ...METHODS, ...seenNow, queues: true })
  await open(answerWith({ can: [merge] }, { merge: { state: 'ready' } }))
  await press('Add to the merge queue')
  answer = answerWith({ can: [act('leave_queue')] })
  await confirm('Add aaaaaaa to the merge queue of main?')
  expect(text()).toContain('It is in the merge queue.')
})

it('merges nothing that somebody pushed meanwhile', async () => {
  const merge = (head_sha: string) =>
    act('merge', { ...METHODS, input: { head_sha, base: 'main' }, asks: true })
  const at = (head_sha: string) =>
    answerWith(
      { can: [merge(head_sha)] },
      {
        merge: { state: 'ready' },
        branch: { head: 'winter', base: 'main', head_sha },
      },
    )
  await open(at(HEAD))
  answer = at(NEWER)
  await readAgain()
  calls.runAction.mockRejectedValue({ code: 'head_moved', message: 'Moved.' })
  await press('Squash and merge')
  await confirm('Squash aaaaaaa into main?')
  // What goes along is what was on the screen, so the worker refuses it.
  expect(calls.runAction.mock.calls[0][0].input.head_sha).toBe(HEAD)
  expect(text()).toContain('New commits arrived, so nothing was done.')
})

it('turns auto-merge on while something is missing, and off again', async () => {
  const auto = act('auto_merge', { ...METHODS, ...seenNow, asks: true })
  const why = 'A review is missing.'
  const merge = act('merge', { ...METHODS, blocked: { why } })
  await open(
    answerWith({ can: [merge, auto] }, { merge: { state: 'blocked' } }),
  )
  await press(/^Auto-merge/)
  const off = act('stop_auto_merge')
  answer = answerWith({ can: [merge, off] }, { merge: { state: 'blocked' } })
  await confirm('Auto-squash, later pushes too, into main?')
  expect(calls.runAction.mock.calls).toEqual([[auto, { method: 'squash' }]])
  expect(text()).toContain('Auto-merge is on')
  await press('More')
  await settle(async () =>
    [...document.querySelectorAll<HTMLElement>('[role=menuitem]')]
      .find((node) => node.textContent === 'Turn off auto-merge')
      ?.click(),
  )
  expect(calls.runAction.mock.lastCall?.[0]).toEqual(off)
})

it('sends a choice with its own fields, and says no to what nobody ticked', async () => {
  const merge = act('merge', {
    ...seenNow,
    choices: [
      { id: 'squash', name: 'Squash and merge', input: { squash: true } },
      { id: 'fast-forward', name: 'Fast-forward', input: { squash: false } },
    ],
    needs: [
      {
        field: 'remove_source_branch',
        name: 'Delete its branch',
        required: true,
        of: 'boolean',
      },
    ],
  })
  const ready = { merge: { state: 'ready' as const } }
  await open(answerWith({ can: [merge] }, ready))
  await press('Squash and merge')
  await confirm('Squash aaaaaaa into main?')
  const sent = () => calls.runAction.mock.lastCall?.[1]
  expect(sent()).toEqual({ squash: true, remove_source_branch: false })
  await press('More')
  await settle(async () =>
    document.querySelector<HTMLElement>('[role=menuitemcheckbox]')?.click(),
  )
  await press('Squash and merge')
  await confirm('Squash aaaaaaa into main?')
  expect(sent()).toEqual({ squash: true, remove_source_branch: true })
})

it('says it above the tabs when merging deletes the branch', async () => {
  const merge = act('merge', {
    ...seenNow,
    choices: [{ id: 'merge', name: 'Merge', input: { squash: false } }],
    needs: [
      {
        field: 'remove_source_branch',
        name: 'Delete the branch winter',
        required: true,
        of: 'boolean',
        value: true,
      },
    ],
  })
  await open(answerWith({ can: [merge] }, { merge: { state: 'ready' } }))
  expect(text()).toContain('also does this: Delete the branch winter')
  await press('Merge')
  await confirm('Merge aaaaaaa into main?')
  expect(calls.runAction.mock.lastCall?.[1]).toEqual({
    squash: false,
    remove_source_branch: true,
  })
})

it('says before the click what a merge sets off, and starts anew when that changes', async () => {
  const merge = (also: string[]) =>
    act('merge', { ...METHODS, ...seenNow, also })
  const at = (also: string[]) =>
    answerWith({ can: [merge(also)] }, { merge: { state: 'ready' } })
  await open(at(['Runs the nightly job']))
  expect(text()).toContain('Merging it also does this: Runs the nightly job')
  await press('Squash and merge')
  answer = at(['Deploys to production and 2 more'])
  await readAgain()
  expect(text()).toContain('also does this: Deploys to production and 2 more')
  // It asks about something else now, so this is a first click.
  await confirm('Squash and merge')
  expect(calls.runAction).not.toHaveBeenCalled()
  await confirm('Squash aaaaaaa into main?')
  expect(calls.runAction).toHaveBeenCalledTimes(1)
})

it('asks before anything else that sets something off', async () => {
  const also = ['Deploys to staging']
  await open(answerWith({ can: [act('update_branch', { also })] }))
  await press('More')
  await settle(async () =>
    [...document.querySelectorAll<HTMLElement>('[role=menuitem]')]
      .find((node) => node.textContent?.startsWith('Update branch'))
      ?.click(),
  )
  expect(calls.runAction).not.toHaveBeenCalled()
  expect(document.querySelector('[role=dialog]')?.textContent).toContain(
    'Deploys to staging',
  )
})

it('says what goes with it while it goes in by itself, whatever is ticked', async () => {
  const branch = {
    field: 'remove_source_branch',
    name: 'Delete the branch winter',
    required: true,
    of: 'boolean' as const,
    value: true,
  }
  const merge = act('merge', {
    ...seenNow,
    choices: [{ id: 'merge', name: 'Merge', input: { squash: false } }],
    needs: [branch],
  })
  const can = [merge, act('stop_auto_merge')]
  await open(answerWith({ can }, { merge: { state: 'waiting', auto: {} } }))
  await press('More')
  expect(text()).toContain('If you merge it now')
  await settle(async () =>
    document.querySelector<HTMLElement>('[role=menuitemcheckbox]')?.click(),
  )
  expect(text()).toContain('also does this: Delete the branch winter')
})

it('keeps the way it is merged for the next one', async () => {
  const merge = act('merge', { ...METHODS, ...seenNow })
  await open(answerWith({ can: [merge] }, { merge: { state: 'ready' } }))
  await press('More')
  await settle(async () =>
    [...document.querySelectorAll<HTMLElement>('[role=menuitemradio]')]
      .find((node) => node.textContent === 'Rebase and merge')
      ?.click(),
  )
  expect(button('Rebase and merge')).toBeTruthy()
  expect(localStorage.getItem('iii::merge-method')).toBe('rebase')
})

it('starts with the method that is set, and merges nothing before it is known', async () => {
  localStorage.setItem('iii::merge-method', 'squash')
  const mergeable = answerWith(
    { can: [act('merge', { ...METHODS, ...seenNow })] },
    { merge: { state: 'ready' } },
  )
  usual.isReading = true
  await open(mergeable)
  await press('Squash and merge')
  expect(() => button('Squash aaaaaaa into main?')).toThrow()

  Object.assign(usual, {
    settings: { merge_method: 'rebase' },
    isReading: false,
  })
  await open(mergeable)
  button('Rebase and merge')
  expect(text()).not.toContain('Check the method')
  usual.isUnsure = true
  await open(mergeable)
  expect(text()).toContain('Check the method')
  // One this repository doesn't allow is never offered.
  usual.settings = { merge_method: 'merge' }
  await open(mergeable)
  button('Squash and merge')
})

it('keeps the order of the comments, also for the next item', async () => {
  const talk = [said('one'), said('two')]
  const isTurned = () =>
    text().indexOf('Words of two') < text().indexOf('Words of one')
  await open(answerWith({ talk }))
  expect(isTurned()).toBe(false)
  await press('Show the newest first')
  expect(isTurned()).toBe(true)

  await settle(async () => root.render(null))
  await open(
    answerWith(
      { talk },
      { id: 'issue:code.example/harbor/ferry#13', kind: 'issue' },
    ),
  )
  expect(isTurned()).toBe(true)
  button('Show the oldest first')
})

it('shows a check in a state it doesn’t know, and doesn’t call it passed', async () => {
  const odd = { id: '3', name: 'tide', state: 'cancelled' as 'failed' }
  await open(answerWith({ checks: [odd] }))
  expect(button('Checks: 1 waiting of 1')).toBeTruthy()
  await press(/^Checks: /)
  expect(text()).toContain('Cancelled')
})

it('greys out what is blocked, with the reason', async () => {
  const why = 'A review of yours waits there.'
  await open(answerWith({ can: [{ ...approve(), blocked: { why } }] }))
  expect(button('Approve').getAttribute('aria-disabled')).toBe('true')
  await press('Approve')
  expect(document.querySelector('[role=dialog]')).toBeNull()
})

it('shows the milestone once, though it is among the fields as well', async () => {
  const fields = [
    { name: 'milestone', value: 'Winter' },
    { name: 'due', value: 'Friday' },
  ]
  const milestone = { id: '1', title: 'Winter' }
  await open(answerWith({ milestone }, { fields }))
  expect(text().split('Winter')).toHaveLength(2)
  expect(text()).toContain('Milestone')
  expect(text()).not.toContain('milestone')
  expect(text()).toContain('Friday')
  // Only among the fields: there it stays.
  answer = answerWith({}, { fields })
  await readAgain()
  expect(text()).not.toContain('Milestone')
  expect(text()).toContain('milestone')
  expect(text()).toContain('Winter')
})

it('holds back pictures from elsewhere, and leads relative links there', async () => {
  const value =
    '[plan](docs/plan.md) ![quay](https://pics.example/quay.png) <img src="https://pics.example/two.png">'
  const base_url = 'https://code.example/harbor/ferry/blob/main/'
  await open(answerWith({ body: { markup: 'markdown', value, base_url } }))
  expect(document.querySelector('img')).toBeNull()
  expect(text().match(/from pics\.example/g)).toHaveLength(2)
  expect(document.querySelector('a[href$="docs/plan.md"]')).toHaveProperty(
    'href',
    `${base_url}docs/plan.md`,
  )
})

it('finds files somebody uploaded, where the service keeps them apart', async () => {
  const link = (name: string) =>
    document.querySelector<HTMLAnchorElement>(`a[href$="${name}"]`)?.href
  const value =
    '[log](/uploads/ab12/log.txt) [plan](/docs/plan.md) [far](//far.example/x.md)'
  const base_url = 'https://code.example/harbor/ferry/-/blob/main/'
  const uploads_url = 'https://code.example/harbor/ferry'
  const body = { markup: 'markdown', value, base_url }
  await open(answerWith({ body: { ...body, uploads_url } }))
  expect(link('log.txt')).toBe(`${uploads_url}/uploads/ab12/log.txt`)
  expect(link('plan.md')).toBe(`${base_url}docs/plan.md`)
  expect(link('x.md')).toBe('https://far.example/x.md')
})

it('starts from the host where nothing is said of uploads', async () => {
  const base_url = 'https://code.example/harbor/ferry/blob/main/'
  const value = '[plan](/docs/plan.md)'
  await open(answerWith({ body: { markup: 'markdown', value, base_url } }))
  expect(document.querySelector('a[href$="docs/plan.md"]')).toHaveProperty(
    'href',
    'https://code.example/docs/plan.md',
  )
})

it('asks who reads a comment, and sends none before that', async () => {
  const comment = act('comment', {
    needs: [
      { field: 'body', name: 'Comment', required: true },
      {
        field: 'internal',
        name: 'Who reads it',
        required: true,
        of: 'boolean',
        values: [
          { id: true, name: 'Internal note' },
          { id: false, name: 'Reply to the customer' },
        ],
      },
    ],
  })
  await open(answerWith({ can: [comment] }))
  await press('Comment or review')
  const box = document.querySelector('textarea') as HTMLTextAreaElement
  await settle(async () => {
    Object.getOwnPropertyDescriptor(
      HTMLTextAreaElement.prototype,
      'value',
    )?.set?.call(box, 'It works again.')
    box.dispatchEvent(new Event('input', { bubbles: true }))
  })
  const choices = () => [
    ...document.querySelectorAll<HTMLElement>('[role=radio]'),
  ]
  expect(choices().map((one) => one.getAttribute('aria-checked'))).toEqual([
    'false',
    'false',
  ])
  const send = () =>
    document.querySelector<HTMLButtonElement>('form button[type=submit]')
  expect(send()?.disabled).toBe(true)
  await settle(async () => choices()[1].click())
  // The button says who will read it.
  expect(send()?.textContent).toBe('Reply to the customer')
  await settle(async () => send()?.click())
  await wait()
  expect(calls.runAction).toHaveBeenCalledWith(comment, {
    body: 'It works again.',
    internal: false,
  })
})

it('takes no choice over to the next comment, and no answer without one', async () => {
  const internal = {
    field: 'internal',
    name: 'Who reads it',
    required: true,
    of: 'boolean' as const,
    values: [
      { id: true, name: 'Internal note' },
      { id: false, name: 'Reply to the customer' },
    ],
  }
  const comment = act('comment', {
    needs: [{ field: 'body', name: 'Comment', required: true }, internal],
  })
  const close = act('close', {
    needs: [{ field: 'comment', name: 'Comment', required: false }],
  })
  await open(
    answerWith({
      can: [comment, close],
      talk: [said('t1', { kind: 'thread', can: [comment] })],
    }),
  )
  // In a thread there is no place to choose, so nothing goes out from there.
  expect(button('Answer').getAttribute('aria-disabled')).toBe('true')
  await press('Comment or review')
  const type = (words: string) =>
    settle(async () => {
      const box = document.querySelector('textarea') as HTMLTextAreaElement
      Object.getOwnPropertyDescriptor(
        HTMLTextAreaElement.prototype,
        'value',
      )?.set?.call(box, words)
      box.dispatchEvent(new Event('input', { bubbles: true }))
    })
  await type('For the customer.')
  expect(() => button('Close with comment…')).toThrow()
  const chosen = () =>
    [...document.querySelectorAll('[role=radio]')].filter(
      (one) => one.getAttribute('aria-checked') === 'true',
    )
  await settle(async () =>
    document.querySelectorAll<HTMLElement>('[role=radio]')[1].click(),
  )
  expect(chosen()).toHaveLength(1)
  // Sent or cleared, here or in another window: the box is empty.
  await type('')
  await type('Only for us.')
  expect(chosen()).toHaveLength(0)
})

it('marks a comment that not everybody can read, and doesn’t hide it', async () => {
  const internal = said('for us', { hidden: 'internal' })
  await open(answerWith({ talk: [internal, said('junk', { hidden: 'spam' })] }))
  expect(text()).toContain('Words of for us')
  expect(text()).toContain('Internal')
  expect(text()).toContain('Hidden as spam')
  expect(text()).not.toContain('Words of junk')
})

it('says so when a document is there but says nothing', async () => {
  const value = JSON.stringify({
    type: 'doc',
    content: [{ type: 'paragraph' }],
  })
  await open(answerWith({ body: { markup: 'adf', value } }))
  expect(text()).toContain('There is no description.')
})

it('leads to the website from a link to what can’t be read here', async () => {
  answer = new Error('not_found: Nothing there.')
  const url = 'https://code.example/hidden/ferry/pull/9'
  await settle(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <ItemDetail
          worker="made-up"
          id="pull_request:code.example/hidden/ferry#9"
          url={url}
          visible
          onClose={() => {}}
        />
      </QueryClientProvider>,
    ),
  )
  await wait()
  expect(button('Open it there').getAttribute('href')).toBe(url)
})

it('goes on under the new name of an issue that was moved', async () => {
  const moved = answerWith(
    {},
    { id: 'issue:code.example/new#7', key: '7', ref: '10' },
  )
  const onMoved = vi.fn()
  answer = moved
  await settle(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <ItemDetail
          worker="made-up"
          id="issue:code.example/old#3"
          visible
          onMoved={onMoved}
          onClose={() => {}}
        />
      </QueryClientProvider>,
    ),
  )
  await wait()
  expect(onMoved).toHaveBeenCalledTimes(1)
  expect(onMoved).toHaveBeenCalledWith({ ...moved.item, worker: 'made-up' })
  // Opened again under it, nothing has to be read first.
  expect(
    queries.getQueryData(['items', 'item', 'made-up', moved.item.id]),
  ).toMatchObject({ item: { key: '7' } })
})

it('observes an item by its id once its worker says that it watches it', async () => {
  observed.length = 0
  answer = answerWith()
  const { item } = answer
  const was = { ...item, id: 'pull_request:code.example/old#12' }
  let say = () => {}
  let sources: () => Promise<object> = () =>
    new Promise((resolve) => {
      say = () => resolve({ sources: [], watches: ['item'] })
    })
  calls.callWorker.mockImplementation(async (_, name: string) =>
    name === 'sources' ? sources() : answer,
  )
  const show = (row: typeof item) =>
    settle(async () =>
      root.render(
        <QueryClientProvider client={queries}>
          <ItemDetail
            worker="made-up"
            id={row.id}
            row={{ ...row, worker: 'made-up' }}
            visible
            onClose={() => {}}
          />
        </QueryClientProvider>,
      ),
    )
  await show(was)
  await vi.waitFor(() => expect(text()).toContain(item.title))
  // Nobody has said yet how: the worker isn't asked to look twice.
  expect(observed).toEqual([])
  await settle(async () => say())
  await wait()
  // It goes on under its new name, and its accounts can't be read for once.
  await show(item)
  sources = async () => {
    throw new Error('unavailable: Away.')
  }
  await settle(() =>
    queries.invalidateQueries({ queryKey: ['items', 'sources'] }),
  )
  await wait()
  expect(observed.map(({ args }) => args)).toEqual([{ ids: [item.id] }])
})

it('hears of a change where the item is now, whatever it was opened as', async () => {
  observed.length = 0
  answer = answerWith()
  const { id, host, scope } = answer.item
  await settle(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <ItemDetail
          worker="made-up"
          id="pull_request:code.example/old/name#12"
          visible
          onClose={() => {}}
        />
      </QueryClientProvider>,
    ),
  )
  await wait()
  expect(observed.at(-1)?.args).toEqual({
    kinds: ['pull_request'],
    places: [{ host, scope }],
  })
  answer = answerWith({}, { title: 'Read the summer plan' })
  await settle(async () => observed.at(-1)?.tell({ items: [id] }))
  await vi.waitFor(async () => {
    await wait()
    expect(text()).toContain('Read the summer plan')
  })
})

it('opens an issue as an issue, whatever it was asked as', async () => {
  const can = [
    act('comment', {
      needs: [{ field: 'body', name: 'Comment', required: true }],
    }),
  ]
  await open(answerWith({ can }, { kind: 'issue', branch: null }))
  expect(document.querySelector('[role=tablist]')).toBeNull()
  expect(document.querySelector('textarea')).not.toBeNull()
})

const CREDIT = 'Co-authored-by: Claude <noreply@anthropic.com>'
const PERSON = 'Co-authored-by: Bo <bo@code.example>'
const writes = (value: string) => ({
  head_sha: HEAD,
  messages: [{ field: 'body', name: 'Merge message', value }],
})
const KNOWN = { merge_method: null, remove_agent_credits: true }
const withMessage = () =>
  answerWith(
    {
      can: [
        act('merge', {
          ...seenNow,
          choices: [{ id: 'merge', name: 'Merge' }],
          message: true,
        }),
      ],
    },
    { merge: { state: 'ready' } },
  )
const asked = (name: string) =>
  calls.callWorker.mock.calls.filter(([, one]) => one === name)
const merged = () => calls.runAction.mock.lastCall?.[1]

it('shows the message a merge writes, and sends it without agent credits', async () => {
  usual.settings = KNOWN
  calls.callWorker.mockImplementation(async (_, name: string) => {
    if (name === 'sources') return { sources: [] }
    return name === 'merge-message'
      ? writes(`Wider quay.\n\n${PERSON}\n${CREDIT}`)
      : answer
  })
  await open(withMessage())
  await press('Merge message, without agent credits')
  const shown = document.querySelector('[aria-label="Merge message"]')
  expect(shown?.textContent).toBe(`Wider quay.\n\n${PERSON}`)
  await press('Merge')
  await confirm('Merge aaaaaaa into main?')
  expect(merged()).toEqual({
    method: 'merge',
    body: `Wider quay.\n\n${PERSON}`,
  })
})

it('sends the title where nothing but credits is left, and nothing where none are', async () => {
  usual.settings = KNOWN
  let value = CREDIT
  calls.callWorker.mockImplementation(async (_, name: string) => {
    if (name === 'sources') return { sources: [] }
    return name === 'merge-message' ? writes(value) : answer
  })
  await open(withMessage())
  await press('Merge')
  await confirm('Merge aaaaaaa into main?')
  expect(merged()).toMatchObject({ body: 'Read the winter plan' })

  value = `Wider quay.\n\n${PERSON}`
  await settle(() => queries.resetQueries())
  await wait()
  button('Merge message')
  await press('Merge')
  await confirm('Merge aaaaaaa into main?')
  expect(merged()).toEqual({ method: 'merge' })

  // Somebody wants to keep them.
  usual.settings = { merge_method: null, remove_agent_credits: false }
  value = CREDIT
  await settle(() => queries.resetQueries())
  calls.runAction.mockClear()
  await open(withMessage())
  await press('Merge')
  await confirm('Merge aaaaaaa into main?')
  expect(merged()).toEqual({ method: 'merge' })

  // A harness without these settings: as it always was.
  usual.settings = null
  await open(withMessage())
  calls.callWorker.mockClear()
  await settle(() => queries.resetQueries())
  await wait()
  expect(asked('merge-message')).toEqual([])
  button('Merge')
})

it('merges nothing before the message is known, and says when it can’t be', async () => {
  usual.settings = KNOWN
  let fail = (_: Error) => {}
  calls.callWorker.mockImplementation(async (_, name: string) => {
    if (name === 'sources') return { sources: [] }
    return name === 'merge-message'
      ? new Promise((_, reject) => {
          fail = reject
        })
      : answer
  })
  answer = withMessage()
  await settle(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <ItemDetail
          worker="made-up"
          id={answer instanceof Error ? '' : answer.item.id}
          visible
          onClose={() => {}}
        />
      </QueryClientProvider>,
    ),
  )
  await vi.waitFor(async () => {
    await settle(async () => {})
    button('Merge')
  })
  await settle(async () => button('Merge').click())
  expect(() => button('Merge aaaaaaa into main?')).toThrow()
  await settle(async () => fail(new Error('It took too long.')))
  await wait()
  expect(text()).toContain('so the service writes its own: It took too long.')
})

const WITH_REPORTS = {
  id: '1',
  provider: 'made-up',
  name: 'Harbor',
  host: 'code.example',
  kinds: ['pull_request'],
  states: [],
  filters: [],
  sorts: [],
  reports: true,
}
const attached = (more: object = {}) => ({
  available: true,
  reports: [
    {
      report: '3',
      name: 'Before and after',
      kind: 'report',
      url: 'https://code.example/harbor/ferry/pull/12/artifacts/3',
      by: { id: 'mira', name: 'Mira Holt' },
      updated_at: '2026-12-01T10:00:00Z',
      behind: 2,
      pictures: 1,
      excerpt: 'The quay is wider now',
    },
  ],
  problems: [],
  read_at: '2026-12-01T10:00:00Z',
  ...more,
})
it('shows what is attached to a pull request, and reads the text of one that is opened', async () => {
  others = {
    sources: { sources: [WITH_REPORTS] },
    reports: attached(),
    report: {
      report: '3',
      text: { markup: 'markdown', value: 'All **six** boats.' },
      read_at: '2026-12-01T10:00:00Z',
    },
  }
  await open(answerWith())
  await press('Artifacts (1)')
  expect(text()).toContain('2 commits since')
  expect(text()).toContain('1 picture')
  expect(asked('report')).toEqual([])
  await press(/^Before and after/)
  expect(text()).toContain('All six boats.')
  expect(asked('report')).toEqual([
    [
      'made-up',
      'report',
      { id: 'pull_request:code.example/harbor/ferry#12', report: '3' },
    ],
  ])
  expect(button('Open on Harbor').getAttribute('href')).toBe(
    'https://code.example/harbor/ferry/pull/12/artifacts/3',
  )
})

it('says that the text of a report is old, and asks again for it', async () => {
  const report = (value: string, more: object = {}) => ({
    report: '3',
    text: { markup: 'markdown', value },
    read_at: '2026-12-01T10:00:00Z',
    ...more,
  })
  const problem = { code: 'unavailable', message: 'The service is away.' }
  others = {
    sources: { sources: [WITH_REPORTS] },
    reports: attached(),
    report: report('Five boats.', {
      late: { since: '2026-12-01T09:00:00Z', problem },
    }),
  }
  await open(answerWith())
  await press('Artifacts (1)')
  await press(/^Before and after/)
  expect(text()).toContain('Five boats.')
  expect(text()).toContain('This may be old: The service is away.')
  // Folded and opened again it isn't taken for the newest.
  others.report = report('Six boats.')
  await press(/^Before and after/)
  await press(/^Before and after/)
  expect(text()).toContain('Six boats.')
  expect(text()).not.toContain('This may be old')
  // Now it is, and stays.
  const before = asked('report').length
  await press(/^Before and after/)
  await press(/^Before and after/)
  expect(asked('report')).toHaveLength(before)
})

it('has no tab for them where the service has none, and says when they can’t be read', async () => {
  await open(answerWith())
  // A worker that doesn't know them is never asked.
  expect(asked('reports')).toEqual([])
  expect(() => button(/^Artifacts/)).toThrow()

  others = {
    sources: { sources: [WITH_REPORTS] },
    reports: attached({ available: false, why: 'Not here.', reports: [] }),
  }
  await settle(() => queries.resetQueries())
  await wait()
  expect(asked('reports')).toHaveLength(1)
  expect(() => button(/^Artifacts/)).toThrow()

  others.reports = attached({
    reports: [],
    problems: [{ code: 'timeout', message: 'It took too long.' }],
  })
  await settle(() =>
    queries.invalidateQueries({ queryKey: ['items', 'reports'] }),
  )
  await wait()
  await press('Artifacts')
  expect(text()).toContain('It took too long.')
})

it('keeps the list of what is attached until the one for a new commit is there', async () => {
  others = { sources: { sources: [WITH_REPORTS] }, reports: attached() }
  await open(answerWith())
  await press('Artifacts (1)')
  calls.callWorker.mockImplementation(async (_, name: string) => {
    if (name === 'reports') throw new Error('It is away.')
    return others[name] ?? answer
  })
  answer = answerWith(
    {},
    { branch: { head: 'w', base: 'main', head_sha: NEWER } },
  )
  await readAgain()
  await press('Load new commits')
  expect(asked('reports')).toHaveLength(2)
  expect(text()).toContain('Before and after')
  expect(text()).toContain('This may be old: It is away.')
})
