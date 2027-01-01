import type { Meta, StoryObj } from '@storybook/react-vite'
import { useEffect, useState } from 'react'
import { type RowActivity, rowActivityLabel } from '@/lib/chat-row-activity'
import { DotMatrix, PATTERNS } from './DotMatrix'

const ORDER: RowActivity[] = [
  'thinking',
  'functions',
  'preparing',
  'compacting',
  'stopping',
  'pending',
  'approval',
  'question',
  'action',
  'observer',
  'limit-wait',
  'limited',
  'error',
  'finished',
  'stopped',
  'inactive',
  'idle',
]

const meta = {
  title: 'UI/DotMatrix',
  parameters: { layout: 'padded' },
} satisfies Meta

export default meta
type Story = StoryObj

/** Every state of a chat: the glyph at size, then at 4× to read the dots. */
export const AllStates: Story = {
  render: () => (
    <div className="grid grid-cols-[auto_auto_1fr_auto] items-center gap-x-6 gap-y-3 font-inter text-sm text-ink">
      {ORDER.map((activity) => (
        <div key={activity} className="contents" data-state={activity}>
          <DotMatrix activity={activity} />
          <span className="inline-flex size-16 items-center justify-center">
            <DotMatrix activity={activity} className="scale-[4]" />
          </span>
          <span>
            {rowActivityLabel(activity, {
              statusReason: activity === 'error' ? 'model unavailable' : '',
              waitingOn: { observers: 1, labels: [] },
            })}
          </span>
          <span className="font-mono text-xs text-ink-faint">
            {PATTERNS[activity].tone} · {PATTERNS[activity].mode}
          </span>
        </div>
      ))}
    </div>
  ),
}

const GROUPS: {
  name: string
  hint: string
  tone: string
  states: { activity: RowActivity; name: string; when: string }[]
}[] = [
  {
    name: 'Working',
    hint: 'The agent is busy',
    tone: 'oklch(0.72 0.15 248)',
    states: [
      {
        activity: 'thinking',
        name: 'Thinking',
        when: 'The model is thinking or writing',
      },
      {
        activity: 'functions',
        name: 'Running functions',
        when: 'The turn’s function calls are running',
      },
      {
        activity: 'preparing',
        name: 'Preparing',
        when: 'Building context for the next step',
      },
      {
        activity: 'compacting',
        name: 'Compacting',
        when: 'Shrinking a long context window',
      },
      {
        activity: 'stopping',
        name: 'Stopping',
        when: 'You pressed stop; winding down',
      },
    ],
  },
  {
    name: 'Needs you',
    hint: 'Paused until you do something',
    tone: 'var(--warning)',
    states: [
      {
        activity: 'approval',
        name: 'Needs your approval',
        when: 'The agent may not go on without your yes',
      },
      {
        activity: 'question',
        name: 'Waiting for you',
        when: 'The agent asked you a question',
      },
    ],
  },
  {
    name: 'Waiting',
    hint: 'Paused until something happens',
    tone: 'var(--color-ink-faint)',
    states: [
      {
        activity: 'observer',
        name: 'Waiting on an observer',
        when: 'Done for now; an observer will notify it',
      },
      {
        activity: 'pending',
        name: 'Waiting on calls',
        when: 'Paused until its function calls return',
      },
      {
        activity: 'limit-wait',
        name: 'Waiting for its limit',
        when: 'The plan is used up; it carries on when the limit resets',
      },
    ],
  },
  {
    name: 'Needs a look',
    hint: 'Amber is at its limit, red failed, green replied',
    tone: 'linear-gradient(90deg, var(--destructive) 50%, var(--success) 50%)',
    states: [
      {
        activity: 'limited',
        name: 'At its limit',
        when: 'The plan is used up until its limit resets',
      },
      { activity: 'error', name: 'Error', when: 'The last turn failed' },
      {
        activity: 'finished',
        name: 'Finished, unread',
        when: 'Replied while you were in another chat',
      },
    ],
  },
  {
    name: 'At rest',
    hint: 'Nothing happening',
    tone: 'var(--color-ink-faint)',
    states: [
      { activity: 'stopped', name: 'Stopped', when: 'You stopped it' },
      { activity: 'idle', name: 'Idle', when: 'A chat at rest' },
      {
        activity: 'inactive',
        name: 'Inactive',
        when: 'A sub-agent that has finished',
      },
    ],
  },
]

/** The check draws once; the showcase replays it so a recording shows it. */
function Replaying({ activity }: { activity: RowActivity }) {
  const [round, setRound] = useState(0)
  useEffect(() => {
    if (activity !== 'finished') return
    const id = setInterval(() => setRound((r) => r + 1), 2400)
    return () => clearInterval(id)
  }, [activity])
  return <DotMatrix key={round} activity={activity} />
}

