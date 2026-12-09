// Fix round 2, F2: a refused production retry keeps the typed-name dialog open with the name and the refusal (GP-10).
import { describe, expect, it } from 'vitest'
import { boards } from '../fixtures/index'
import type { Status } from '../types'
import { btn, click, cloudAnswers, ctx, el, flush, mount, type, usePage } from './util'

usePage()

const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}
const dialogs = () => [...el.querySelectorAll('[role=dialog]')]
const inLast = (t: string) => [...(dialogs().at(-1)?.querySelectorAll('button') ?? [])].find((b) => b.textContent === t)

describe('GP-10: a refused production retry', () => {
  it('stays open with the typed name and the refusal', async () => {
    const b = boards['env-failed']
    const s = b.status as Status
    const prod = {
      ...s,
      project: {
        ...s.project!,
        environments: s.project!.environments.map((e) => ({ ...e, production: true })),
      },
    } as Status
    await mount(prod, b.context ? ctx(b.context) : {}, {
      ...cloudAnswers(b.cloud ?? {}),
      'iii-cloud::api::write': () => ({
        status: 403,
        body: { code: 'FORBIDDEN', message: 'Your role cannot deploy.' },
      }),
    })
    await settle()
    await click(btn('Retry #20'))
    await settle()
    await click(inLast('Retry as a new deployment'))
    await settle()
    // The typed-name dialog is now the last one.
    expect(dialogs().length).toBeGreaterThan(1)
    const input = dialogs().at(-1)?.querySelector('input[aria-label^="Type "]')
    expect(input).toBeTruthy()
    await type(input ?? null, 'dev')
    await click(inLast('Retry as a new deployment'))
    await settle()
    const last = dialogs().at(-1)
    expect(last?.textContent).toContain('Type dev to confirm')
    expect(last?.textContent).toContain('Your role cannot deploy.')
    expect((last?.querySelector('input[aria-label^="Type "]') as HTMLInputElement).value).toBe('dev')
  })
})
