import { describe, expect, it } from 'vitest'
import { AGENT_STARTERS, applyStarter, instructionsAreStock, matchedStarter } from './agent-starters'
import { frontmatterBody, readFrontmatterField } from './frontmatter'

const NEW_TEMPLATE = '---\nname: \ndescription: ""\n---\n\n'

describe('agent starters', () => {
  it('ship six distinct starting points with a valid icon token each', () => {
    expect(AGENT_STARTERS).toHaveLength(6)
    expect(new Set(AGENT_STARTERS.map((s) => s.id)).size).toBe(6)
    for (const starter of AGENT_STARTERS) {
      expect(['agent', 'code', 'search', 'terminal', 'database', 'test', 'review', 'docs', 'design']).toContain(
        starter.icon,
      )
      expect(starter.instructions.trim().length).toBeGreaterThan(40)
      expect(starter.description).toMatch(/^Use /)
    }
  })

  it('fill the identity fields and the instructions of a blank draft', () => {
    const starter = AGENT_STARTERS[0]
    const next = applyStarter(NEW_TEMPLATE, starter)
    expect(readFrontmatterField(next, ['name']).value).toBe(starter.name)
    expect(readFrontmatterField(next, ['description']).value).toBe(starter.description)
    expect(readFrontmatterField(next, ['icon']).value).toBe(starter.icon)
    expect(readFrontmatterField(next, ['logo']).value).toBe(starter.logo)
    expect(frontmatterBody(next).trim()).toBe(starter.instructions.trim())
    expect(matchedStarter(starter.name, starter.icon)?.id).toBe(starter.id)
  })

  it('swap one starter for another, but never overwrite instructions the author typed', () => {
    const first = applyStarter(NEW_TEMPLATE, AGENT_STARTERS[0])
    const second = applyStarter(first, AGENT_STARTERS[1])
    expect(frontmatterBody(second).trim()).toBe(AGENT_STARTERS[1].instructions.trim())

    const typed = `${first.replace(AGENT_STARTERS[0].instructions, 'My own doctrine.\n')}`
    expect(instructionsAreStock(typed)).toBe(false)
    const kept = applyStarter(typed, AGENT_STARTERS[2])
    expect(readFrontmatterField(kept, ['name']).value).toBe(AGENT_STARTERS[2].name)
    expect(frontmatterBody(kept).trim()).toBe('My own doctrine.')
  })

  it('stop matching once the author renames the agent or picks another mark', () => {
    const starter = AGENT_STARTERS[3]
    expect(matchedStarter('Something else', starter.icon)).toBeUndefined()
    expect(matchedStarter(starter.name, 'terminal')).toBeUndefined()
  })
})
