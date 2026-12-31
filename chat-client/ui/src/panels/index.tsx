/** What stands beside the conversation, or on a narrow screen in its place: one line for each. */

import type { ReactNode } from 'react'
import type { Conversation } from '../api'
import { Thread } from '../conversation'
import type { Side } from '../screen'
import { Activity } from './activity'
import { Details } from './details'
import { Later } from './later'
import { Machines } from './machines'
import { PersonPanel } from './person'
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
  thread: ({ id }, { onClose, visible }) => <Thread id={id} key={id} onClose={onClose} visible={visible} />,
  threads: (_, { onClose }) => <Threads onClose={onClose} />,
  unreads: (_, { onClose }) => <Unreads onClose={onClose} />,
  activity: (_, { onClose }) => <Activity onClose={onClose} />,
  later: (_, { onClose }) => <Later onClose={onClose} />,
  details: (_, { conversation, onClose }) =>
    conversation ? <Details conversation={conversation} onClose={onClose} /> : null,
  team: (_, { onClose }) => <Team onClose={onClose} />,
  machines: (_, { onClose }) => <Machines onClose={onClose} />,
  person: ({ name }, { onClose }) => <PersonPanel key={name} name={name} onClose={onClose} />,
}

export const beside = <Is extends Side['is']>(side: Extract<Side, { is: Is }>, place: Place): ReactNode =>
  PANELS[side.is as Is](side, place)
