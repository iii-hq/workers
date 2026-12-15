// Gaps the first review wave left: the settings form's wait and failure, the config import's Retry, and a
// production rollback going through the typed confirm.
import type { ConfigFormProps } from '@iii-dev/console-ui'
import { act } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { createConfigForm } from '../ConfigForm'
import { ConfigImportDialog } from '../ConfigImport'
import { boards } from '../fixtures'
import { apiPath, base } from '../fixtures/base'
import { configPreview } from '../fixtures/check'
import { fakeHost } from './host'
import { click, cloudAnswers, ctx, el, flush, mount, root, text, type, usePage } from './util'

usePage()

const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}

describe('the settings form', () => {
  const props = { value: {}, onChange: vi.fn(), errors: new Map() } as unknown as ConfigFormProps
  it('says "Checking…" while the sign-in is read, and plain words when it cannot be', async () => {
    const waiting = fakeHost(() => new Promise(() => undefined) as never)
    const Form = createConfigForm(waiting.host)
    await act(async () => root.render(<Form {...props} />))
    expect(text()).toContain('Checking…')
    const broken = fakeHost(base)
    broken.host.iii.call = vi.fn(async () => {
      throw new Error('fatal: x')
    }) as never
    const Broken = createConfigForm(broken.host)
    await act(async () => root.render(<Broken {...props} />))
    await settle()
    expect(text()).toContain("Couldn't read whether you're signed in")
    expect(text()).not.toContain('fatal:')
  })
  // DJ-08, DJ-16, DJ-17
  it("shows this worker's version beside the iii binary, the gh field, and the restart note", async () => {
    const Form = createConfigForm(fakeHost(base).host)
    await act(async () => root.render(<Form {...props} />))
    await settle()
    expect(text()).toContain(`this worker ${base.worker.version}`)
    expect(text()).toContain('GitHub CLI')
    expect(text()).toContain('takes effect after a restart, with empty records: move the folder first')
  })
})

describe('the config import', () => {
  it('Retry reads the preview again after the first read failed', async () => {
    let calls = 0
    const h = fakeHost(base, {
      'iii-cloud::config::import': () => {
        if (++calls === 1) throw Object.assign(new Error('boom'), { code: 'CLOUD_ERROR' })
        return configPreview
      },
    })
    await act(async () =>
      root.render(
        <ConfigImportDialog
          host={h.host}
          status={base}
          envId={configPreview.environment_id}
          env="dev"
          dir="api/config"
          onClose={() => undefined}
          onApplied={() => undefined}
        />,
      ),
    )
    await settle()
    expect(document.body.textContent).toContain('iii cloud had a problem')
    await click([...document.body.querySelectorAll('button')].find((b) => b.textContent === 'Try again'))
    await settle()
    expect(calls).toBe(2)
    expect(document.body.textContent).not.toContain('iii cloud had a problem')
    expect(document.body.textContent).toContain('cron')
  })
})

const DEV = boards['env-failed'].status.project!.environment!.id

describe('a production rollback', () => {
  it('goes through the typed confirm: nothing is written until the name is typed', async () => {
    const failed = boards['env-failed']
    const prod = (e: { id: string }) => (e.id === DEV ? { ...e, production: true } : e)
    const p = failed.status.project!
    const status = {
      ...failed.status,
      project: { ...p, environment: prod(p.environment!), environments: p.environments.map(prod) },
    } as typeof failed.status
    const answers = cloudAnswers({
      ...failed.cloud,
      [apiPath('/deployments/dep-16', DEV)]: (
        failed.cloud?.[apiPath('/deployments', DEV)] as { deployments: { id: string }[] }
      ).deployments.find((d) => d.id === 'dep-16'),
      [apiPath('/deployments/dep-16/rollback', DEV)]: {
        target: { id: 'dep-16', number: 16, commit: '6345b96' },
        returns: ['code'],
        stays: ['data and secrets'],
        side_effects: [],
        queue: null,
      },
    })
    const h = await mount(
      status,
      ctx({ at: 'env', env: DEV, propose: { action: 'rollback', deploy: 'dep-16' } }),
      answers,
    )
    await settle()
    const writes = () => h.calls.filter((c) => c.id === 'iii-cloud::api::write')
    await click([...el.querySelectorAll('button')].find((b) => b.textContent === 'Roll back to #16'))
    expect(writes()).toEqual([])
    const input = [...el.querySelectorAll('[role=dialog] input')].at(-1) ?? null
    expect(input).toBeTruthy()
    await type(input, 'dev')
    const buttons = [...el.querySelectorAll('[role=dialog] button')].filter((b) => b.textContent === 'Roll back to #16')
    await click(buttons.at(-1))
    await settle()
    expect(writes().length).toBe(1)
  })
})
