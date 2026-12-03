// Next5: a failed deployment that starts from iii cloud's diagnosis; a missing variable is the person's alone to set.
import { describe, expect, it } from 'vitest'
import { apiPath } from '../fixtures/base'
import { DEV } from '../fixtures/deploys'
import { diagnosis as view } from '../fixtures/diagnosis'
import { diagnosed, missingVariable } from '../model'
import { board, btn, byText, click, el, flush, text, usePage } from './util'

usePage()

const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}

describe('a failed deployment with a diagnosis (Next5)', () => {
  it('says the cause with Failed, what it was, where it stopped as lines with the log, the evidence chain and what to do', async () => {
    await board('next-diagnosis')
    await settle()
    expect(el.querySelector('h2.iii-cloud-h')?.textContent).toBe(
      "search stops at start: it needs REDIS_URL, and dev doesn't have it",
    )
    expect(el.querySelector('.iii-cloud-rec-title')?.textContent).toContain('Failed')
    const t = text()
    expect(t).toContain('dev still serves #7. Nothing changed for your users.')
    expect(t).toMatch(/#8 · 5d0e3aa · started .*16:10 · a push to GitHub by bruno · deployed without a check/)
    // Where it stopped: the same lines as a plain failure, the failed one open with its log.
    const lines = [...el.querySelectorAll('.iii-cloud-cs-cline')].map((l) => l.textContent)
    expect(lines).toEqual([
      'Plan3 s',
      'Build2 min 1 s',
      'Database and secrets5 s',
      'Workers10 of 11 upfailed · 1 min 5 s',
      "AddressDidn't runnot run",
    ])
    expect(el.querySelector('pre.iii-cloud-log')?.textContent).toContain('REDIS_URL is not set')
    expect(t).toContain('Likely cause')
    expect(t).toContain('Not confirmed')
    expect(t).toContain("iii cloud's guess from the log and your code")
    const steps = [...el.querySelectorAll('.iii-cloud-diag-step')].map((s) => s.textContent)
    expect(steps[0]).toBe('In the log, 16:12:31search  Error: REDIS_URL is not set')
    expect(steps[1]).toContain('In 5d0e3aa, src/search/cache.ts')
    expect(steps[1]).toContain('7import { createClient }')
    expect(steps[1]).toContain('9await cache.connect()')
    expect(steps[2]).toBe("In dev's variables14 names, none of them REDIS_URLSee them")
    expect(t).toContain('What to do')
    // The variable is the person's alone: the agent is not offered for it.
    expect(t).not.toContain('Your agent can do this')
    expect(t).toContain('Set REDIS_URL in dev, then deploy #8 again.')
    expect(t).toContain('Only you set variables. Your agent never sets or reads their values.')
    expect(byText('a', 'Full log in iii cloud')).not.toBeUndefined()
  })

  it('a missing variable has no agent action, and "Set REDIS_URL in dev" opens the variables', async () => {
    const h = await board('next-diagnosis')
    await settle()
    expect(btn('Ask your agent to fix it')).toBeNull()
    expect(btn('Deploy again')).toBeNull()
    expect(btn("Open your agent's chat")).toBeNull()
    await click(btn('Set REDIS_URL in dev'))
    await settle()
    expect(h.calls.some((c) => c.id === 'iii-cloud::handoff')).toBe(false)
    expect(el.querySelector('.iii-cloud-ovtitle')?.textContent).toBe('Secrets & variables')
  })

  it('another diagnosed cause keeps "Ask your agent to fix it", with the diagnosis as what to do', async () => {
    const other = structuredClone(view)
    const r = other.diagnosis?.diagnosis.result
    if (r?.kind === 'likely_cause') {
      r.cause.text = 'search runs out of memory while it indexes.'
      r.next_step = 'Give search more memory.'
    }
    await board('next-diagnosis', {}, { ...answerOf(other) })
    await settle()
    expect(el.querySelector('h2.iii-cloud-h')?.textContent).toBe('The workers did not become ready')
    expect(btn('Ask your agent to fix it')).not.toBeNull()
    expect(btn('Set REDIS_URL in dev')).toBeNull()
    expect(text()).toContain('Give search more memory.')
    expect(text()).toContain('Your agent can do this: use Ask your agent to fix it.')
  })

  it("without a diagnosis it is today's record", async () => {
    await board('next-diagnosis', {}, answerOf({ diagnosis: null, correction: null }))
    await settle()
    expect(btn('Ask your agent to fix it')).not.toBeNull()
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

describe('the failed step where the agent fix is offered', () => {
  it('drops the "fix and push" sentence for the place of the cause, and keeps other hints', async () => {
    const { agentHint } = await import('../FailureCard')
    const hand =
      'Fix the build in your repository and push; the build log of this deployment (Logs, source Build) shows why.'
    expect(agentHint(hand, ['error: x'])).toBe('The cause is in the lines below.')
    expect(agentHint(hand, [])).toBeNull()
    expect(agentHint('The base image timed out. Fix it and push.', [])).toBe('The base image timed out.')
    // Kept words, then where the cause is: iii cloud's "Building api failed. Fix the build … and push; …".
    expect(
      agentHint('Building api failed. Fix the build in your repository and push; the log shows why.', ['error: x']),
    ).toBe('Building api failed. The cause is in the lines below.')
    expect(agentHint('The base image timed out.', [])).toBe('The base image timed out.')
  })
})

describe('a diagnosis that is still being read, or could not be', () => {
  it("draws a skeleton in the card's place while it loads, and a retry when it fails", async () => {
    await board('next-diagnosis', {}, { 'iii-cloud::api': () => new Promise(() => undefined) })
    await settle()
    expect(el.querySelector('[role=region][aria-label="Likely cause"] .iii-cloud-skeleton')).toBeTruthy()
  })

  it('says it could not be read, with Try again', async () => {
    const answer = cloudAnswers({ [apiPath('/variables', DEV.id)]: { variables: [] } })['iii-cloud::api']
    let fails = true
    const h = await board(
      'next-diagnosis',
      {},
      {
        'iii-cloud::api': (p: Record<string, unknown>) => {
          if (fails && String(p.path).includes('/diagnoses'))
            throw Object.assign(new Error('x'), { code: 'CLOUD_ERROR' })
          return answer(p)
        },
      },
    )
    await settle()
    expect(text()).toContain('iii cloud had a problem')
    fails = false
    await click(btn('Try again'))
    await settle()
    expect(h.calls.filter((c) => String(c.payload?.path).includes('/diagnoses')).length).toBeGreaterThan(1)
  })
})
