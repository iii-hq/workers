// @vitest-environment jsdom
import { act, useRef } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { FOLLOWED_AT_MOST } from '@/hooks/use-checks'
import { resetKnownChecksForTests } from '@/lib/known-checks'
import type { LinkedItem, LinkedItemCategory } from '@/lib/linked-items'
import { FollowLinkedChecks } from './FollowLinkedChecks'

const call = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => ({ call }) }))

const pull = (key: number, category: LinkedItemCategory): LinkedItem => ({
  id: `pull_request:github.com/acme/shop#${key}`,
  kind: 'pull_request',
  provider: 'github',
  host: 'github.com',
  scope: 'acme/shop',
  key: String(key),
  label: `#${key}`,
  url: `https://github.com/acme/shop/pull/${key}`,
  state: { category },
})

function Chat({ linked, github }: { linked: LinkedItem[]; github: boolean }) {
  const ref = useRef<HTMLDivElement>(null)
  return (
    <div ref={ref}>
      <FollowLinkedChecks
        linked={linked}
        status="idle"
        chatRef={ref}
        githubAvailable={github}
        shellAvailable={false}
        workingDir={null}
      />
    </div>
  )
}

let root: Root
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  call.mockReset().mockResolvedValue({ exit_code: 0, stdout: '[]', stderr: '' })
  const box = document.createElement('div')
  document.body.append(box)
  root = createRoot(box)
})
afterEach(async () => {
  await act(() => root.unmount())
  document.body.replaceChildren()
  resetKnownChecksForTests()
  vi.unstubAllGlobals()
})

/** The numbers of the pull requests that were asked for, in any order. */
const asked = () =>
  call.mock.calls
    .map((args) => Number(/\b(\d{3})\b/.exec(JSON.stringify(args))?.[1]))
    .sort()

it('reads the newest open pull requests of the chat, no finished one', async () => {
  const open = Array.from({ length: FOLLOWED_AT_MOST + 1 }, (_, at) =>
    pull(101 + at, at % 2 ? 'draft' : 'open'),
  )
  const linked = [...open, pull(201, 'merged'), pull(202, 'closed')]
  await act(async () => root.render(<Chat linked={linked} github />))
  expect(asked()).toEqual([102, 103, 104, 105, 106])
})

it('asks nobody while GitHub is out of reach', async () => {
  await act(async () =>
    root.render(<Chat linked={[pull(101, 'open')]} github={false} />),
  )
  expect(call).not.toHaveBeenCalled()
})
