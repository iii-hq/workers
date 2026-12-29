import type { Meta, StoryObj } from '@storybook/react-vite'
import type { ComponentProps } from 'react'
import type { MarkEffect, MarkOffer } from '@/lib/backend/mark-function'
import { MarkFunctionMenu } from './MarkFunctionMenu'

type Gate = NonNullable<ComponentProps<typeof MarkFunctionMenu>['gate']>

const never = () => new Promise<never>(() => {})

const OK = {
  notSaved: null,
  notice: null,
  known: true,
  changed: false,
  made: false,
  change: null,
}
const NOTHING_ELSE: MarkEffect = {
  asksOff: [],
  answersOff: [],
  configurationDenied: false,
}

/** A gate that offers both answers and saves nothing. */
function gate(offer: Partial<MarkOffer> = {}, rest: Partial<Gate> = {}): Gate {
  return {
    load: async () => ({
      always_ask: NOTHING_ELSE,
      runs_unasked: NOTHING_ELSE,
      ...offer,
    }),
    mark: async () => ({
      ...OK,
      made: true,
      change: { before: {}, after: {} },
    }),
    undo: async () => OK,
    ...rest,
  }
}

const seen = async <T,>(find: () => T | null | undefined): Promise<T> => {
  for (let tries = 0; tries < 100; tries++) {
    const found = find()
    if (found) return found
    await new Promise((resolve) => setTimeout(resolve, 20))
  }
  throw new Error('the story never got there')
}

const press = async (selector: string, text: string) => {
  const target = await seen(() =>
    [...document.querySelectorAll<HTMLElement>(selector)].find((item) =>
      item.textContent?.includes(text),
    ),
  )
  target.click()
}

const open = () => press('button', 'From now on')
const answer = async (text: string) => {
  await open()
  await press('[role="menuitem"]', text)
}

const meta = {
  title: 'Permissions/MarkFunctionMenu',
  component: MarkFunctionMenu,
  parameters: { layout: 'padded' },
  args: {
    call: { functionId: 'calendar::list', namespace: 'laptop' },
    gate: gate(),
  },
} satisfies Meta<typeof MarkFunctionMenu>

export default meta
type Story = StoryObj<typeof meta>

export const Closed: Story = {}

export const Open: Story = { play: open }

export const Loading: Story = {
  args: { gate: gate({}, { load: never }) },
  play: open,
}

export const NotLoaded: Story = {
  args: {
    gate: gate(
      {},
      {
        load: async () => {
          throw new Error('the engine is away')
        },
      },
    ),
  },
  play: open,
}

export const OnlyAlwaysAsk: Story = {
  args: {
    call: { functionId: 'shell::exec', namespace: 'laptop' },
    gate: gate({
      runs_unasked:
        'What it does depends on what it is given, so each call is yours to decide.',
    }),
  },
  play: open,
}

const doesntNeedMe = async () => {
  await answer("Doesn't need me")
}

export const AskedOnceMore: Story = { play: doesntNeedMe }

/** Its own entry comes off "Always ask me". */
export const AskedWithAnEntry: Story = {
  args: {
    call: { functionId: 'mail::send', namespace: 'laptop' },
    gate: gate({
      runs_unasked: {
        ...NOTHING_ELSE,
        asksOff: ['laptop/mail::send'],
      },
    }),
  },
  play: doesntNeedMe,
}

const OWN_ENTRY: MarkEffect = {
  ...NOTHING_ELSE,
  asksOff: ['laptop/calendar::list'],
}
let confirmed = false

/** The entry changed after the question was read, so it is asked anew. */
export const AskedAgain: Story = {
  beforeEach: () => {
    confirmed = false
  },
  args: {
    gate: gate(
      {},
      {
        load: async () => ({
          always_ask: NOTHING_ELSE,
          runs_unasked: confirmed ? OWN_ENTRY : NOTHING_ELSE,
        }),
        mark: async () => {
          confirmed = true
          return { ...OK, notSaved: 'This changed meanwhile.', changed: true }
        },
      },
    ),
  },
  play: async () => {
    await doesntNeedMe()
    await press('[role="alertdialog"] button', "Don't ask again")
  },
}

/** "Always ask me" takes an earlier answer away, and says so in the menu. */
export const OpenWithAnEarlierAnswer: Story = {
  args: {
    gate: gate({
      always_ask: {
        ...NOTHING_ELSE,
        answersOff: ['laptop/calendar::list'],
        configurationDenied: true,
      },
    }),
  },
  play: open,
}

export const Saving: Story = {
  args: { gate: gate({}, { mark: never }) },
  play: () => answer('Always ask me'),
}

export const SavedAlwaysAsk: Story = { play: () => answer('Always ask me') }

export const SavedNeedsNoPerson: Story = {
  play: async () => {
    await doesntNeedMe()
    await press('[role="alertdialog"] button', "Don't ask again")
  },
}

export const Undone: Story = {
  play: async () => {
    await answer('Always ask me')
    await press('button', 'Undo')
  },
}

export const Refused: Story = {
  args: {
    gate: gate(
      {},
      {
        mark: async () => ({
          ...OK,
          notSaved: 'SCHEMA_INVALID: rules/4 is not valid',
        }),
      },
    ),
  },
  play: () => answer('Always ask me'),
}

/** Saved, while somebody else saved too. */
export const Crossed: Story = {
  args: {
    gate: gate(
      {},
      {
        mark: async () => ({
          ...OK,
          notice:
            'Somebody else changed these settings at the same moment. Check the lists.',
          made: true,
          change: { before: {}, after: {} },
        }),
      },
    ),
  },
  play: () => answer('Always ask me'),
}

export const NotUndone: Story = {
  args: {
    gate: gate(
      {},
      {
        undo: async () => ({
          ...OK,
          notSaved:
            "These settings were changed since, so nothing is put back. Look under rules and always_ask in the approval gate's configuration.",
        }),
      },
    ),
  },
  play: async () => {
    await answer('Always ask me')
    await press('button', 'Undo')
  },
}