const LIVE_CYCLE: RowActivity[] = [
  'preparing',
  'thinking',
  'functions',
  'thinking',
  'finished',
]

function ShowcaseRow({
  title,
  activity,
  age,
}: {
  title: string
  activity: RowActivity
  age: string
}) {
  const attention =
    activity !== 'idle' && activity !== 'inactive' && activity !== 'stopped'
  return (
    <div
      className="flex h-9 items-center gap-2.5 rounded-sm px-3 text-sm"
      style={{
        color: attention ? 'var(--color-ink)' : 'var(--color-ink-faint)',
      }}
    >
      <Replaying activity={activity} />
      <span className="min-w-0 flex-1 truncate font-medium">{title}</span>
      <span className="text-xs text-ink-ghost tabular-nums">{age}</span>
    </div>
  )
}

/** A 16:9 card for the team channel: every glyph and what it means, beside a
 *  chat list that moves through states. Record at 1440×810. */
export const Showcase: Story = {
  parameters: { layout: 'fullscreen' },
  render: () => {
    const [step, setStep] = useState(0)
    useEffect(() => {
      const id = setInterval(() => setStep((s) => s + 1), 1800)
      return () => clearInterval(id)
    }, [])
    const live = LIVE_CYCLE[step % LIVE_CYCLE.length]
    return (
      <div
        data-showcase=""
        className="flex h-[810px] w-[1440px] flex-col bg-black px-16 pt-16 pb-12 font-inter text-ink"
      >
        <div className="flex items-end justify-between">
          <div>
            <h1 className="text-[32px] font-semibold tracking-tight">
              What the dots mean
            </h1>
            <p className="mt-2 text-base text-ink-faint">
              One glyph per state of a chat. Blue is working, amber needs you,
              red is an error, green is a reply you haven’t read.
            </p>
          </div>
        </div>
        <div className="mt-12 flex min-h-0 flex-1 gap-10">
          <div className="grid flex-1 grid-cols-5 gap-6">
            {GROUPS.map((group) => (
              <section key={group.name} className="flex flex-col gap-1">
                <h2 className="flex items-center gap-2 text-base font-medium text-ink">
                  <span
                    aria-hidden
                    className="inline-block size-2 rounded-full"
                    style={{ background: group.tone }}
                  />
                  {group.name}
                </h2>
                <p className="mb-4 text-[13px] text-ink-ghost">{group.hint}</p>
                {group.states.map((s) => (
                  <div key={s.activity} className="flex items-start gap-4 py-3">
                    <span className="mt-0.5 inline-flex size-12 shrink-0 items-center justify-center rounded-md bg-neutral-950 ring-1 ring-neutral-900">
                      <span className="inline-flex" style={{ zoom: 2 }}>
                        <Replaying activity={s.activity} />
                      </span>
                    </span>
                    <span className="min-w-0">
                      <span className="block text-[15px] font-medium leading-5">
                        {s.name}
                      </span>
                      <span className="mt-0.5 block text-[13px] leading-[18px] text-ink-faint">
                        {s.when}
                      </span>
                    </span>
                  </div>
                ))}
              </section>
            ))}
          </div>
          <aside className="flex h-fit w-[300px] shrink-0 flex-col rounded-xl pb-3 bg-neutral-950 p-2 ring-1 ring-neutral-900">
            <p className="px-3 pt-2 pb-2 text-xs text-ink-ghost">
              In the chat list
            </p>
            <ShowcaseRow
              title="Migrate the queue worker"
              activity={live}
              age="now"
            />
            <ShowcaseRow title="Harness launch" activity="thinking" age="2m" />
            <ShowcaseRow
              title="Long research thread"
              activity="compacting"
              age="3m"
            />
            <ShowcaseRow
              title="Console UX revamp"
              activity="question"
              age="5m"
            />
            <ShowcaseRow
              title="Watch PR #2627 checks"
              activity="observer"
              age="25m"
            />
            <ShowcaseRow
              title="Workers registry"
              activity="finished"
              age="40m"
            />
            <ShowcaseRow title="Harness eval" activity="error" age="3h" />
            <ShowcaseRow
              title="Rename the CLI flags"
              activity="stopped"
              age="1d"
            />
            <ShowcaseRow title="Roadmap plan" activity="idle" age="2d" />
            <ShowcaseRow title="Tech debts" activity="idle" age="4d" />
          </aside>
        </div>
      </div>
    )
  },
}
