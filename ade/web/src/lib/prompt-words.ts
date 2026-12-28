/**
 * Words in a draft that set the model's effort for one message. The words come
 * from the model's own data (`promptInjectedValues`); a model without any has
 * none, and there they are words like all others.
 *
 * The prefix and what a `/command` is come from T3 Code
 * (https://github.com/pingdotgg/t3code, commit 72387102edd), MIT License,
 * Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import { primarySelect } from '@/components/chat/model-picker/lib/model-traits'
import type { ProviderOptionDescriptor } from '@/components/chat/model-picker/lib/types'
import { findComposerTokens } from './composer-editor/tokens'
import type { TextRange } from './phrase-words'
import { quotedRanges } from './quoted-ranges'

export interface PromptState {
  /** `prefix`: only in front, where the picker writes it. */
  at: 'none' | 'prefix' | 'body'
  /** The word, spelled as the model lists it. */
  word: string | null
  /** A `/command`: behind a prefix it would be plain prose. */
  isCommand: boolean
}

/** The draft as the model picker sees it, and all it may write there. */
export interface DraftPrompt extends PromptState {
  /** Puts a word in front of the draft; `null` takes it away. */
  setPrefix: (word: string | null) => void
}

export interface PromptWord extends TextRange {
  word: string
}

const NO_WORDS: readonly string[] = []

export function promptWordsOf(
  descriptors: ReadonlyArray<ProviderOptionDescriptor>,
): readonly string[] {
  return primarySelect(descriptors)?.promptInjectedValues ?? NO_WORDS
}

const anyOf = (words: readonly string[]) =>
  words.map((word) => word.replace(/[\\^$.*+?()[\]{}|]/g, '\\$&')).join('|')

const listed = (words: readonly string[], written: string) =>
  words.find((word) => word.toLowerCase() === written.toLowerCase()) ?? written

/** The line the picker writes in front of a draft. */
export const promptPrefix = (word: string) =>
  `${word.charAt(0).toUpperCase()}${word.slice(1)}:`

/** That line in `text`, with the blanks behind it. */
export function prefixIn(
  text: string,
  words: readonly string[],
): PromptWord | null {
  if (words.length === 0) return null
  const found = new RegExp(`^(\\s*)(${anyOf(words)}):\\s*`, 'iu').exec(text)
  return found
    ? {
        start: found[1].length,
        end: found[0].length,
        word: listed(words, found[2]),
      }
    : null
}

/** Where the words count: whole ones, and not in quotes, code or tokens. */
function placesIn(text: string, words: readonly string[]): PromptWord[] {
  const part = '[\\p{L}\\p{N}\\p{M}_]'
  const whole = new RegExp(`(?<!${part})(?:${anyOf(words)})(?!${part})`, 'giu')
  let found = [...text.matchAll(whole)].map(({ 0: written, index }) => ({
    start: index,
    end: index + written.length,
    word: listed(words, written),
  }))
  if (found.length === 0) return found
  for (const ranges of [quotedRanges(text), findComposerTokens(text)]) {
    let next = 0
    found = found.filter(({ start }) => {
      while (next < ranges.length && ranges[next].end <= start) next += 1
      return next === ranges.length || ranges[next].start > start
    })
  }
  return found
}

/**
 * What the words do in a draft. `startsPlain`: it begins with a line of prose,
 * for a text whose list and heading marks are not in it.
 */
export function readPrompt(
  text: string,
  words: readonly string[],
  startsPlain = true,
): { state: PromptState; places: PromptWord[] } {
  const places = words.length > 0 ? placesIn(text, words) : []
  const isPrefix =
    places.length === 1 && startsPlain && prefixIn(text, words) !== null
  return {
    places,
    state: {
      at: places.length === 0 ? 'none' : isPrefix ? 'prefix' : 'body',
      word: places.at(-1)?.word ?? null,
      // A second slash makes it a path.
      isCommand: /^\s*\/[^\s/]*(?:\s|$)/.test(text),
    },
  }
}

/** `next`, or the state before when it says the same: React goes by identity. */
export const keepPrompt = (before: PromptState, next: PromptState) =>
  before.at === next.at &&
  before.word === next.word &&
  before.isCommand === next.isCommand
    ? before
    : next
