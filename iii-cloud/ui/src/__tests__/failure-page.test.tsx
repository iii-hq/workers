// Next5: a failed deployment's page, from what iii cloud answers of it.
import { describe, expect, it } from 'vitest'
import { board, btn, byText, el, flush, text, usePage } from './util'

usePage()

const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}

describe('a failed deployment (Next5)', () => {
  it('says the cause with Failed, what it was, and where it stopped as lines with the log', async () => {
    await board('next-failed')
    await settle()
    expect(el.querySelector('.iii-cloud-cs-verdict > span')?.textContent).toBe('The workers did not become ready')
    expect(el.querySelector('.cl-pagehead')?.textContent).toContain('Failed')
    const t = text()
    expect(t).toContain('dev still serves #7. Nothing changed for your users.')
    expect(t).toMatch(/5d0e3aa · started .*16:10 · a push to GitHub by bruno · deployed without a check/)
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
    expect(btn('Fix with your agent')).not.toBeNull()
    expect(byText('a', 'Full log in iii cloud')).not.toBeUndefined()
  })

  it('asks iii cloud only for what it answers, and warns of nothing when nothing is missing (D-101)', async () => {
    const h = await board('next-failed')
    await settle()
    // iii cloud took this route away: it answers 404 to whoever still asks.
    expect(h.calls.filter((c) => String(c.payload?.path).includes('/diagnoses'))).toEqual([])
    expect(text()).not.toContain("iii cloud can't find that")
    expect(btn('Try again')).toBeNull()
  })
})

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
