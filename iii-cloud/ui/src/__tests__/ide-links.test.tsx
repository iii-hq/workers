// Where the page names a file, a folder with changes or a commit, the IDE opens on it (the ide worker's page, through
// `panels.open`); a console without `panels.open` shows no such action.
import { act } from 'react'
import { describe, expect, it } from 'vitest'
import { CloudPage } from '../CloudPage'
import { boards } from '../fixtures'
import { fakeHost } from './host'
import { board, btn, click, cloudAnswers, ctx, el, flush, root, usePage } from './util'

usePage()

const IDE = (label: string) => el.querySelector(`button[aria-label="${label}"]`)
const ideCalls = (open: { mock: { calls: unknown[][] } }) =>
  open.mock.calls.map((c) => c[0] as { pageId: string; context: unknown }).filter((r) => r.pageId === 'ide')

describe('Open in IDE', () => {
  it('the uncommitted changes of the folder open source control on the checkout', async () => {
    const h = await board('deploy-what')
    await click(btn('Change'))
    await click(IDE('Open the uncommitted changes in the IDE'))
    expect(ideCalls(h.open)).toEqual([
      { pageId: 'ide', context: { type: 'source-control', cwd: '/home/you/workspaces/registry' } },
    ])
  })

  it("a problem's file and line open that file in the check's folder, line included", async () => {
    const h = await board('deploy-open-problem')
    await click(IDE('Open api/worker-compose-prod.yaml in the IDE'))
    expect(ideCalls(h.open)).toEqual([
      {
        pageId: 'ide',
        context: { type: 'file', path: '~/workspaces/registry-iii-cloud/api/worker-compose-prod.yaml', line: 41 },
      },
    ])
  })

  it("the check's commit opens that commit in the check's folder", async () => {
    const h = await board('deploy-open-problem')
    const sha = boards['deploy-open-problem'].status.check?.commit as string
    await click(IDE(`Open commit ${sha.slice(0, 7)} in the IDE`))
    expect(ideCalls(h.open)).toEqual([
      { pageId: 'ide', context: { type: 'commit', cwd: '~/workspaces/registry-iii-cloud', sha } },
    ])
  })

  it('the compose file of the facts opens the file, and the host without panels.open shows no IDE action', async () => {
    const h = await board('deploy-open-problem')
    await click(IDE('Open the compose file in the IDE'))
    expect(ideCalls(h.open)).toEqual([
      {
        pageId: 'ide',
        context: { type: 'file', path: '~/workspaces/registry-iii-cloud/api/worker-compose-prod.yaml' },
      },
    ])
    const b = boards['deploy-open-problem']
    const bare = fakeHost(b.status, cloudAnswers(b.cloud ?? {}))
    ;(bare.host as unknown as { panels: undefined }).panels = undefined
    await act(async () =>
      root.render(
        <CloudPage host={bare.host} panelSide="right" tabId="t2" onRequestClose={() => {}} {...ctx(b.context)} />,
      ),
    )
    await flush()
    expect(el.textContent).toContain('What it checked')
    expect(el.textContent).not.toContain('Open in IDE')
  })
})
