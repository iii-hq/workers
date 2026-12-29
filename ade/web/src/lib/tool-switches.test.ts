import { describe, expect, it } from 'vitest'
import type { SkillEntry } from '@/lib/backend/directory-prompts'
import { parseHarnessCatalog } from '@/lib/harnesses'
import {
  draftPatches,
  filterToolRows,
  offLevel,
  parseToolSwitches,
  placesLine,
  projectToolsText,
  skillName,
  stillOnText,
  switchOf,
  type ToolDraft,
  toolRows,
  toolsRowText,
  whoObeys,
} from './tool-switches'

const NONE = parseToolSwitches(null)

function skill(id: string, extra: Partial<SkillEntry> = {}): SkillEntry {
  return {
    id,
    title: '',
    description: '',
    modified_at: '',
    disable_model_invocation: false,
    ...extra,
  }
}

describe('parseToolSwitches', () => {
  it('reads both kinds, a value it cannot tell as off', () => {
    expect(
      parseToolSwitches({
        skills: { review: false, release: true, odd: 'yes' },
        servers: null,
      }),
    ).toEqual({
      skills: { review: false, release: true, odd: false },
      servers: {},
    })
    expect(NONE).toEqual({ skills: {}, servers: {} })
  })

  it('takes of two spellings the one the harness takes', () => {
    const both = parseToolSwitches({ skills: { review: true, Review: false } })
    expect(both.skills).toEqual({ review: true })
  })

  it('finds a switch whatever its capitals', () => {
    const switches = parseToolSwitches({ servers: { Linear: false } })
    expect(switchOf(switches, 'servers', ' linear')).toBe(false)
    expect(switchOf(switches, 'skills', 'linear')).toBeUndefined()
  })
})

describe('offLevel', () => {
  it("goes by the project's switch, then by the general one", () => {
    const general = parseToolSwitches({ skills: { review: false } })
    const project = parseToolSwitches({
      skills: { Review: true, release: false },
    })
    const level = (name: string, own: typeof project | null) =>
      offLevel(own, general, 'skills', name)
    expect(level('review', project)).toBeNull()
    expect(level('Release', project)).toBe('project')
    expect(level('review', NONE)).toBe('general')
    expect(level('review', null)).toBe('general')
    expect(level('other', project)).toBeNull()
  })
})

describe('skillName', () => {
  it("is the directory's, else the id's last part, as the harness reads it", () => {
    expect(skillName({ id: 'iii/base/review', name: 'code-review' })).toBe(
      'code-review',
    )
    expect(skillName({ id: 'iii/base/review' })).toBe('review')
    expect(skillName({ id: 'sandbox/index' })).toBe('sandbox')
  })
})

describe('toolRows', () => {
  it('makes one row of two skills under one name, and names both places', () => {
    const rows = toolRows(
      'skills',
      [
        skill('iii/base/review', {
          name: 'review',
          title: 'Review a change',
          description: 'Reads the diff.',
          source: { kind: 'kit', kit: 'iii/base' },
        }),
        skill('review', { name: 'Review', source: { kind: 'global' } }),
      ],
      NONE,
    )
    expect(rows).toHaveLength(1)
    expect(rows[0]).toMatchObject({
      name: 'review',
      title: 'Review a change',
      description: 'Reads the diff.',
      installed: true,
    })
    expect(placesLine(rows[0])).toBe(
      'From the kit iii/base and your home folder',
    )
  })

  it('tells two copies in one place apart by their ids', () => {
    const source = { kind: 'global' } as const
    const [row] = toolRows(
      'skills',
      [skill('a/review', { source }), skill('b/review', { source })],
      NONE,
    )
    expect(placesLine(row)).toBe(
      'From your home folder (a/review) and your home folder (b/review)',
    )
    // An older directory doesn't say where they come from.
    const [old] = toolRows(
      'skills',
      [skill('a/review'), skill('b/review')],
      NONE,
    )
    expect(placesLine(old)).toBe('From a/review and b/review')
  })

  it("puts the person's own before the kits' and the workers'", () => {
    const rows = toolRows(
      'skills',
      [
        skill('a', { source: { kind: 'worker', worker: 'sandbox' } }),
        skill('b', { source: { kind: 'kit', kit: 'iii/base' } }),
        skill('c', { source: { kind: 'global' } }),
      ],
      NONE,
    )
    expect(rows.map((row) => row.name)).toEqual(['c', 'b', 'a'])
  })

  it('says when agents are never told of a skill', () => {
    const [row] = toolRows(
      'skills',
      [skill('release', { disable_model_invocation: true })],
      NONE,
    )
    expect(row.note).toBe('Agents are never told of it. You can still pick it.')
  })

  it('keeps a switched name that is gone, and guesses nothing unread', () => {
    const switched = parseToolSwitches({ skills: { Old: false, a: false } })
    const read = toolRows('skills', [skill('a')], switched)
    expect(read.map((row) => [row.name, row.installed])).toEqual([
      ['Old', false],
      ['a', true],
    ])
    const unread = toolRows('skills', null, switched)
    expect(unread.map((row) => row.installed)).toEqual([null, null])
  })

  it('keeps a name switched on again only while its list is unread', () => {
    const switched = parseToolSwitches({ skills: { b: false } })
    const names = (listed: SkillEntry[] | null) =>
      toolRows('skills', listed, switched, ['c', 'B', 'a']).map((r) => r.name)
    expect(names(null)).toEqual(['a', 'b', 'c'])
    expect(names([])).toEqual(['b'])
  })

  it('shows a server with its address, and one turned off for all of iii', () => {
    const [row] = toolRows(
      'servers',
      [
        {
          name: 'linear',
          title: 'Linear',
          target: 'https://mcp.linear.app/mcp',
          disabled: true,
        },
      ],
      NONE,
    )
    expect(placesLine(row)).toBe('https://mcp.linear.app/mcp')
    expect(row.turnedOff).toBe(true)
  })

  it('is searched by name, words and place', () => {
    const rows = toolRows(
      'skills',
      [
        skill('review', {
          description: 'Reads the diff.',
          source: { kind: 'kit', kit: 'iii/base' },
        }),
        skill('release'),
      ],
      NONE,
    )
    const names = (query: string) =>
      filterToolRows(rows, query).map((row) => row.name)
    expect(names('')).toHaveLength(2)
    expect(names('DIFF base')).toEqual(['review'])
    expect(names('rele')).toEqual(['release'])
  })
})

