// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { claimDraftSend } from '@/lib/composer-insert'
import type { Attachment } from '@/types/chat'
import { useChatCommands } from './use-chat-commands'

const call = vi.hoisted(() => vi.fn())
const listed = vi.hoisted(() => vi.fn())
const agentHas = vi.hoisted(() =>
  vi.fn(async (): Promise<boolean | 'unread'> => false),
)
vi.mock('@/lib/slash-lists', () => ({
  findListedWorkerCommand: listed,
  agentHasCommand: agentHas,
}))
vi.mock('@/lib/iii-client', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  getIiiClient: async () => ({ call }),
}))

type Host = Parameters<typeof useChatCommands>[0]

let root: Root
let host: {
  [K in
    | 'openModelPicker'
    | 'armFreshSession'
    | 'showSideChat'
    | 'addToDraft'
    | 'giveBack'
    | 'warn'
    | 'describeGoal'
    | 'changeGoal'
    | 'say']: ReturnType<typeof vi.fn<Host[K]>>
}
let current: ReturnType<typeof useChatCommands>
let stops = 0

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  call.mockReset()
  listed.mockReset()
  listed.mockResolvedValue(null)
  call.mockResolvedValue({ session_id: 'side-1', meta: {} })
  host = {
    openModelPicker: vi.fn(),
    armFreshSession: vi.fn(),
    showSideChat: vi.fn(() => true),
    addToDraft: vi.fn((_id, typed) => typed.text),
    giveBack: vi.fn(async () => {}),
    warn: vi.fn(),
    say: vi.fn(),
    describeGoal: vi.fn(() => 'Pursuing goal'),
    changeGoal: vi.fn(async () => {}),
  }
  stops = 0
  root = createRoot(document.createElement('div'))
})

afterEach(async () => {
  await act(async () => root.unmount())
  claimDraftSend('side-1')
  vi.unstubAllGlobals()
})

async function chat(over: Partial<Host> = {}) {
  function Probe() {
    current = useChatCommands({
      conversationId: 'main',
      harness: undefined,
      agentHasSideChats: false,
      enabled: true,
      loading: false,
      inSideChat: false,
      sideChats: true,
      hasReply: true,
      modelFixed: null,
      clearFixed: null,
      goalFixed: null,
      newGoalFixed: null,
      modelIsTheAgents: false,
      stopCount: () => stops,
      ...host,
      ...over,
    })
    return null
  }
  await act(async () => root.render(<Probe />))
}

/** Whether `text` was a command; it is carried out by then. */
async function run(text: string, attachments: Attachment[] = []) {
  return (await current.run({ text, attachments })) ?? false
}
const file = (over: Partial<Attachment> = {}): Attachment => ({
  id: 'f1',
  name: 'plan.pdf',
  size: 3,
  type: 'application/pdf',
  file: new File(['abc'], 'plan.pdf'),
  attachmentId: 'stored-in-main',
  offset: 12,
  ...over,
})

