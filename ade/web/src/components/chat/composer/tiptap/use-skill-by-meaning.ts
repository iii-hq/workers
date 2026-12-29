import type { Editor } from '@tiptap/core'
import type { Transaction } from '@tiptap/pm/state'
import { useEffect } from 'react'
import {
  askMeaning,
  JUDGE_OFF,
  knownMeaning,
  loadSkillMeaningOn,
  useSkillMeaningOn,
} from '@/lib/skill-meaning-source'
import {
  loadSkillPhrasesOn,
  onSkillPhrases,
  useSkillPhrasesOn,
} from '@/lib/skill-phrase-source'
import { offerSkill, skillsHere, unlitSentences } from './skill-phrases'

const REST_MS = 1_000

/**
 * Offers a skill for a sentence that means one without a phrase of it. Each
 * time the person rests, one sentence is asked about: the nearest to the caret
 * that nobody asked about yet.
 */
export function useSkillByMeaning(
  editor: Editor | null,
  /** The judge this chat picked. */
  judge: string | undefined,
): void {
  const on = useSkillMeaningOn()
  const phrasesOn = useSkillPhrasesOn()
  const asks = on && phrasesOn && judge !== JUDGE_OFF
  useEffect(() => {
    if (!asks || !editor || editor.isDestroyed) return
    let closed = false
    let timer: ReturnType<typeof setTimeout> | undefined
    const rest = () => {
      clearTimeout(timer)
      timer = setTimeout(look, REST_MS)
    }
    /** What is known by now, and the next sentence to ask about. */
    const offer = (): string | undefined => {
      const sentences = unlitSentences(editor.state)
      const skills = skillsHere(editor.state)
      for (const sentence of sentences) {
        const skill = knownMeaning(sentence, skills, judge)
        if (skill) offerSkill(editor.view, sentence, skill)
      }
      return sentences.find(
        (one) => knownMeaning(one, skills, judge) === undefined,
      )
    }
    const look = () => {
      if (editor.isDestroyed) return
      // A change on the page would end what an input method is writing.
      if (editor.view.composing) return rest()
      const skills = skillsHere(editor.state)
      if (skills.size === 0) return
      const next = offer()
      if (next === undefined) return
      const isWanted = () =>
        !closed &&
        !editor.isDestroyed &&
        loadSkillMeaningOn() &&
        loadSkillPhrasesOn() &&
        unlitSentences(editor.state).includes(next)
      const asked = askMeaning(next, skills, judge, isWanted)
      if (!asked) return rest()
      void asked.then(() => {
        if (closed || editor.isDestroyed) return
        if (editor.view.composing) rest()
        else offer()
      })
    }
    const changed = ({ transaction }: { transaction: Transaction }) => {
      if (transaction.docChanged) rest()
    }
    editor.on('transaction', changed)
    const offList = onSkillPhrases(rest)
    return () => {
      closed = true
      offList()
      clearTimeout(timer)
      editor.off('transaction', changed)
    }
  }, [editor, asks, judge])
}
