import { act } from 'react'
import { describe, expect, it, vi } from 'vitest'
import { boards } from '../fixtures'
import { Starter } from '../Starter'
import { fakeHost } from './host'
import { btn, click, flush, root, text, usePage } from './util'

usePage()

describe('first project starter', () => {
  it('prepares the real example, opens its file and hands the upload to review', async () => {
    const prepared = {
      upload_id: 'upload-1',
      path: '/tmp/starters/hello-api',
      route: '/hello',
      status: 200,
      message: 'Hello from iii Cloud!',
    }
    const h = fakeHost(boards['env-failed'].status, { 'iii-cloud::starter::prepare': prepared })
    const review = vi.fn()
    await act(async () =>
      root.render(
        <Starter
          host={h.host}
          userId="user-1"
          teamId="team-1"
          projectId="project-1"
          environmentId="environment-1"
          onReview={review}
        />,
      ),
    )

    await click(btn('Create and test hello-api'))
    await flush()

    expect(h.calls.at(-1)).toEqual({
      id: 'iii-cloud::starter::prepare',
      payload: {
        user_id: 'user-1',
        team_id: 'team-1',
        project_id: 'project-1',
        environment_id: 'environment-1',
        message: 'Hello from iii Cloud!',
      },
    })
    expect(text()).toContain('200 from /hello')
    expect(text()).toContain('The local API returned “Hello from iii Cloud!”.')

    await click(btn('Open files in IDE'))
    expect(h.open).toHaveBeenCalledWith({
      pageId: 'ide',
      context: { type: 'file', path: '/tmp/starters/hello-api/workers/api/index.mjs' },
    })
    await click(btn('Review deployment in iii Cloud'))
    expect(review).toHaveBeenCalledWith('upload-1')
  })
})
