// @vitest-environment jsdom
import { act, type ButtonHTMLAttributes, type ComponentProps, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

vi.mock('@iii-dev/console-ui', () => {
  const none = () => null
  const box = ({ children }: { children?: ReactNode }) => <div>{children}</div>
  const button = ({
    variant: _v,
    size: _s,
    ...p
  }: ButtonHTMLAttributes<HTMLButtonElement> & { variant?: string; size?: string }) => <button {...p} />
  return {
    Button: button,
    IconButton: button,
    DropdownMenuItem: button,
    Switch: none,
    Chip: box,
    Popover: box,
    PopoverContent: box,
    PopoverTrigger: box,
    Skeleton: none,
    StatusDot: none,
    Toolbar: box,
  }
})
vi.mock('@iii-dev/console-ui/format', () => ({
  errorCode: () => 'failed',
  errorMessage: String,
  formatBytes: String,
  formatRelative: String,
  formatDuration: String,
}))
vi.mock('@iii-dev/native-ui-web/parts', () => ({ Meter: () => null }))

import { heavyChip } from './heavy'
import { stripView } from './model'
import { dailyHref } from './rules'
import { MachineStrip } from './strip'
import type { Heavy } from './types'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

let root: Root
let box: HTMLElement
beforeEach(() => {
  box = document.body.appendChild(document.createElement('div'))
  root = createRoot(box)
})
afterEach(() => {
  act(() => root.unmount())
  box.remove()
})

const none = () => undefined
const draw = (props: Partial<ComponentProps<typeof MachineStrip>>) =>
  act(() =>
    root.render(
      <MachineStrip
        view={stripView(null, [])}
        perCore={null}
        heavy={null}
        line={null}
        stopping={null}
        stopped={null}
        sorted={false}
        loading={false}
        phone={false}
        old={false}
        onSort={none}
        onShow={none}
        onStop={none}
        onOpenHistory={none}
        spent={[]}
        limit={{ usd: null, href: '' }}
        onOpen={none}
        {...props}
      />,
    ),
  )
const button = (name: string) => [...document.querySelectorAll('button')].find((b) => b.textContent === name)

it("another user's program has Details and no Stop; the person's own keeps Stop (D-336)", () => {
  const sh: Heavy = {
    activity_id: 'sh',
    name: 'sh',
    kind: 'process.outside',
    project_id: null,
    why: 'cpu',
    cpu_percent: 100,
    rss_bytes: 1,
    user: 'ana',
    capabilities: [],
  }
  const onOpen = vi.fn()
  const onStop = vi.fn()
  draw({ heavy: heavyChip([sh]), onOpen, onStop })
  expect(box.querySelector('.cp-hot')?.textContent).toBe('sh· ana ·1 coreDetails')
  act(() => button('Details')?.click())
  expect(onOpen).toHaveBeenCalledWith('sh')
  draw({ heavy: heavyChip([{ ...sh, capabilities: ['stop'] }]), onOpen, onStop })
  expect(box.querySelector('.cp-hot')?.textContent).toBe('sh1 coreStop')
  act(() => button('Stop')?.click())
  expect(onStop).toHaveBeenCalledOnce()
})

it('the list of what spent today ends in the way to its limit (D-334)', () => {
  const view = { ...stripView(null, []), cost: '$5.00' }
  const spent = [{ id: 'pa', name: 'Loja', amount: '$5.00', rows: [], rest: null }]
  const last = () => [...box.querySelectorAll('a')].map((a) => [a.textContent, a.getAttribute('href')])
  const href = dailyHref('my machine-control-plane')
  draw({ view, spent, limit: { usd: null, href } })
  expect(last()).toEqual([
    ['Set a limit', '#/configuration/workers/my%20machine-control-plane/budgets/machine/daily_cost_usd'],
  ])
  draw({ view, spent, limit: { usd: 20, href } })
  expect(last()).toEqual([['Change the limit$20.00 a day', href]])
})