describe('/side', () => {
  it('opens a side chat and sends the words there, files included', async () => {
    await chat()
    expect(await run('/side why is it red?', [file()])).toBe(true)
    expect(call).toHaveBeenCalledWith('harness::side-chat::open', {
      session_id: 'main',
    })
    const [id, typed] = host.addToDraft.mock.calls[0]
    expect(id).toBe('side-1')
    expect(typed.text).toBe('why is it red?')
    // Stored again there, at its place in the words that are left.
    expect(typed.attachments).toEqual([
      expect.objectContaining({ name: 'plan.pdf', offset: 6 }),
    ])
    expect(typed.attachments[0]).not.toHaveProperty('attachmentId')
    expect(claimDraftSend('side-1')).toBe('why is it red?')
    expect(host.showSideChat).toHaveBeenCalledWith('side-1')
    expect(host.giveBack).not.toHaveBeenCalled()
  })

  it('opens an empty one for no words, under each of its names', async () => {
    await chat()
    for (const text of ['/side', '/BTW  ']) {
      expect(await run(text)).toBe(true)
      expect(claimDraftSend('side-1')).toBeUndefined()
    }
    expect(host.showSideChat).toHaveBeenCalledTimes(2)
  })

  // Prevents: a question lost, or sent to the main chat, when no side chat
  // could be opened.
  it('gives everything back and says why when it cannot open one', async () => {
    call.mockRejectedValue(
      new Error('handler error: {"code":"nothing_to_fork","message":"x"}'),
    )
    await chat()
    const typed = { text: '/side why?', attachments: [file()] }
    await current.run(typed)
    expect(host.giveBack).toHaveBeenCalledWith(typed)
    expect(host.warn).toHaveBeenCalledWith(
      expect.stringContaining('has none yet'),
    )
    expect(host.showSideChat).not.toHaveBeenCalled()
  })

  // Prevents: a question that goes out after the person pressed Stop.
  it('sends nothing when Stop came while the side chat opened', async () => {
    await chat()
    call.mockImplementation(async () => {
      stops++
      return { session_id: 'side-1', meta: {} }
    })
    // False: the chat gives the words back, as after any Stop.
    expect(await run('/side why?')).toBe(false)
    expect(host.addToDraft).not.toHaveBeenCalled()
    expect(claimDraftSend('side-1')).toBeUndefined()
  })

  // Prevents: a side chat that is compacted in place of the question.
  it('asks nothing that is a command there', async () => {
    await chat()
    expect(await run('/side /compact explain this command')).toBe(true)
    expect(call).not.toHaveBeenCalled()
    expect(host.giveBack).toHaveBeenCalledOnce()
    expect(host.warn).toHaveBeenCalledWith(expect.stringContaining('/compact'))
  })

  it('refuses a file whose bytes are not on the page', async () => {
    await chat()
    expect(await run('/side look', [file({ file: undefined })])).toBe(true)
    expect(call).not.toHaveBeenCalled()
    expect(host.giveBack).toHaveBeenCalled()
    expect(host.warn).toHaveBeenCalledWith(expect.stringContaining('plan.pdf'))
  })

  it('says why not, and never leaves it to the agent', async () => {
    const cases = [
      { hasReply: false },
      { inSideChat: true },
      { sideChats: false },
      { harness: 'acp-own' },
      { loading: true },
    ]
    for (const over of cases) {
      await chat(over)
      const entry = current.commands.find((c) => c.command === '/side')
      expect(entry?.disabled).toBeTruthy()
      expect(await run('/side why?')).toBe(true)
      expect(host.warn).toHaveBeenLastCalledWith(entry?.disabled)
    }
    expect(host.giveBack).toHaveBeenCalledTimes(cases.length)
    expect(call).not.toHaveBeenCalled()
  })

  // Prevents: `/side` refused where the button beside a reply opens one.
  it.each(['/side', '/btw'])(
    '%s asks in the chat of another agent that allows them',
    async (word) => {
      await chat({ harness: 'acp-codex', agentHasSideChats: true })
      const entry = current.commands.find((c) => c.command === word)
      expect(entry?.disabled).toBeUndefined()
      expect(await run(`${word} why is it red?`)).toBe(true)
      expect(call.mock.calls.map(([id]) => id)).toContain(
        'harness::side-chat::open',
      )
      expect(claimDraftSend('side-1')).toBe('why is it red?')
    },
  )

  // Prevents: an agent's own command that nobody can reach any more.
  it('is left to an agent that has it itself', async () => {
    await chat({ harness: 'acp-own' })
    expect(await run('/side why?')).toBe(true)
    expect(host.warn).toHaveBeenCalledTimes(1)
    agentHas.mockResolvedValueOnce(true)
    expect(await run('/side why?')).toBe(false)
    expect(agentHas).toHaveBeenLastCalledWith('acp-own', '/side')
    expect(host.warn).toHaveBeenCalledTimes(1)
    expect(call).not.toHaveBeenCalled()
  })

  it('sends nothing while nobody knows whether the agent has it', async () => {
    agentHas.mockResolvedValue('unread')
    await chat({ harness: 'acp-own' })
    expect(await run('/side why?')).toBe(true)
    expect(host.warn).toHaveBeenCalledWith(
      expect.stringContaining('Could not look up whether /side is a command'),
    )
    // Sent again as it is, the agent gets it.
    expect(await run('/side why?')).toBe(false)
    agentHas.mockResolvedValue(false)
  })

  // Prevents: a question that waits where nobody knows of it.
  it('says where the question is when the person left the chat meanwhile', async () => {
    host.showSideChat.mockReturnValue(false)
    await chat()
    await run('/side why?')
    expect(claimDraftSend('side-1')).toBe('why?')
    expect(host.warn).toHaveBeenCalledWith(
      expect.stringContaining('waits in its side chat'),
    )
  })
})

