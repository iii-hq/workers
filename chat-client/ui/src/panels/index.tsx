/** What stands beside the conversation, or on a narrow screen in its place: one line for each. */

import type { ReactNode } from 'react'
import type { Conversation } from '../api'
import { Thread } from '../conversation'
import type { Side } from '../screen'
import { Activity } from './activity'
import { Browse } from './browse'
import { Details } from './details'
import { DraftsPanel } from './drafts'
import { Later } from './later'
import { Machines } from './machines'
import { PersonPanel } from './person'
import { Preferences } from './preferences'
import { Team } from './team'
import { Threads } from './threads'
import { Unreads } from './unreads'

interface Place {
  /** The conversation it stands beside. */
  conversation: Conversation | undefined
  visible: boolean
  onClose: () => void
}

type Panels = { [Is in Side['is']]: (side: Extract<Side, { is: Is }>, place: Place) => ReactNode }

/** To add one: its shape in `Side` (../screen.ts), its file here, and its line. */
const PANELS: Panels = {
  thread: (side, { onClose, visible }) => <Thread key={side.id} onClose={onClose} opened={side} visible={visible} />,
  threads: (_, { onClose }) => <Threads onClose={onClose} />,
  unreads: (_, { onClose }) => <Unreads onClose={onClose} />,
  activity: (_, { onClose }) => <Activity onClose={onClose} />,
  later: (_, { onClose }) => <Later onClose={onClose} />,
  drafts: ({ tab }, { onClose }) => <DraftsPanel onClose={onClose} tab={tab} />,
  details: ({ tab }, { conversation, onClose }) =>
    conversation ? <Details conversation={conversation} onClose={onClose} tab={tab} /> : null,
  browse: (_, { onClose }) => <Browse onClose={onClose} />,
  team: (_, { onClose }) => <Team onClose={onClose} />,
  machines: (_, { onClose }) => <Machines onClose={onClose} />,
  preferences: (_, { onClose }) => <Preferences onClose={onClose} />,
  person: ({ name }, { onClose }) => <PersonPanel key={name} name={name} onClose={onClose} />,
}

export const beside = <Is extends Side['is']>(side: Extract<Side, { is: Is }>, place: Place): ReactNode =>
  PANELS[side.is as Is](side, place)
