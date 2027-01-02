import type { MineListing } from '../src/mine/MineView'

// Deliberately out of order, with a name long enough to wrap in a phone pane.
export const setupFixture: MineListing = {
  items: [
    { kind: 'secret', worker: 'secrets', name: 'DEMO_KEY' },
    { kind: 'agent', worker: 'iii-directory', name: 'reviewer' },
    { kind: 'skill', worker: 'iii-directory', name: 'review-release-notes-before-sending-them-to-the-team' },
    { kind: 'memories', worker: 'memory', name: 'personal', count: 214 },
    { kind: 'learned_instructions', worker: 'memory', name: 'learned' },
    { kind: 'instruction', worker: 'memory', name: 'Keep it short' },
    {
      kind: 'setting',
      worker: 'harness',
      entry: 'default-harness',
      name: 'chat.default_model.model',
      description: 'Model of a new chat',
    },
  ],
  unread: [],
}
