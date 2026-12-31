import { describe, expect, it } from 'vitest'
import {
  groupTimelineActivities,
  observerActivityRows,
} from '@/components/observer-activity/grouping'
import { predictedUserEntryId } from '@/lib/backend/harness-send'
import { translateTurnSource } from '@/lib/backend/translate'
import { transcriptToMessages } from '@/lib/sessions/entry-mapper'
import type { TranscriptItem } from '@/lib/sessions/types'
import { harnessTurnOf } from '@/lib/turn-summary'
import contract from '../../../../../harness/contracts/entry-ids.json'
import { functionCallGroups } from './function-call-groups'
import { mergeThoughtRuns } from './thought-runs'
import { flattenTimelineRows } from './transcript-window'
import { createTurnFolds } from './turn-folds'

/**
 * The fold reads who sent a notice, whose turn a reply is and whether a turn was
 * stopped from the entry's id. The tests of the workers that make those ids hold
 * them to the same file.
 */

let at = 0
const item = (entry_id: string, rest: object) =>
  ({ entry_id, ...rest }) as TranscriptItem
const ask = (id: string) =>
  item(id, {
    message: {
      role: 'user',
      content: [{ type: 'text', text: 'Water it' }],
      timestamp: ++at,
    },
  })
const reply = (id: string, words: string, call = false) =>
  item(id, {
    message: {
      role: 'assistant',
      content: [
        ...(words ? [{ type: 'text', text: words }] : []),
        ...(call
          ? [
              {
                type: 'function_call',
                id: `call-${id}`,
                function_id: 'garden::water',
                arguments: {},
              },
            ]
          : []),
      ],
      stop_reason: 'end',
      timestamp: ++at,
    },
  })
const notice = (id: string) =>
  item(id, {
    message: {
      role: 'custom',
      custom_type: 'notice',
      content: [],
      details: { message: 'It rains' },
      timestamp: ++at,
    },
  })
const foldsOf = (...items: TranscriptItem[]) =>
  createTurnFolds()(
    flattenTimelineRows(
      mergeThoughtRuns(
        groupTimelineActivities(
          observerActivityRows(functionCallGroups(transcriptToMessages(items))),
        ),
      ),
    ),
    { idle: true, keepsInSight: () => false },
  )

/** Two answers with a notice between them: one line, or two when it began a turn. */
const beginsATurn = (id: string) =>
  foldsOf(
    ask('u1'),
    reply('x1', '', true),
    reply('x2', 'Done.'),
    notice(id),
    reply('x3', '', true),
    reply('x4', 'Done again.'),
  ).length === 2
const stops = (id: string) =>
  foldsOf(
    ask('u1'),
    reply('x1', 'On it.', true),
    notice(id),
    ask('u2'),
    reply('x2', 'Done.'),
  ).some(({ label }) => label.startsWith('Stopped'))

describe('the entry ids of harness/contracts/entry-ids.json', () => {
  it.each(
    contract.sent.map((line) => [line.entry_id, line.what, line] as const),
  )('%s was sent: %s', (id, _, line) => {
    expect(beginsATurn(id)).toBe(true)
    expect(stops(id)).toBe(false)
    if (line.key) expect(predictedUserEntryId(line.key)).toBe(id)
  })

  it.each(contract.neither.map(({ entry_id, what }) => [entry_id, what]))(
    '%s neither begins nor stops a turn: %s',
    (id) => {
      expect(beginsATurn(id)).toBe(false)
      expect(stops(id)).toBe(false)
      expect(harnessTurnOf(id)).toBeNull()
    },
  )

  it.each(contract.stopped.map(({ entry_id, maker }) => [entry_id, maker]))(
    '%s stops a turn, from %s',
    (id) => {
      expect(stops(id)).toBe(true)
      expect(beginsATurn(id)).toBe(false)
    },
  )

  it.each([
    ['Claude Code', 'cc_msg_1', 'cc_msg_2'],
    [
      'a copy in a fork',
      'e_00000000000000000000000000000001',
      'e_00000000000000000000000000000002',
    ],
  ])(
    'goes on with a turn whose ids name none, by its origin: %s',
    (_, first, second) => {
      const lines = (later?: string) => {
        const turn = (entry: TranscriptItem, turn_id?: string) =>
          turn_id ? { ...entry, origin: { turn_id } } : entry
        return foldsOf(
          ask('u1'),
          turn(reply(first, '', true), later && 't_1'),
          ask('u2'),
          turn(reply(second, '', true), later),
          turn(reply(`${second}0`, 'Done.'), later),
        ).map(({ label }) => label.split(' ')[0])
      }
      // A message sent while the agent worked on it.
      expect(lines('t_1')).toEqual(['Worked', 'Continued'])
      expect(lines('t_2')).not.toContain('Continued')
      // Written without an origin: nobody can tell.
      expect(lines()).not.toContain('Continued')
    },
  )

  it('has the id the ADE gives a stop itself', () => {
    const line = contract.stopped.find(({ maker }) => maker === 'ade')
    const [stop] = translateTurnSource({
      kind: 'turn-completed',
      event: {
        session_id: 's1',
        turn_id: line?.turn ?? '',
        status: 'cancelled',
        timestamp: 0,
      },
    })
    expect(stop).toMatchObject({ entryId: line?.entry_id })
  })

  it.each(
    contract.replies.map((line) => [line.entry_id, line.maker, line] as const),
  )('%s is a reply from %s', (id, _, line) => {
    expect(harnessTurnOf(id)).toBe(line.turn)
    expect(harnessTurnOf(`${id}:0`)).toBe(line.turn)
    const hidden = (...items: TranscriptItem[]) =>
      foldsOf(ask('u1'), ...items, reply('x2', 'Done.'))[0].hidden.has(
        `${id}:0`,
      )
    // Whatever it says of its end: the call is its own.
    expect(hidden(reply(id, 'On it.', true))).toBe(true)
    expect(hidden(reply(id, 'On it.'), reply('x1', '', true))).toBe(
      !line.tells_its_end,
    )
  })
})
