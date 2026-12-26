// @vitest-environment jsdom
// D-330: a ready fix in Needs you says what is known of it, apart from what isn't, and its main change without being opened.
import type { Host } from '@iii-dev/console-ui'
import { act, type ButtonHTMLAttributes, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { AttentionItem } from './types'

vi.mock('@iii-dev/console-ui', () => {
  const none = () => null
  const button = ({
    acts: _,
    variant,
    size: _s,
    label,
    ...p
  }: ButtonHTMLAttributes<HTMLButtonElement> & { acts?: boolean; variant?: string; size?: string; label?: string }) => (
    <button aria-label={label} data-variant={variant} {...p} />
  )
  const plain = ({ children }: { children?: ReactNode }) => <span>{children}</span>
  return {
    Chip: plain,
    DropdownMenu: plain,
    DropdownMenuTrigger: plain,
    DropdownMenuContent: plain,
    DropdownMenuLabel: plain,
    DropdownMenuSeparator: none,
    Kbd: plain,
    Skeleton: none,
    Badge: plain,
    Button: button,
    IconButton: button,
    Input: none,
    StatusPanel: none,
    Switch: none,
    DropdownMenuItem: ({ onSelect, children }: { onSelect?: () => void; children?: ReactNode }) => (
      <button type="button" onClick={onSelect}>
        {children}
      </button>
    ),
    Dialog: plain,
    DialogContent: plain,
    DialogTitle: plain,
    DialogDescription: plain,
    Eyebrow: plain,
    useConfirm: () => ({ confirm: async () => true, dialog: null }),
  }
})
vi.mock('./messages', () => ({ MessageRow: () => null }))

import { fetchFixes } from './api'
import { changingItems, type Fix, fixNote, fixOfItem, useOnMessage, withoutDeploy } from './fix-ready'
import type { QueueEntry } from './model'
import { type NeedsHandlers, NeedsYouPanel, NeedsYouRow } from './needsyou'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const READY =
  'Region name: the release check now uses centro_oeste, and 2 more changes. Checked on this machine. Deploy it to get your change live in production.'
const fix = (over: Partial<Fix> = {}): Fix => ({
  handoff_id: 'h',
  session_id: 's',
  environment_id: 'env',
  deployment_number: 41,
  about: 'd41',
  state: 'ready',
  commit: 'c0ffee',
  pull_url: 'https://github.com/ada/loja-api/pull/8',
  pull_request: 8,
  changes: [
    {
      what: 'Region name: the release check now uses centro_oeste',
      files: [{ file: 'release.py', added: 1, removed: 2 }],
      tested: 'no',
    },
    {
      what: 'Added a /health route',
      files: [
        { file: 'workers/api/app.py', added: 4, removed: 0 },
        { file: 'worker-compose.yaml', added: 1, removed: 1 },
      ],
      tested: 'said',
    },
    { files: [{ file: 'workers/api/requirements.txt', added: 3, removed: 0, is: 'new' }] },
  ],
  ...over,
})
const item = (over: Partial<AttentionItem> = {}) =>
  ({
    id: 'control-plane:fix:1',
    activity_id: 'a',
    project_id: 'p',
    source: 'control-plane',
    kind: 'action_required',
    severity: 'warning',
    title: 'Fix ready · 4 files',
    description: READY,
    state: 'open',
    created_at: 900_000,
    waits: true,
    subject: { type: 'fix', value: JSON.stringify({ environment: 'env', about: 'd41', commit: 'c0ffee' }) },
    actions: [
      { id: 'deploy', label: 'Deploy the fix', style: 'primary' },
      { id: 'dismiss', label: 'Dismiss' },
    ],
    ...over,
  }) as unknown as AttentionItem

describe('a ready fix in Needs you (D-330)', () => {
  let root: Root
  let box: HTMLElement
  let sent: unknown[]
  beforeEach(() => {
    sent = []
    box = document.body.appendChild(document.createElement('div'))
    root = createRoot(box)
  })
  afterEach(async () => {
    await act(async () => root.unmount())
    box.remove()
  })
  const handlersOf = (fixes: Fix[]) =>
    ({
      host: {
        iii: {
          call: async (_: string, input: unknown) => {
            sent.push(input)
            return { status: 'completed' }
          },
          addConnectionStateListener: () => () => undefined,
        },
      } as unknown as Host,
      projectName: () => 'loja-api',
      onChanged: () => undefined,
      fixOf: (i: AttentionItem) => fixOfItem(i, fixes),
      machineName: 'Máquina A',
    }) as unknown as NeedsHandlers
  const draw = (fixes: Fix[], { phone = false, of = item() } = {}) => {
    const handlers = handlersOf(fixes)
    return act(async () =>
      root.render(
        <NeedsYouRow
          entry={{ item: of, activity: null, tone: 'wait', pin: 1 } as unknown as QueueEntry}
          handlers={handlers}
          narrow={phone}
          now={1_000_000}
          step={null}
          onActing={() => undefined}
        />,
      ),
    )
  }
  const button = (name: string) => [...box.querySelectorAll('button')].find((b) => b.textContent === name)
  const press = (name: string) => act(async () => button(name)?.click())
  const signs = () =>
    [...box.querySelectorAll('.cp-fx-signs > span')].map((s) => [
      s.textContent,
      s.querySelector('i')?.getAttribute('data-is'),
    ])

  it('is named by its number, with the main change whole and its file, and one press puts it live', async () => {
    await draw([fix()])
    expect(box.querySelector('.cp-fx-t')?.textContent).toBe('Fix #41 ready loja-api')
    expect(box.querySelector('.cp-fx-main > b')?.textContent).toBe(
      'Region name: the release check now uses centro_oeste',
    )
    expect(box.querySelector('.cp-fx-files')?.textContent).toBe('release.py +1 −2')
    // The sentence of the machine says the same again: it isn't there.
    expect(box.textContent).not.toContain('Deploy it to')
    expect(button('Deploy the fix')?.dataset.variant).toBe('primary')
    expect(button('Deploy the fix')?.title).toBe('Merges PR #8 and puts it live')
    await press('Deploy the fix')
    expect(sent).toEqual([expect.objectContaining({ item_id: 'control-plane:fix:1', action_id: 'deploy' })])
  })
  it('says in green that it builds and starts here, which every ready fix did', async () => {
    await draw([fix()])
    expect(signs()[0]).toEqual(['Builds and starts on Máquina A', 'seen'])
    expect(box.querySelector('.cp-fx-tile path')?.getAttribute('data-is')).toBe('seen')
  })
  it('says apart whether the fix was tested, by its main change', async () => {
    const said = async (tested?: string) => {
      await draw([
        fix({
          changes: [
            { what: 'One', files: [], tested },
            { what: 'Two', files: [], tested: 'seen' },
          ],
        }),
      ])
      return signs()[1]
    }
    expect(await said('seen')).toEqual(['The fix itself was tested', 'seen'])
    expect(await said('said')).toEqual(['Its agent says it tested the fix', 'said'])
    expect(await said('no')).toEqual(["The fix itself wasn't tested", 'no'])
    for (const other of [undefined, 'a word of tomorrow'])
      expect(await said(other)).toEqual(['?Not known if the fix was tested', 'unknown'])
  })
  it('speaks of the main change where another one comes first, which the closed card shows', async () => {
    await draw([
      fix({
        changes: [
          { what: 'Newer', files: [], tested: 'no' },
          { what: 'Main', files: [], tested: 'said', main: true },
        ],
      }),
    ])
    expect(signs()[1]).toEqual(['Its agent says it tested the fix', 'said'])
    expect(box.querySelectorAll('.cp-fx-tile path')[1]?.getAttribute('data-is')).toBe('said')
    expect(box.querySelector('.cp-fx-main > b')?.textContent).toBe('Newer')
  })
  it('keeps every other action within reach, on a computer and on a phone', async () => {
    for (const phone of [false, true]) {
      sent = []
      await draw([fix()], { phone })
      expect(box.querySelector('[aria-label="More actions for Fix #41 ready"]')).not.toBeNull()
      await press('Dismiss')
      expect(sent).toEqual([expect.objectContaining({ action_id: 'dismiss' })])
      await act(async () => root.render(null))
    }
  })
  it('refused, leads with asking to check it again, or with nothing when nobody can do anything', async () => {
    const again = { id: 'check_again', label: 'Ask to check it again', style: 'primary' }
    const dismiss = { id: 'dismiss', label: 'Dismiss' }
    const refused = (actions: unknown[]) => item({ description: 'The pull request has conflicts.', actions } as never)
    await draw([fix()], { phone: true, of: refused([again, dismiss]) })
    expect(button('Ask to check it again')?.dataset.variant).toBe('primary')
    expect(button('Dismiss')?.dataset.variant).toBeUndefined()
    await draw([fix()], { phone: true, of: refused([dismiss]) })
    expect(box.querySelector('.cp-fx-go')).toBeNull()
    expect(button('Dismiss')).toBeDefined()
  })
  it('opens the other changes right there and folds them, with the focus on its button', async () => {
    await draw([fix({ more_files: 3 })])
    expect(box.textContent).not.toContain('See what changed')
    await press('2 more changes')
    expect([...box.querySelectorAll('.cp-fx-card li')].map((l) => l.textContent)).toEqual([
      'Region name: the release check now uses centro_oesterelease.py +1 −2Not tested',
      'Added a /health routeworkers/api/app.py +4 −0worker-compose.yaml +1 −1Its agent says it tested this',
      'Also changes, with no word of the agentworkers/api/requirements.txt +3 −0 new?Not known if it was tested',
      '3 more files',
    ])
    expect(box.querySelector('a')?.href).toBe('https://github.com/ada/loja-api/pull/8/files')
    expect(document.activeElement).toBe(button('Fold'))
    await press('Fold')
    expect(document.activeElement).toBe(button('2 more changes'))
  })
  it('with one change alone, has the way to it in sight, and none when it has no pull request', async () => {
    const one = fix().changes?.slice(0, 1)
    await draw([fix({ changes: one })], { phone: true })
    expect([box.querySelector('a')?.textContent, box.querySelector('.cp-fx-more')]).toEqual(['See what changed', null])
    await draw([fix({ changes: one, pull_url: null })])
    expect(box.querySelector('a')).toBeNull()
  })
  it('is as before without its changes, of another commit, and of commits of the person', async () => {
    for (const other of [
      fix({ changes: undefined }),
      fix({ commit: 'other' }),
      fix({ about: 'unpublished' }),
      fix({ state: 'working' }),
    ]) {
      await draw([other])
      expect(box.querySelector('.cp-fx')).toBeNull()
      expect(box.textContent).toContain('Fix ready · 4 files')
      expect(button('Dismiss')).toBeDefined()
    }
  })
  it('keeps what only the machine says: a refusal, a cause that was not found, commits that stay behind', () => {
    expect(fixNote(READY)).toBeNull()
    expect(fixNote(`${READY} Leaves out your commit Ignore .venv/, not on GitHub yet.`)).toBe(
      'Leaves out your commit Ignore .venv/, not on GitHub yet.',
    )
    expect(
      fixNote(
        "The port. Checked, but the cause wasn't found. Deploying it may not get your change live in production.",
      ),
    ).toBe("Checked, but the cause wasn't found. Deploying it may not get your change live in production.")
    expect(fixNote('The pull request has conflicts.')).toBe('The pull request has conflicts.')
  })
  it('without the worker of iii cloud there are no fixes, and nothing fails', async () => {
    expect(await fetchFixes({ call: async () => Promise.reject(new Error('function_not_found')) } as never)).toEqual([])
  })

  const on = (over: Partial<Fix> = {}) => fix({ state: 'working', on_message: true, commit: null, ...over })
  it('with its agent on a message, says so with what was ready under it, and offers no deploy (D-331)', async () => {
    for (const phone of [false, true]) {
      await draw([on()], { phone })
      expect(box.querySelector('.cp-fx-t')?.textContent).toContain('Its agent is on your message')
      expect(box.querySelector('.cp-fx-card')?.textContent).toBe('What was ready3 changes')
      expect(signs()).toEqual([])
      expect(box.textContent).not.toMatch(/Deploy|Region name/)
      await press('3 changes')
      expect(box.querySelectorAll('.cp-fx-card li')).toHaveLength(3)
      expect(box.querySelector('.cp-fx-see')).not.toBeNull()
      await act(async () => root.render(null))
    }
  })
  it('back with something else, says what changed and what was taken out (D-331)', async () => {
    const changes = [
      { what: 'Freight table', files: [{ file: 'frete.py' }], tested: 'no', after_message: true },
      { what: 'Added a /health route', files: [], tested: 'no', main: true },
    ]
    await draw([
      fix({ after_message: 'changed', changes, taken_out: [{ what: 'Region name', files: [{ file: 'release.py' }] }] }),
    ])
    expect(box.querySelector('.cp-fx-seal')?.textContent).toBe('Changed after your message')
    expect(button('Deploy the fix')).toBeDefined()
    await press('1 more change')
    expect([...box.querySelectorAll('.cp-fx-card li')].map((l) => l.textContent)).toEqual([
      'Changed after your messageFreight tablefrete.py Not tested',
      'Added a /health routeNot tested',
      'Taken out after your messageRegion namerelease.py ',
    ])
    expect(box.querySelector('.cp-fx-card s')?.textContent).toBe('Region name')
    // Something was only taken out: that is still one press away.
    await press('Fold')
    await draw([
      fix({ after_message: 'changed', changes: changes.slice(1), taken_out: [{ what: 'Region name', files: [] }] }),
    ])
    expect(button('1 taken out')).toBeDefined()
  })
  it('back as it was, says that it is the same (D-331)', async () => {
    await draw([fix({ after_message: 'same' })])
    expect(box.querySelector('.cp-fx-seal')?.textContent).toBe('Same as before your message')
    expect(button('Deploy the fix')).toBeDefined()
  })
  it('keeps its row once the machine closes its item, and offers its deploy nowhere before that (D-331)', () => {
    const works = [{ id: 'harness:s', project_id: 'p' }]
    const open = [item()]
    const wrote = fix({ on_message: true })
    expect(withoutDeploy(open, [fix()])).toBe(open)
    expect(withoutDeploy(open, [wrote])[0].actions).toEqual([])
    expect(changingItems(open, [wrote], works)).toEqual([])
    const [row, ...none] = changingItems([], [on()], works)
    expect([row.activity_id, row.project_id, row.waits, row.actions, none]).toEqual(['harness:s', 'p', true, [], []])
    expect(fixOfItem(row, [on()])?.on_message).toBe(true)
    expect(changingItems([], [fix()], works)).toEqual([])
  })
  it('is a row of the panel, which the number of what waits does not count (D-331)', async () => {
    const question = (n: number) =>
      ({
        ...item(),
        id: `q${n}`,
        kind: 'question',
        subject: null,
        title: `Which one ${n}?`,
        actions: [],
      }) as AttentionItem
    const changing = changingItems([], [on()], [])
    const panel = (items: AttentionItem[], total: number) =>
      act(async () =>
        root.render(
          <NeedsYouPanel
            items={items}
            messages={[]}
            known={[]}
            total={total}
            handlers={handlersOf([on()])}
            messageHandlers={{} as never}
            narrow={false}
            now={1_000_000}
            onOpenAttention={() => undefined}
          />,
        ),
      )
    await panel(changing, 0)
    expect(box.querySelector('[role=list]')?.textContent).toContain('Its agent is on your message')
    expect(box.querySelector('.cp-wk-needs-n')).toBeNull()
    // Six questions and the fix, in five rows.
    await panel([...[1, 2, 3, 4, 5, 6].map(question), ...changing], 6)
    expect(box.querySelector('.cp-wk-needs-n')?.textContent).toBe('6')
    expect(box.querySelector('[aria-label="Show 2 more in Attention"]')).not.toBeNull()
  })
})

describe('a message to the agent of a ready fix, before the machine reads it (D-331)', () => {
  let root: Root
  let heard: Map<string, (e: unknown) => void>
  let observed: { function_id: string; filters: Record<string, unknown> }[]
  let now: Fix[]
  const reads = vi.fn()
  const host = {
    iii: {
      browserId: 'b',
      on: (id: string, h: (e: unknown) => void) => {
        heard.set(id, h)
        return () => heard.delete(id)
      },
      observe: (source: (typeof observed)[number]) => {
        observed.push(source)
        return () => undefined
      },
    },
  } as unknown as Host
  function Probe({ fixes }: { fixes: Fix[] }) {
    now = useOnMessage(host, fixes, reads)
    return null
  }
  const say = (fixes: Fix[]) => act(async () => root.render(<Probe fixes={fixes} />))
  const hears = (what: 'said' | 'turn', e: object) =>
    act(async () => [...heard].find(([id]) => id.endsWith(`-${what}`))?.[1]({ session_id: 's', ...e }))
  const isOn = () => now.map((f) => !!f.on_message)
  beforeEach(async () => {
    vi.useFakeTimers()
    heard = new Map()
    observed = []
    reads.mockClear()
    root = createRoot(document.createElement('div'))
    await say([fix()])
  })
  afterEach(async () => {
    await act(async () => root.unmount())
    vi.useRealTimers()
  })

  it('has it on the message at once, and as the machine says from then on', async () => {
    expect(observed.map((o) => o.function_id)).toEqual(['session::on-message-added', 'session::on-status-changed'])
    expect(observed[0].filters).toEqual({ 'input.session_id': { $in: ['s'] }, 'input.message.role': { $in: ['user'] } })
    expect(isOn()).toEqual([false])
    await hears('said', {})
    expect(isOn()).toEqual([true])
    // Read before the machine heard it: still on it.
    await say([fix()])
    expect(isOn()).toEqual([true])
    await say([fix({ state: 'working', on_message: true, commit: null })])
    await say([fix({ after_message: 'same' })])
    expect(isOn()).toEqual([false])
  })
  it('gives the button back once the turn ended with nothing said of the fix, or the end was never heard', async () => {
    for (const ends of [
      () => hears('turn', { status: 'done' }),
      () => act(async () => vi.advanceTimersByTime(60_000)),
    ]) {
      reads.mockClear()
      await hears('said', { origin: { person_text: 'Hi' } })
      await hears('turn', { status: 'working' })
      expect(isOn()).toEqual([true])
      await ends()
      expect(reads).toHaveBeenCalledTimes(1)
      expect(isOn()).toEqual([true])
      await say([fix()])
      expect(isOn()).toEqual([false])
    }
  })
  it('is of what the person writes to a fix that waits: not of a note of a worker, nor of one that went up', async () => {
    await hears('said', { origin: { worker_note: 'iii-cloud' } })
    await hears('said', { session_id: 'another' })
    expect(isOn()).toEqual([false])
    await say([fix({ deployed: 'd42' })])
    expect([heard.size, isOn()]).toEqual([0, [false]])
  })
})
