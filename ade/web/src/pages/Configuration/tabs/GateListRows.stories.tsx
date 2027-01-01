import type { Meta, StoryObj } from '@storybook/react-vite'
import type { GateListsState } from '@/hooks/use-gate-lists'
import type { GateLists } from '@/lib/backend/approval-gate-lists'
import type { FunctionEntry } from '@/lib/functions'
import { addSaveNotice, clearSaveNotices } from '@/lib/save-notices'
import {
  SettingsList,
  SettingsPageBody,
  SettingsSection,
} from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'
import { GateListRowsView } from './GateListRows'

const FUNCTIONS: FunctionEntry[] = [
  { id: 'calendar::list', description: '' },
  { id: 'github::pulls::list', description: '' },
  { id: 'github::pulls::merge', description: '', needsHuman: true },
  { id: 'github::repos::delete', description: '', needsHuman: 'each_time' },
  { id: 'mail::draft', description: '', needsHuman: true },
  { id: 'mail::search', description: '' },
  { id: 'mail::send', description: '', needsHuman: true },
]

/** Settings › Permissions: the person's lists on the approval gate. Nothing
 *  is saved here. */
function Permissions({ state }: { state: GateListsState }) {
  return (
    <SettingsPageBody>
      <SettingsSection title="Permissions">
        <SettingsList>
          <GateListRowsView state={state} functions={FUNCTIONS} />
        </SettingsList>
      </SettingsSection>
    </SettingsPageBody>
  )
}

function withLists(
  lists: Partial<GateLists>,
  rest: Partial<GateListsState> = {},
): GateListsState {
  return {
    view: {
      lists: { never: [], always_ask: [], needs_no_human: [], ...lists },
      known: { always_ask: true, needs_no_human: true },
    },
    loadError: null,
    saving: false,
    reload: () => {},
    change: () => {},
    ...rest,
  }
}

const LISTED: Partial<GateLists> = {
  always_ask: ['mail::send', 'laptop/shell::exec', 'bank::*'],
  needs_no_human: ['mail::draft'],
}

const openRow =
  (id: string) =>
  ({ canvasElement }: { canvasElement: HTMLElement }) => {
    canvasElement.querySelector<HTMLElement>(`#${id} button`)?.click()
  }

const meta = {
  title: 'Settings/GateListRows',
  component: Permissions,
  parameters: { layout: 'padded' },
} satisfies Meta<typeof Permissions>

export default meta
type Story = StoryObj<typeof meta>

const saying =
  (...notices: string[]) =>
  () => {
    notices.forEach(addSaveNotice)
    return clearSaveNotices
  }

export const Empty: Story = { args: { state: withLists({}) } }

export const Loading: Story = { args: { state: withLists({}, { view: null }) } }

export const NotLoaded: Story = {
  args: {
    state: withLists({}, { view: null, loadError: 'the engine is away' }),
  },
}

/** The answer to a save got lost, and the lists can't be read since. */
export const NotSavedNotLoaded: Story = {
  beforeEach: saying(
    'Not known to be saved: mail::send on "Always ask me". The call timed out',
  ),
  args: {
    state: withLists(
      {},
      {
        view: null,
        loadError: 'the engine is away',
      },
    ),
  },
}

/** Every list has entries, and one function is on two of them. */
export const Listed: Story = {
  args: {
    state: withLists({
      always_ask: [...(LISTED.always_ask ?? []), 'mail::draft'],
      needs_no_human: LISTED.needs_no_human,
      never: ['shell::rm', 'db::drop*'],
    }),
  },
}

/** A gate from before `needs_no_human`. */
export const OlderGate: Story = {
  args: {
    state: withLists(LISTED, {
      view: {
        lists: { never: [], always_ask: ['mail::send'], needs_no_human: [] },
        known: { always_ask: true, needs_no_human: false },
      },
    }),
  },
}

export const AlwaysAskDialog: Story = {
  args: { state: withLists(LISTED) },
  play: openRow(GENERAL_ANCHOR.alwaysAsk),
}

export const MarkDialog: Story = {
  args: { state: withLists(LISTED) },
  play: openRow(GENERAL_ANCHOR.needsNoHuman),
}

/** Two marks at once, one of them for every single call. */
export const MarkQuestion: Story = {
  args: { state: withLists(LISTED) },
  play: async (context) => {
    openRow(GENERAL_ANCHOR.needsNoHuman)(context)
    for (let tries = 0; tries < 100; tries++) {
      const box = document.querySelector<HTMLElement>(
        '[aria-label="toggle all in github"]',
      )
      if (box) return box.click()
      await new Promise((resolve) => setTimeout(resolve, 20))
    }
  },
}

export const Refused: Story = {
  beforeEach: saying(
    'Not saved: mail::send on "Always ask me". SCHEMA_INVALID: always_ask/3 does not match',
    'Somebody else changed these settings at the same moment. Check the lists. A change may be missing.',
    'Not saved: github::pulls::merge on "Always ask me", github::repos::delete on "Always ask me". The engine is away',
  ),
  args: { state: withLists(LISTED) },
  play: openRow(GENERAL_ANCHOR.alwaysAsk),
}
