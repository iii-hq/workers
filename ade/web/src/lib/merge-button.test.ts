import { expect, it } from 'vitest'
import {
  autoMergeLabel,
  autoMergeWaits,
  chooseMethod,
  type MergeFacts,
  mainButton,
  methodLabel,
  queueLabel,
  refusal,
  sureLabel,
} from './merge-button'

const facts = (more: Partial<MergeFacts> = {}): MergeFacts => ({
  state: 'open',
  conflicts: false,
  checks: 'passing',
  autoMerge: false,
  misses: false,
  methods: ['squash', 'merge'],
  canMerge: true,
  canMarkReady: true,
  canTurnOnAutoMerge: true,
  ...more,
})
const button = (more?: Partial<MergeFacts>) => mainButton(facts(more))

it('has one button for each way a pull request can stand, in this order', () => {
  expect(button({ state: 'merged', conflicts: true })).toBe('merged')
  expect(button({ state: 'closed' })).toBe('closed')
  expect(button({ conflicts: true, state: 'draft' })).toBe('resolve')
  expect(button({ state: 'draft', autoMerge: true })).toBe('ready')
  expect(button({ state: 'draft', canMarkReady: false })).toBeNull()
  expect(button({ autoMerge: true, checks: 'pending' })).toBe(
    'auto-merge-is-on',
  )
  expect(button()).toBe('merge')
  expect(button({ checks: null })).toBe('merge')
})

it('offers auto-merge while something is missing, where that exists', () => {
  expect(button({ checks: 'pending' })).toBe('turn-on-auto-merge')
  expect(button({ checks: 'failing' })).toBe('turn-on-auto-merge')
  expect(button({ misses: true })).toBe('turn-on-auto-merge')
  expect(button({ checks: 'pending', canTurnOnAutoMerge: false })).toBe('merge')
  // Nobody said whether it is on: then it isn't turned on a second time.
  expect(button({ checks: 'pending', autoMerge: undefined })).toBe('merge')
})

it('offers nothing this account or this repository can’t do', () => {
  expect(button({ canMerge: false })).toBeNull()
  expect(button({ methods: [] })).toBeNull()
})

it('merges the way that was wanted last and is allowed here', () => {
  expect(chooseMethod(['squash', 'merge'], null, 'rebase', 'merge')).toBe(
    'merge',
  )
  expect(chooseMethod(['rebase'], 'squash')).toBe('rebase')
  expect(chooseMethod([])).toBe('merge')
})

it('names what auto-merge will do', () => {
  expect(autoMergeLabel('squash')).toBe('Auto-merge (squash and merge)')
  expect(autoMergeLabel()).toBe('Auto-merge')
  expect(autoMergeWaits('github')).toContain('goes in too')
  expect(autoMergeWaits('gitlab')).toContain('turns that off')
  expect(queueLabel(3, 'mergeable')).toBe('Queued (#3, ready to merge)')
  expect(queueLabel(1, 'awaiting_checks')).toBe('Queued (#1, awaiting checks)')
  expect(queueLabel(2)).toBe('Queued (#2)')
  expect(queueLabel()).toBe('In the merge queue')
})

it('asks with what goes in, how, and where', () => {
  const merging = { commit: 'aaaaaaaaa', base: 'main', provider: 'gitlab' }
  const sure = (method: string, methodName?: string) =>
    sureLabel('merge', { ...merging, method, methodName })
  expect(sure('squash')).toBe('Squash aaaaaaa into main?')
  expect(sure('semi-linear', 'Rebase, then merge')).toBe(
    'Rebase, then merge: aaaaaaa into main?',
  )
  expect(methodLabel('semi-linear', 'Rebase, then merge')).toBe(
    'Rebase, then merge',
  )
  // A push turns it off there, so the commit is what goes in.
  expect(
    sureLabel('turn-on-auto-merge', { ...merging, method: 'squash' }),
  ).toBe('Auto-squash aaaaaaa into main?')
})

it('passes on the service’s reason, or says what to look at', () => {
  const reason = 'At least 1 approving review is required.'
  expect(refusal('merge', reason)).toBe(reason)
  const called = 'github::pr::merge: gh exited 1:'
  expect(refusal('merge', `${called} ${reason}`)).toBe(reason)
  for (const nothing of [
    '',
    'gh exited 1',
    called,
    'GitHub CLI command failed.',
  ])
    expect(refusal('merge', nothing)).toContain('Check that you have write')
  expect(refusal('merge', 'x'.repeat(900))).toHaveLength(320)
})