describe('/model', () => {
  it('opens the picker, and leaves what was written beside it', async () => {
    await chat()
    expect(await run('/model')).toBe(true)
    expect(host.giveBack).not.toHaveBeenCalled()
    expect(await run('/model fix the build')).toBe(true)
    expect(host.giveBack).toHaveBeenCalledWith({
      text: 'fix the build',
      attachments: [],
    })
    expect(host.openModelPicker).toHaveBeenCalledTimes(2)
  })

  // Prevents: an agent that chooses its model itself, and whose `/model` nobody
  // can reach any more.
  it("is the agent's own where no page can set the model", async () => {
    agentHas.mockResolvedValue(true)
    const modelFixed = 'Codex chooses its model itself.'
    await chat({ harness: 'acp-own', modelFixed, modelIsTheAgents: true })
    expect(await run('/model opus')).toBe(false)
    expect(host.warn).not.toHaveBeenCalled()
    // Where it is only fixed for now, the page says why.
    await chat({ harness: 'acp-own', modelFixed })
    expect(await run('/model opus')).toBe(true)
    expect(host.warn).toHaveBeenCalledWith(modelFixed)
    agentHas.mockResolvedValue(false)
  })

  it('says why the model stays', async () => {
    await chat({ modelFixed: 'Not now.' })
    expect(await run('/model')).toBe(true)
    expect(host.warn).toHaveBeenCalledWith('Not now.')
    expect(host.openModelPicker).not.toHaveBeenCalled()
  })
})

describe('/clear', () => {
  it('waits for the next message, and leaves the files for it', async () => {
    await chat()
    expect(await run('/Clear')).toBe(true)
    expect(host.giveBack).not.toHaveBeenCalled()
    expect(await run('/clear', [file({ offset: 0 })])).toBe(true)
    expect(host.giveBack).toHaveBeenCalledWith({
      text: '',
      attachments: [expect.objectContaining({ name: 'plan.pdf' })],
    })
    expect(host.armFreshSession).toHaveBeenCalledTimes(2)
  })

  it('is a sentence with words behind it', async () => {
    await chat()
    expect(await run('/clear the table')).toBe(false)
    expect(host.armFreshSession).not.toHaveBeenCalled()
  })

  // Prevents: it typed into an agent that would start a session this chat
  // doesn't follow.
  it('is refused where no fresh session can start, never passed on', async () => {
    await chat({ clearFixed: 'Needs a newer harness worker.' })
    expect(await run('/clear')).toBe(true)
    expect(host.warn).toHaveBeenCalledWith('Needs a newer harness worker.')
    expect(host.armFreshSession).not.toHaveBeenCalled()
  })
})

describe('a command of a worker', () => {
  const command = {
    name: 'standup',
    description: '',
    worker: 'kanban',
    functionId: 'kanban::command::standup',
  }
  beforeEach(() => listed.mockResolvedValue({ command, rest: 'Friday' }))

  it('puts its answer into the composer and never sends it', async () => {
    call.mockResolvedValue({ insert: 'Since Monday …', notice: '3 tickets' })
    await chat()
    expect(await run('/standup Friday')).toBe(true)
    expect(call).toHaveBeenCalledWith(
      'kanban::command::standup',
      { text: 'Friday', session_id: 'main' },
      expect.anything(),
    )
    expect(host.giveBack).toHaveBeenCalledWith({
      text: 'Since Monday …',
      attachments: [],
    })
    expect(host.say).toHaveBeenCalledWith('kanban: 3 tickets')
  })

  // Prevents: a worker's command that runs although Stop was pressed meanwhile.
  it('does not run when Stop came while it was looked up', async () => {
    await chat()
    const running = run('/standup Friday')
    stops++
    expect(await running).toBe(false)
    expect(call).not.toHaveBeenCalled()
  })

  it('says so when it has nothing to say', async () => {
    call.mockResolvedValue({})
    await chat()
    await run('/standup Friday')
    expect(host.giveBack).not.toHaveBeenCalled()
    expect(host.say).toHaveBeenCalledWith('kanban: done, with no answer.')
  })

  // Prevents: half of a long text in the composer, sent as if it were all, and
  // a broken command that looks done.
  it('refuses an answer of another shape, or one that does not fit', async () => {
    await chat()
    for (const [answer, why] of [
      [{ insert: 'x'.repeat(20_001) }, '20001 characters'],
      [{ insert: 7 }, '`insert` that is no text'],
      [{ notice: ['done'] }, '`notice` that is no text'],
      ['done', 'no object'],
      [['done'], 'no object'],
    ] as const) {
      call.mockResolvedValue(answer)
      await run('/standup Friday')
      expect(host.giveBack).toHaveBeenLastCalledWith({
        text: '/standup Friday',
        attachments: [],
      })
      expect(host.warn).toHaveBeenLastCalledWith(expect.stringContaining(why))
    }
  })

  // Prevents: a command nobody could look up reaches the agent as words.
  it('sends nothing while the lists cannot be read, until it is sent again', async () => {
    listed.mockResolvedValue('unread')
    await chat()
    expect(await run('/standup Friday')).toBe(true)
    expect(host.giveBack).toHaveBeenCalledTimes(1)
    expect(host.warn).toHaveBeenCalledWith(expect.stringContaining('/standup'))
    expect(await run('/standup Friday')).toBe(false)
    // Asked anew each time.
    expect(await run('/standup Friday')).toBe(true)
    expect(await run('/standup Monday')).toBe(true)
    // Another message in between: it is no longer the same question.
    expect(await run('Good morning')).toBe(false)
    expect(await run('/standup Monday')).toBe(true)
    // Once it could be looked up, the next outage asks again.
    listed.mockResolvedValue(null)
    await run('/standup Monday')
    listed.mockResolvedValue('unread')
    expect(await run('/standup Monday')).toBe(true)
  })

  it('gives the words back when it fails, or nobody knows which is meant', async () => {
    call.mockRejectedValue(new Error('no tickets'))
    await chat()
    const typed = { text: '/standup Friday', attachments: [] }
    await current.run(typed)
    expect(host.giveBack).toHaveBeenLastCalledWith(typed)
    expect(host.warn).toHaveBeenLastCalledWith(
      expect.stringContaining('no tickets'),
    )
    call.mockClear()
    listed.mockResolvedValue({ choices: ['/a:plan', '/b:plan'] })
    await run('/plan')
    expect(call).not.toHaveBeenCalled()
    expect(host.warn).toHaveBeenLastCalledWith(
      expect.stringContaining('/a:plan, /b:plan'),
    )
  })
})

