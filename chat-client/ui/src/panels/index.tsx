/** What stands beside the conversation, or on a narrow screen in its place: one line for each. */

import type { ReactNode } from 'react'
import type { Conversation } from '../api'
import { Thread } from '../conversation'
import type { Side } from '../screen'
import { Browse } from './browse'
import { Details } from './details'
import { Machines } from './machines'
import { PersonPanel } from './person'
import { Preferences } from './preferences'
import { Team } from './team'
import { Threads } from './threads'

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
