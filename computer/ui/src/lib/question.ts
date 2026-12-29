import type { Picture, Receiver } from './receivers'

/** Where a SnapShot goes: into the chat's draft, to a worker, or nowhere. */
export type Choice = 'chat' | Receiver | 'away'

/** Asked on the page that has it, while there is a worker that would take it. */
export interface Question {
  id: string
  picture: Picture
  receivers: Receiver[]
  /** Under way to the choice just made. */
  busy: boolean
  problem: string | null
  choose(choice: Choice): void
}

let questions: readonly Question[] = []
const listeners = new Set<() => void>()

export const openQuestions = () => questions
export function subscribeQuestions(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

function set(next: readonly Question[]) {
  questions = next
  for (const listener of listeners) listener()
}

/** Ask, or change what is asked: one question for each SnapShot. */
export function ask(question: Question): void {
  const known = questions.some((q) => q.id === question.id)
  set(known ? questions.map((q) => (q.id === question.id ? question : q)) : [...questions, question])
}

export function answered(id: string): void {
  if (questions.some((q) => q.id === id)) set(questions.filter((q) => q.id !== id))
}