describe("a project's draft", () => {
  const stored = parseToolSwitches({
    skills: { Review: false },
    servers: { linear: true },
  })
  const draft: ToolDraft = {
    'skills:review': { kind: 'skills', name: 'review', choice: 'off' },
    'skills:release': { kind: 'skills', name: 'release', choice: 'on' },
    'servers:linear': { kind: 'servers', name: 'linear', choice: 'only' },
    'servers:files': { kind: 'servers', name: 'files', choice: 'inherit' },
  }

  it('sends every chosen name, and "only" to the settings too', () => {
    expect(draftPatches(draft)).toEqual({
      project: {
        skills: { review: false, release: true },
        servers: { linear: true, files: null },
      },
      general: { servers: { linear: false } },
    })
    expect(draftPatches({})).toEqual({})
  })

  it('counts what will differ', () => {
    expect(projectToolsText(NONE, {})).toBe('Same as everywhere.')
    expect(projectToolsText(stored, draft)).toBe(
      '2 skills and 1 MCP server have their own switch here.',
    )
  })

  it('names what is still on everywhere', () => {
    expect(
      stillOnText(
        { skills: { a: false }, servers: { b: false } },
        'The disk is full.',
      ),
    ).toBe(
      'The project is saved. Still on everywhere: “a” and “b”. The disk is full.',
    )
    // No answer in time: it may have worked.
    expect(stillOnText({ servers: { b: false } }, null)).toBe(
      "The project is saved. It isn't certain that “b” is off everywhere else.",
    )
  })
})

// Prevents: the page says a skill is off while an agent still uses it.
it('names the agents that do not go by the switches', () => {
  const agent = (name: string, off: boolean, state = 'ready') => ({
    id: name.toLowerCase(),
    name,
    state,
    capabilities: { tools_off: off },
  })
  const says = (...agents: object[]) =>
    whoObeys(parseHarnessCatalog({ harnesses: [{ id: 'iii' }, ...agents] }))
  expect(says()).toBeNull()
  expect(says(agent('Gemini', false, 'install'))).toBeNull()
  expect(says(agent('Codex', true))).toBe('Every agent here goes by this.')
  expect(says(agent('Codex', true), agent('Kiro', false, 'sign_in'))).toBe(
    "Kiro doesn't go by this yet.",
  )
  const many = ['A', 'B', 'C', 'D', 'E'].map((name) => agent(name, false))
  expect(says(...many)).toBe("A, B, C, and 2 more don't go by this yet.")
})

describe('toolsRowText', () => {
  it('counts what is off', () => {
    expect(toolsRowText(NONE)).toBe('Nothing is off in every project.')
    expect(
      toolsRowText(
        parseToolSwitches({
          skills: { a: false, b: false },
          servers: { linear: false },
        }),
      ),
    ).toBe('Off: 2 skills and 1 MCP server.')
  })
})
