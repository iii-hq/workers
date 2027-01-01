/** What a press on a choice does to a question, shown before the worker has it. */

import type { PersonRef, Question } from './api'

export interface Press {
  option: number
  on: boolean
  /** With `count`: how many. */
  number?: number
}

export const MOST = 999
export const between = (number: number) => Math.min(MOST, Math.max(1, Math.round(number) || 1))

const has = (question: Question) => question.options.some((option) => option.mine)

/** The question once the person chose, or took it back. */
export function pressed(question: Question, me: PersonRef, { option: at, on, number }: Press): Question {
  if (!question.options[at]) return question
  const options = question.options.map((option, i) => {
    // Of a question with one answer the other one is let go.
    const mine = i === at ? on : option.mine && (question.several || !on)
    const my_number = question.count && mine ? (i === at ? (number ?? option.my_number ?? 1) : option.my_number) : null
    const people = option.people.filter((p) => p.name !== me.name)
    return {
      ...option,
      mine,
      my_number,
      people: mine ? (option.mine ? option.people : [...people, me]) : people,
      total: question.count ? option.total - (option.my_number ?? 0) + (my_number ?? 0) : option.total,
    }
  })
  const next = { ...question, options }
  return {
    ...next,
    waiting: has(next) ? question.waiting.filter((p) => p.name !== me.name) : question.waiting,
    answered: question.answered + Number(has(next)) - Number(has(question)),
  }
}

/** Whether the words of one need more room than a small tile has. */
export const isLong = (option: string) => option.length > 24 || option.split(/\s+/).some((word) => word.length > 9)
