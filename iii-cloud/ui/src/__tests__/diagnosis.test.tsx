// Next5: a failed deployment that starts from iii cloud's diagnosis; a missing variable is the person's alone to set.
import { describe, expect, it, vi } from 'vitest'
import { apiPath } from '../fixtures/base'
import { DEV } from '../fixtures/deploys'
import { diagnosis as view } from '../fixtures/diagnosis'
import { diagnosed, missingVariable } from '../model'
import { board, btn, byText, click, el, flush, text, usePage } from './util'

vi.mock('@iii-dev/console-ui', async () => await import('./console-ui-mock'))
vi.mock('@iii-dev/console-ui/hooks', async () => await import('./hooks-mock'))

usePage()

const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}

describe('a failed deployment with a diagnosis (Next5)', () => {
  it('says the cause, where it stopped to scale, the evidence chain and what to do', async () => {
    await board('next-diagnosis')
    await settle()
    expect(el.querySelector('h2.iii-cloud-h')?.textContent).toBe(
      "search stops at start: it needs REDIS_URL, and dev doesn't have it",
    )
    const t = text()
    expect(t).toContain('dev still serves #7. Nothing changed for your users.')
    expect(t).toContain('A push by bruno at 16:10, not checked')
    // The bar: five parts to one scale, the failed one alert.
    const parts = [...el.querySelectorAll('.iii-cloud-sbar-part')]
    expect(parts.map((p) => (p as HTMLElement).style.width)).toEqual(['1.36%', '55%', '2.27%', '29.55%', '5.45%'])
    expect(parts[3].getAttribute('data-state')).toBe('failed')
    const legend = [...el.querySelectorAll('.iii-cloud-diag-stage')].map((s) => s.textContent)
    expect(legend).toEqual([
      'Plan3 s',
      'Build2 min 1 s',
      'Database and secrets5 s',
      'Workersstopped after 1 min 5 s · 10 of 11 up',
      'Address and certificatenot run',
    ])
    expect(t).toContain('Likely cause')
    expect(t).toContain("iii cloud's diagnosis, not tried yet")
    const steps = [...el.querySelectorAll('.iii-cloud-diag-step')].map((s) => s.textContent)
    expect(steps[0]).toBe('In the log, 16:12:31search  Error: REDIS_URL is not set')
    expect(steps[1]).toContain('In 5d0e3aa, src/search/cache.ts')
    expect(steps[1]).toContain('7import { createClient }')
    expect(steps[1]).toContain('9await cache.connect()')
    expect(steps[2]).toBe("In dev's variables14 names, none of them REDIS_URLSee them")
    expect(t).toContain('What to do')
    expect(t).toContain('Set REDIS_URL in dev, then deploy #8 again.')
    expect(t).toContain('Only you set variables. Your agent never sets or reads their values.')
    expect(byText('a', 'Full log in iii cloud')).not.toBeUndefined()
  })

  it('a missing variable has no agent action, and "Set REDIS_URL in dev" opens the variables', async () => {
    const h = await board('next-diagnosis')
    await settle()
    expect(btn('Fix with your agent')).toBeNull()
    expect(btn('Deploy again')).toBeNull()
    expect(btn("Open your agent's chat")).toBeNull()
    await click(btn('Set REDIS_URL in dev'))
    await settle()
    expect(h.calls.some((c) => c.id === 'iii-cloud::handoff')).toBe(false)
    expect(el.querySelector('[role=toolbar]')?.textContent).toContain('Secrets and variables')
  })

  it('another diagnosed cause keeps "Fix with your agent", with the diagnosis as what to do', async () => {
    const other = structuredClone(view)
    const r = other.diagnosis?.diagnosis.result
    if (r?.kind === 'likely_cause') {
      r.cause.text = 'search runs out of memory while it indexes.'
      r.next_step = 'Give search more memory.'
    }
    await board('next-diagnosis', {}, { ...answerOf(other) })
    await settle()
    expect(el.querySelector('h2.iii-cloud-h')?.textContent).toBe('The workers did not become ready')
    expect(btn('Fix with your agent')).not.toBeNull()
    expect(btn('Set REDIS_URL in dev')).toBeNull()
    expect(text()).toContain('Give search more memory.')
  })

  it("without a diagnosis it is today's record", async () => {
    await board('next-diagnosis', {}, answerOf({ diagnosis: null, correction: null }))
    await settle()
    expect(btn('Fix with your agent')).not.toBeNull()
    expect(text()).not.toContain('Likely cause')
    expect(text()).toContain('Where it stopped')
  })

  it('missingVariable: named by the cause, said not set by the log, absent from the names', () => {
    const d = diagnosed(view)
    if (!d) throw new Error('fixture has a diagnosis')
    expect(missingVariable(d, ['LOG_LEVEL'])).toBe('REDIS_URL')
    expect(missingVariable(d, ['REDIS_URL'])).toBeNull()
    expect(diagnosed({ diagnosis: null })).toBeNull()
  })
})

import { cloudAnswers } from './util'

function answerOf(v: unknown) {
  return cloudAnswers({
    [apiPath('/deployments/dep-8/diagnoses', DEV.id)]: v,
    [apiPath('/variables', DEV.id)]: { variables: [{ name: 'LOG_LEVEL' }] },
  })
}
