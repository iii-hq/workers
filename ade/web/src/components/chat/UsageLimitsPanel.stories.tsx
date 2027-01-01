import type { Meta, StoryObj } from '@storybook/react-vite'
import { fn } from 'storybook/test'
import { parseFamilies } from '@/lib/account-limits'
import { UsageLimitsPanel } from './UsageLimitsPanel'

const HOUR = 3_600_000
const now = Date.now()
const usage = (five: number, week: number, age = 0) => ({
  as_of_ms: now - age,
  windows: [
    { kind: 'five_hour', used_percent: five, resets_at_ms: now + 2 * HOUR },
    { kind: 'week', used_percent: week, resets_at_ms: now + 60 * HOUR },
  ],
})
const family = (name: string, accounts: object[]) => {
  const [parsed] = parseFamilies({
    harnesses: [{ id: 'made-up', name, default: 'work', accounts }],
  })
  return { family: parsed, reading: false, failed: null }
}
const work = { id: 'work', name: 'Work', plan: 'Pro', usage: usage(83, 41) }

const meta: Meta<typeof UsageLimitsPanel> = {
  title: 'Chat/UsageLimitsPanel',
  component: UsageLimitsPanel,
  args: { current: null, onClose: fn(), limits: family('Codex', [work]) },
  decorators: [
    (Story) => (
      <div className="mx-auto max-w-3xl p-4">
        <Story />
      </div>
    ),
  ],
}
export default meta

type Story = StoryObj<typeof UsageLimitsPanel>

export const OneAccount: Story = {}

/** This chat's account at its limit, one with room, one nobody has read. */
export const SeveralAccounts: Story = {
  args: {
    limits: family('Claude Code', [
      { ...work, usage: usage(100, 64) },
      {
        id: 'personal',
        name: 'Personal',
        plan: 'Max',
        usage: usage(12, 30, 3 * HOUR),
      },
      { id: 'new', name: 'New one', usage: null },
      { id: 'out', name: 'Signed out', state: 'signed_out', usage: null },
    ]),
  },
}

/** Its reset has come since the last reading, and the new one didn't. */
export const NotReadJustNow: Story = {
  args: {
    limits: {
      ...family('Codex', [
        {
          ...work,
          usage: {
            as_of_ms: now - 9 * HOUR,
            windows: [
              { kind: 'five_hour', used_percent: 83, resets_at_ms: now - HOUR },
              {
                kind: 'week',
                model: 'A model with a long name',
                used_percent: 41,
                resets_at_ms: now + 60 * HOUR,
              },
            ],
          },
        },
      ]),
      failed: new Map([['work', Date.now()]]),
    },
  },
}