describe('/goal', () => {
  it('is a message when it says what to reach', async () => {
    await chat()
    expect(await run('/goal All tests pass')).toBe(false)
    expect(await run('/Goal clear the table')).toBe(false)
    expect(host.changeGoal).not.toHaveBeenCalled()
  })

  it('shows the goal, and changes it, without a message', async () => {
    await chat()
    expect(await run('/goal')).toBe(true)
    expect(host.say).toHaveBeenCalledWith('Pursuing goal')
    for (const word of ['pause', 'resume', 'clear']) {
      expect(await run(`/goal ${word.toUpperCase()} `)).toBe(true)
      expect(host.changeGoal).toHaveBeenLastCalledWith(word)
    }
  })

  // Prevents: an older harness takes "/goal …" for plain words, and nobody
  // checks anything.
  it('gives the words back where no goal can be, and with files', async () => {
    await chat({ goalFixed: 'Needs a newer harness worker.' })
    const typed = { text: '/goal All tests pass', attachments: [] }
    await current.run(typed)
    expect(host.giveBack).toHaveBeenLastCalledWith(typed)
    expect(host.warn).toHaveBeenLastCalledWith('Needs a newer harness worker.')
    await chat()
    expect(await run('/goal Do this', [file()])).toBe(true)
    expect(host.warn).toHaveBeenLastCalledWith(
      expect.stringContaining('takes no files'),
    )
  })

  // Prevents: a goal that nobody can check, stopped after its first turn; and one
  // that is there and can't be stopped any more.
  it('sets none that nobody can check, and still stops the one there is', async () => {
    await chat({ newGoalFixed: 'Nobody checks.' })
    const typed = { text: '/goal All tests pass', attachments: [] }
    expect(await current.run(typed)).toBe(true)
    expect(host.giveBack).toHaveBeenLastCalledWith(typed)
    expect(host.warn).toHaveBeenLastCalledWith('Nobody checks.')
    for (const word of ['pause', 'clear']) {
      expect(await run(`/goal ${word}`)).toBe(true)
      expect(host.changeGoal).toHaveBeenLastCalledWith(word)
    }
  })

  it("leaves another agent's own /goal to that agent", async () => {
    await chat({ goalFixed: undefined })
    expect(current.commands.map((c) => c.command)).not.toContain('/goal')
    expect(await run('/goal pause')).toBe(false)
  })
})

it('leaves every other message alone', async () => {
  await chat()
  // At once: only what could be a command is looked up.
  expect(current.run({ text: 'use /side', attachments: [] })).toBeNull()
  expect(listed).not.toHaveBeenCalled()
  for (const text of ['/sideways', 'use /side', '/usr/side', '/compact', '']) {
    expect(await run(text)).toBe(false)
  }
  await chat({ enabled: false })
  expect(await run('/side why?')).toBe(false)
})
