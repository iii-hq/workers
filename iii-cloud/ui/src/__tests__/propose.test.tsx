// Chat1 of the canvas: the card of iii-cloud::propose (what the agent prepared, written by nobody), and the dialog its
// button opens on the page, which reads the deployment again before the person confirms.
import type { FunctionCallMessage } from '@iii-dev/console-ui'
import { act } from 'react'
import { describe, expect, it } from 'vitest'
import { createCloudRenderer } from '../cards'
import { apiPath } from '../fixtures/base'
import { type Board, boards } from '../fixtures/index'
import { proposeRoute } from '../ProposeCard'
import { routeFromContext } from '../route'
import type { Proposal } from '../types'
import { fakeHost } from './host'
import { btn, cloudAnswers, ctx, el, flush, mount, root, usePage } from './util'

usePage()

const DEV = boards['env-failed'].status.project!.environment!.id
const dep = (id: string, number: number, status: string, over: Partial<Proposal['deployment']> = {}) => ({
  id,
  number,
  sha: `${String(number).padStart(7, '0')}abcdef`,
  message: `Change ${number}`,
  status,
  finished_at: '2026-11-29T10:00:00Z',
  ...over,
})
const live17 = dep('dep-17', 17, 'ready')
const base = { environment_id: DEV, environment: 'dev', project: 'registry', serving: live17, preview: null }
const rollback: Proposal = {
  ...base,
  action: 'rollback',
  deployment: dep('dep-16', 16, 'replaced'),
  preview: {
    returns: ['code', 'worker images', 'config version 5'],
    stays: ['data and secrets', 'group sizes'],
    side_effects: ['Migrations run by #17 are not reverted.'],
    queue: null,
  },
}
const cancel: Proposal = {
  ...base,
  action: 'cancel',
  deployment: dep('dep-18', 18, 'in_progress', { finished_at: null }),
}
const retry: Proposal = { ...base, action: 'retry', deployment: dep('dep-20', 20, 'failed') }

const message = (output: unknown): FunctionCallMessage => ({
  id: 'm1',
  role: 'function-call',
  functionId: 'iii-cloud::propose',
  input: {},
  output,
  createdAt: 0,
})
async function draw(output: unknown) {
  const h = fakeHost(boards['env-failed'].status)
  const r = createCloudRenderer(h.host)
  await act(async () => root.render(r.tryRenderDisplay?.(message(output))))
  return h
}
const wrap = (details: unknown) => ({ content: [{ type: 'text', text: '{}' }], details })
const text = () => el.textContent ?? ''

describe('the card', () => {
  it('claims iii-cloud::propose and shows it in the chat', () => {
    const r = createCloudRenderer(fakeHost(boards['env-failed'].status).host)
    expect(r.isMatch('iii-cloud::propose')).toBe(true)
    expect(r.metadata?.display).toBe(true)
  })

  it('a rollback: the title, the pair, what comes back and stays, and who confirms', async () => {
    await draw(wrap(rollback))
    expect(text()).toContain('iii cloud · registry · dev')
    expect(text()).toContain('Roll back dev to #16')
    expect(text()).toContain('#16 comes back as a new deployment. dev keeps serving #17 until it is live.')
    expect(text()).toContain('Live now#17')
    expect(text()).toContain('Comes back#16')
    expect(text()).toContain('Comes back: code, worker images, config version 5. Stays: data and secrets, group sizes.')
    expect(text()).toContain('Migrations run by #17 are not reverted.')
    expect(text()).toContain("Only you can confirm this. Your agent can't.")
    expect(btn('Open dev')).toBeTruthy()
    expect(btn('Review and roll back')).toBeTruthy()
  })

  it('a cancel and a retry have their own words and buttons, and no preview lines', async () => {
    await draw(wrap(cancel))
    expect(text()).toContain('Cancel #18')
    expect(text()).toContain('iii cloud stops #18 where it is. dev keeps serving #17. Nothing is deleted.')
    expect(text()).toContain('Stops')
    expect(text()).toContain('running')
    expect(btn('Review and cancel')).toBeTruthy()
    expect(text()).not.toContain('Stays:')
    await draw(wrap(retry))
    expect(text()).toContain('Retry #20')
    expect(text()).toContain("iii cloud deploys #20's commit again as a new deployment.")
    expect(text()).toContain('Runs again')
    expect(text()).toContain('failed, builds from the start')
    expect(btn('Review and retry')).toBeTruthy()
  })

  it('nothing live: says so', async () => {
    await draw(wrap({ ...rollback, serving: null }))
    expect(text()).toContain('Nothing is live on dev')
    expect(text()).toContain('Nothing is live yet')
  })

  it('the buttons open the page at the environment, or with the dialog asked for; the card writes nothing', async () => {
    const h = await draw(wrap(rollback))
    await act(async () => void (btn('Open dev') as HTMLElement).click())
    await act(async () => void (btn('Review and roll back') as HTMLElement).click())
    expect(h.open).toHaveBeenNthCalledWith(1, { pageId: 'iii-cloud', context: { at: 'env', env: DEV } })
    expect(h.open).toHaveBeenNthCalledWith(2, {
      pageId: 'iii-cloud',
      context: { at: 'env', env: DEV, propose: { action: 'rollback', deploy: 'dep-16' } },
    })
    expect(h.calls.filter((c) => c.id !== 'iii-cloud::status')).toEqual([])
    expect(proposeRoute(cancel)).toEqual({ at: 'deploy', env: DEV, deploy: 'dep-18', cancel: true })
    expect(proposeRoute(retry)).toEqual({ at: 'env', env: DEV, propose: { action: 'retry', deploy: 'dep-20' } })
  })

  it('a refusal shows its reason, with no confirm button', async () => {
    for (const output of [
      {
        error: {
          code: 'NOT_RUNNING',
          message: '#17 is not running or waiting on dev (it is ready), so there is nothing to cancel.',
        },
      },
      {
        isError: true,
        content: [
          {
            type: 'text',
            text: 'NOT_RUNNING: #17 is not running or waiting on dev (it is ready), so there is nothing to cancel.',
          },
        ],
      },
    ]) {
      await draw(output)
      expect(text()).toContain('#17 is not running or waiting on dev (it is ready), so there is nothing to cancel.')
      expect(text()).not.toContain('NOT_RUNNING')
      expect(btn('Review and cancel')).toBeNull()
    }
  })

  it('while it runs, and for output it does not know, the card stays out', async () => {
    const r = createCloudRenderer(fakeHost(boards['env-failed'].status).host)
    expect(r.tryRenderDisplay?.(message(undefined))).toBeNull()
    expect(r.tryRenderDisplay?.(message(wrap({ nothing: 1 })))).toBeNull()
  })
})

