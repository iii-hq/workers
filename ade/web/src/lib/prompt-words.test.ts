import { describe, expect, it } from 'vitest'
import type { ProviderOptionDescriptor } from '@/components/chat/model-picker/lib/types'
import {
  prefixIn,
  promptPrefix,
  promptWordsOf,
  readPrompt,
} from './prompt-words'

const WORDS = ['ultrathink']
const at = (text: string, words: readonly string[] = WORDS) =>
  readPrompt(text, words).state.at

// Prevents: the level lights up for a word the agent does not take for one.
describe('where a word counts', () => {
  it.each([
    ['ultrathink about it', 'body'],
    ['please ULTRAthink, now', 'body'],
    ['(ultrathink)', 'body'],
    ["don't ultrathink", 'body'],
    ['ultrathinking', 'none'],
    ['Multrathink', 'none'],
    ['ultrathink_mode', 'none'],
    ['ultra think', 'none'],
    ['say "ultrathink" to it', 'none'],
    ['say “ultrathink” to it', 'none'],
    ["say 'ultrathink' to it", 'none'],
    ['the `ultrathink` flag', 'none'],
    ['> ultrathink', 'none'],
    ['```\nultrathink\n```', 'none'],
    ['~~~\nultrathink', 'none'],
    ['```\ncode\n```\nultrathink', 'body'],
    ['see #file(docs/ultrathink.md)', 'none'],
    ['/skill:ultrathink go', 'none'],
    ['', 'none'],
  ])('%j: %s', (text, expected) => {
    expect(at(text)).toBe(expected)
  })

  it('names every place, spelled as the model lists it', () => {
    const { places, state } = readPrompt('Ultrathink "ultrathink" ultrathink', [
      'ultrathink',
    ])
    expect(places).toEqual([
      { start: 0, end: 10, word: 'ultrathink' },
      { start: 24, end: 34, word: 'ultrathink' },
    ])
    expect(state).toEqual({ at: 'body', word: 'ultrathink', isCommand: false })
  })

  it('knows no word of its own', () => {
    expect(at('ultrathink', [])).toBe('none')
    expect(at('ultrathink', ['think.hard'])).toBe('none')
    // Prevents: a model's word is read as a pattern.
    expect(at('think-hard', ['think.hard'])).toBe('none')
    expect(at('think.hard', ['think.hard'])).toBe('body')
  })
})

// Prevents: a level that the person wrote into a sentence can be clicked away.
describe('in front or in the sentence', () => {
  it.each([
    ['Ultrathink:\nfix it', 'prefix'],
    ['ultrathink: fix it', 'prefix'],
    [' Ultrathink:', 'prefix'],
    ['Ultrathink:\nsay "ultrathink"', 'prefix'],
    ['Ultrathink:\nultrathink', 'body'],
    ['Ultrathink fix it', 'body'],
    ['fix it. Ultrathink:', 'body'],
  ])('%j: %s', (text, expected) => {
    expect(at(text)).toBe(expected)
  })

  it('is in the sentence where the line is no prose', () => {
    expect(readPrompt('Ultrathink: x', WORDS, false).state.at).toBe('body')
  })

  it('writes the line it finds', () => {
    const line = `${promptPrefix('ultrathink')}\n`
    expect(line).toBe('Ultrathink:\n')
    expect(prefixIn(` ${line}x`, WORDS)).toEqual({
      start: 1,
      end: 13,
      word: 'ultrathink',
    })
    expect(prefixIn('fix it', WORDS)).toBeNull()
  })
})

// Prevents: a prefix makes prose of a command, which then never runs.
it.each([
  ['/deploy now', true],
  ['/deploy.prod', true],
  [' /plugin:skill x', true],
  ['/', true],
  ['/home/me/app.ts is broken', false],
  ['run /deploy', false],
])('%j is a command: %s', (text, expected) => {
  expect(readPrompt(text, WORDS).state.isCommand).toBe(expected)
})

it('takes the words from the reasoning select', () => {
  const effort: ProviderOptionDescriptor = {
    id: 'effort',
    label: 'Reasoning',
    type: 'select',
    options: [{ id: 'high', label: 'High' }],
    promptInjectedValues: WORDS,
  }
  const other: ProviderOptionDescriptor = {
    id: 'contextWindow',
    label: 'Context window',
    type: 'select',
    options: [{ id: '1m', label: '1M' }],
  }
  expect(promptWordsOf([other, effort])).toEqual(WORDS)
  expect(promptWordsOf([other])).toEqual([])
  expect(promptWordsOf([])).toEqual([])
})
