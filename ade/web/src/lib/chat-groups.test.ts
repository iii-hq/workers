import { describe, expect, it } from 'vitest'
import {
  type ChatGroup,
  chatGroupIcon,
  chatGroupIn,
  chatGroupName,
  chatGroupPlaces,
  chatGroupsOf,
  groupErrorText,
  groupNamed,
} from './chat-groups'

const group = (id: string, position = 0, revision = 1): ChatGroup => ({
  id,
  name: id,
  position,
  revision,
})
/** The order after a move, as every device works it out from the places. */
const moved = (
  groups: ChatGroup[],
  ...move: [string, string, 'before' | 'after']
) => {
  const places = chatGroupPlaces(groups, ...move)
  const next = groups.map((g) => ({
    chatGroup: {
      ...g,
      position: places.find((p) => p.group.id === g.id)?.position ?? g.position,
    },
  }))
  return {
    order: chatGroupsOf(next).map((g) => g.id),
    writes: places.length,
  }
}

it('reads a group only when it is whole', () => {
  const whole = { ...group('a'), icon: 'AB', color: 'blue' }
  expect(chatGroupIn({ chat_group: whole })).toEqual(whole)
  for (const value of [null, 'a', { id: 'a' }, { ...whole, position: '1' }])
    expect(chatGroupIn({ chat_group: value })).toBeUndefined()
  expect(chatGroupIn(undefined)).toBeUndefined()
})

it('lists each group once, by its newest copy, in the person’s order', () => {
  const renamed = { ...group('a', 5, 2), name: 'new' }
  const groups = chatGroupsOf([
    { chatGroup: group('a', 0, 1) },
    { chatGroup: group('b', 3) },
    { chatGroup: renamed },
    {},
  ])
  expect(groups).toEqual([group('b', 3), renamed])
})

it('knows a name whatever its capitals, and one that is none', () => {
  expect(groupNamed([group('Release')], ' release ')?.id).toBe('Release')
  expect(groupNamed([group('Release')], 'rel')).toBeUndefined()
  expect(chatGroupName('  Next up ')).toBe('Next up')
  expect(chatGroupName('   ')).toBeNull()
  expect(chatGroupName('x'.repeat(81))).toBeNull()
})

it('takes one or two letters or an emoji as an icon', () => {
  expect(chatGroupIcon('ab')).toBe('AB')
  expect(chatGroupIcon('🧑‍🚀')).toBe('🧑‍🚀')
  expect(chatGroupIcon(' ')).toBeUndefined()
  for (const text of ['abc', 'a b', '<a'])
    expect(chatGroupIcon(text)).toBeNull()
})

describe('moving a group', () => {
  const three = [group('a', 0), group('b', 1), group('c', 2)]

  it('writes one place, wherever it goes', () => {
    expect(moved(three, 'c', 'a', 'before')).toEqual({
      order: ['c', 'a', 'b'],
      writes: 1,
    })
    expect(moved(three, 'a', 'b', 'after')).toEqual({
      order: ['b', 'a', 'c'],
      writes: 1,
    })
    expect(moved(three, 'a', 'c', 'after').order).toEqual(['b', 'c', 'a'])
  })

  it('writes nothing for the place it has, or a group that is gone', () => {
    expect(moved(three, 'a', 'b', 'before').writes).toBe(0)
    expect(moved(three, 'a', 'gone', 'before').writes).toBe(0)
  })

  it('makes room when two neighbours have none between them', () => {
    const tight = [group('a', 1), group('b', 1), group('c', 9)]
    expect(moved(tight, 'c', 'b', 'before').order).toEqual(['a', 'c', 'b'])
  })
})

it('says why the engine refused without its ids', () => {
  const refused = (code: string, message: string) =>
    groupErrorText({ code: `session/${code}`, message })
  expect(refused('conflict', 'group grp_1 is at revision 3')).toBe(
    'it was changed on another device meanwhile',
  )
  expect(refused('not_found', 'grp_1')).toBe('it is not there any more')
  expect(
    refused('invalid_request', 'there is a group with this name: grp_1'),
  ).toBe('there is already a group with this name')
  expect(groupErrorText(new Error('offline'))).toBe('offline')
})