describe('the route of the button', () => {
  it('survives as a page context', () => {
    expect(routeFromContext({ at: 'env', env: 'e', propose: { action: 'retry', deploy: 'd' } })).toEqual({
      at: 'env',
      env: 'e',
      propose: { action: 'retry', deploy: 'd' },
    })
    expect(routeFromContext({ at: 'deploy', env: 'e', deploy: 'd', cancel: true })).toEqual({
      at: 'deploy',
      env: 'e',
      deploy: 'd',
      cancel: true,
    })
    // An action the page has no dialog for is dropped, never guessed.
    expect(routeFromContext({ at: 'env', env: 'e', propose: { action: 'deploy', deploy: 'd' } })).toEqual({
      at: 'env',
      env: 'e',
    })
  })
})

describe('the page the button opens', () => {
  const failed = boards['env-failed']
  const listed = (failed.cloud?.[apiPath('/deployments', DEV)] as { deployments: { id: string }[] }).deployments
  const cloudOf = (id: string, over: object = {}) => ({ ...listed.find((d) => d.id === id), ...over })
  const open = async (id: string, propose: unknown, over: object = {}) => {
    const answers = cloudAnswers({
      ...failed.cloud,
      [apiPath(`/deployments/${id}`, DEV)]: cloudOf(id, over),
      [apiPath(`/deployments/${id}/rollback`, DEV)]: {
        target: { id, number: 16, commit: '6345b96' },
        returns: ['code', 'worker images'],
        stays: ['data and secrets'],
        side_effects: [],
        queue: null,
      },
    })
    const h = await mount(failed.status, ctx({ at: 'env', env: DEV, propose }), answers)
    for (let i = 0; i < 5; i++) await flush()
    return h
  }
  const dialog = () => el.querySelector('[role=dialog]')?.textContent ?? ''
  const writes = (h: { calls: { id: string }[] }) => h.calls.filter((c) => c.id === 'iii-cloud::api::write')

  it('rollback: the page dialog opens on arrival, and nothing is written', async () => {
    const h = await open('dep-16', { action: 'rollback', deploy: 'dep-16' })
    expect(dialog()).toContain('Roll back dev to #16?')
    expect(dialog()).toContain("Only you can confirm this. Your agent can't.")
    expect(writes(h)).toEqual([])
  })

  it('rollback to what dev serves now says the proposal no longer holds', async () => {
    const h = await open('dep-17', { action: 'rollback', deploy: 'dep-17' })
    expect(dialog()).toContain('This rollback is no longer valid: check again.')
    expect(dialog()).toContain('#17 is what dev serves now')
    expect(dialog()).toContain('Nothing was changed.')
    expect(dialog()).not.toContain('Roll back dev to')
    expect(writes(h)).toEqual([])
  })

  it('retry: the page dialog opens for a failed deployment, and says so when it is not failed any more', async () => {
    await open('dep-20', { action: 'retry', deploy: 'dep-20' })
    expect(dialog()).toContain('Retry #20 on dev?')
  })

  it('a refusal drops the "(HTTP n)" and "Fix:" the worker adds for the agent', async () => {
    await draw({
      isError: true,
      content: [
        { type: 'text', text: 'NO_PROJECT: No project is selected. (HTTP 404) Fix: Call iii-cloud::project::use.' },
      ],
    })
    expect(text()).toContain('No project is selected.')
    expect(text()).not.toContain('HTTP')
    expect(text()).not.toContain('Fix:')
  })

  it('retry of a deployment that is not failed any more is refused in words', async () => {
    const h = await open('dep-20', { action: 'retry', deploy: 'dep-20' }, { status: 'ready' })
    expect(dialog()).toContain('This retry is no longer valid: check again.')
    expect(dialog()).toContain('#20 is not failed or canceled any more (it is ready)')
    expect(writes(h)).toEqual([])
  })

  it('cancel: the deployment screen opens the cancel dialog; one that already ended says so', async () => {
    const d: Board = boards['deploy-follow-running']
    const env = d.status.project!.environment!.id
    const answers = cloudAnswers(d.cloud ?? {})
    await mount(d.status, ctx({ at: 'deploy', env, deploy: 'dep-6', cancel: true }), answers)
    for (let i = 0; i < 3; i++) await flush()
    expect(text()).toContain('Cancel deployment #6?')
    await act(async () => root.render(null))
    await mount(d.status, ctx({ at: 'deploy', env, deploy: 'dep-5', cancel: true }, 2), answers)
    for (let i = 0; i < 3; i++) await flush()
    expect(text()).toContain('#5 is not running any more, so there is nothing to cancel')
  })
})
