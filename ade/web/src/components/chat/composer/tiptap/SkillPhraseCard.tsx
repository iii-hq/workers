import type { Editor } from '@tiptap/core'
import {
  useCallback,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from 'react'
import { Button } from '@/components/shadcn/button'
import { Popover, PopoverContent } from '@/components/shadcn/popover'
import { getSkill, type SkillEntry } from '@/lib/backend/directory-prompts'
import type { FileMentionRef } from '@/lib/file-mention-token'
import { getIiiClient } from '@/lib/iii-client'
import { useSkillPhrases } from '@/lib/skill-phrase-source'
import {
  type LitPhrase,
  litPhrases,
  pickSkill,
  skillsTakenBack,
  takeBack,
} from './skill-phrases'

/** A pointer on its way across the words opens nothing. */
const OPEN_MS = 250
/** Time to get from the words to the card. */
const CLOSE_MS = 200

const NONE: LitPhrase[] = []
const NO_SKILLS: ReadonlySet<string> = new Set()

/** What the editor's plugin knows, again after each change. */
function useEditorState<T>(
  editor: Editor | null,
  read: (state: Editor['state']) => T,
  empty: T,
): T {
  const subscribe = useCallback(
    (changed: () => void) => {
      editor?.on('transaction', changed)
      return () => {
        editor?.off('transaction', changed)
      }
    },
    [editor],
  )
  return useSyncExternalStore(
    subscribe,
    () => (editor && !editor.isDestroyed ? read(editor.state) : empty),
    () => empty,
  )
}

/** `byMeaning`: the lit words are no phrase of the skill. */
function originOf(
  { source, phrases_by }: SkillEntry,
  byMeaning: boolean,
): string {
  const from =
    source?.kind === 'kit'
      ? `From the kit ${source.kit ?? ''}`.trim()
      : source?.kind === 'worker'
        ? `From the worker ${source.worker ?? ''}`.trim()
        : source?.kind === 'local'
          ? 'From this project'
          : 'From your skills folder'
  return phrases_by === 'person' && !byMeaning ? `${from} · your phrase` : from
}

/** The skill whose file is being opened, or why it can't be. */
type Opening = { id: string; problem?: string } | null

/**
 * Opens a skill's file beside the chat; only its worker knows where that is.
 * It belongs to the message box and not to the card, which closes as soon as
 * the pointer leaves it: the file still opens then, but not once the person is
 * in another chat, and of two presses only for the last.
 */
function useSkillFile(
  openFile: ((ref: FileMentionRef) => void) | undefined,
  opened: () => void,
) {
  const [opening, setOpening] = useState<Opening>(null)
  const last = useRef(0)
  useEffect(
    () => () => {
      last.current += 1
    },
    [],
  )
  const open = async (id: string) => {
    last.current += 1
    const mine = last.current
    setOpening({ id })
    let path: string | undefined
    let problem = 'Its file could not be found.'
    try {
      path = (await getSkill(await getIiiClient(), id)).path
    } catch {
      problem = 'Its file could not be looked up. Try again.'
    }
    if (mine !== last.current) return
    setOpening(path ? null : { id, problem })
    if (!path) return
    openFile?.({ path })
    opened()
  }
  return { opening, open }
}

/**
 * What a lit phrase stands for: the skill, what it does, its file, and "Not
 * this time".
 * Opened by the pointer or a tap; the caret stays in the text. The keyboard
 * has Escape and Tab in the words themselves, and hears of them here.
 */
export function SkillPhraseCard({
  editor,
  openFile,
}: {
  editor: Editor | null
  /** Absent where the page can't open files. */
  openFile?: (ref: FileMentionRef) => void
}) {
  const lit = useEditorState(editor, litPhrases, NONE)
  const takenBack = useEditorState(editor, skillsTakenBack, NO_SKILLS)
  const { skills } = useSkillPhrases()
  const [at, setAt] = useState<number | null>(null)
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined)
  const [announced, announce] = useState('')
  const later = useCallback((next: number | null, ms: number) => {
    clearTimeout(timer.current)
    timer.current = setTimeout(() => setAt(next), ms)
  }, [])

  useEffect(() => {
    if (!editor || editor.isDestroyed) return
    const { dom } = editor.view
    const phraseAt = ({ target }: Event) => {
      const words = (target as Element | null)?.closest?.('[data-skill-phrase]')
      return words ? Number(words.getAttribute('data-skill-phrase')) : null
    }
    const over = (event: Event) => {
      const place = phraseAt(event)
      later(place, place === null ? CLOSE_MS : OPEN_MS)
    }
    const leave = () => later(null, CLOSE_MS)
    const tap = (event: Event) => {
      const place = phraseAt(event)
      if (place !== null) later(place, 0)
    }
    dom.addEventListener('mouseover', over)
    dom.addEventListener('mouseleave', leave)
    dom.addEventListener('click', tap)
    return () => {
      clearTimeout(timer.current)
      dom.removeEventListener('mouseover', over)
      dom.removeEventListener('mouseleave', leave)
      dom.removeEventListener('click', tap)
    }
  }, [editor, later])

  // Said once for each phrase, however often its words move.
  const said = useRef<string>('')
  useEffect(() => {
    const titles = lit.map(({ skills: ids, going }) => {
      const names = (going.length > 0 ? going : ids)
        .map((id) => skills.get(id)?.title ?? id)
        .join(going.length > 0 ? ' and ' : ' or ')
      return going.length > 0
        ? `Uses the skill ${names}. Escape in the words takes it back.`
        : `Can use the skill ${names}. Tab in the words takes ${ids.length > 1 ? 'one after the other' : 'it'}.`
    })
    const all = titles.join('\n')
    const news = titles.filter((title) => !said.current.includes(title))
    said.current = all
    if (news.length > 0) announce(news.join(' '))
  }, [lit, skills])

  const before = useRef(NO_SKILLS)
  useEffect(() => {
    const news = [...takenBack].filter((id) => !before.current.has(id))
    before.current = takenBack
    if (news.length === 0) return
    const names = news.map((id) => skills.get(id)?.title ?? id).join(' and ')
    announce(`Not this time: ${names}.`)
  }, [takenBack, skills])

  const file = useSkillFile(openFile, () => setAt(null))
  const phrase = lit.find((one) => one.from === at)
  // Its words are gone: the next ones at this place open nothing by themselves.
  const gone = at !== null && phrase === undefined
  useEffect(() => {
    if (gone) setAt(null)
  }, [gone])
  const words =
    phrase && editor && !editor.isDestroyed
      ? editor.view.dom.querySelector(`[data-skill-phrase="${phrase.from}"]`)
      : null
  const close = () => {
    clearTimeout(timer.current)
    setAt(null)
    editor?.view.focus()
  }
  return (
    <>
      <span role="status" className="sr-only">
        {announced}
      </span>
      <Popover
        open={words !== null}
        onOpenChange={(open) => {
          if (!open) setAt(null)
        }}
      >
        {phrase && editor && words ? (
          <PopoverContent
            side="top"
            align="start"
            anchor={words}
            initialFocus={false}
            finalFocus={false}
            aria-label="Skill"
            data-skill-phrase-card=""
            className="max-h-80 overflow-y-auto"
            onMouseEnter={() => clearTimeout(timer.current)}
            onMouseLeave={() => later(null, CLOSE_MS)}
          >
            {phrase.skills.map((id) => {
              const skill = skills.get(id)
              const goes = phrase.going.includes(id)
              return (
                <div key={id} className="flex flex-col gap-1">
                  <p className="font-medium text-ink">{skill?.title ?? id}</p>
                  {skill ? (
                    <>
                      <p className="line-clamp-4 text-ink-faint">
                        {skill.description ||
                          'No description is available for this skill.'}
                      </p>
                      <p className="text-xs text-ink-faint">
                        {originOf(skill, phrase.meant !== undefined)}
                      </p>
                      {openFile ? (
                        <Button
                          variant="outline"
                          size="sm"
                          className="self-start"
                          disabled={
                            file.opening?.id === id && !file.opening.problem
                          }
                          onClick={() => {
                            void file.open(id)
                            // The caret belongs in the words.
                            editor.view.focus()
                          }}
                        >
                          View instructions
                        </Button>
                      ) : null}
                      {file.opening?.id === id && file.opening.problem ? (
                        <p role="alert" className="text-xs text-ink-faint">
                          {file.opening.problem}
                        </p>
                      ) : null}
                    </>
                  ) : null}
                  {goes ? null : (
                    <Button
                      variant="secondary"
                      size="sm"
                      className="self-start"
                      onClick={() => {
                        pickSkill(editor.view, phrase, id)
                        close()
                      }}
                    >
                      {phrase.skills.length > 1 ? 'Use this one' : 'Use it'}
                    </Button>
                  )}
                </div>
              )
            })}
            <Button
              variant="quiet"
              size="sm"
              className="self-start"
              onClick={() => {
                takeBack(editor.view, phrase)
                close()
              }}
            >
              Not this time
            </Button>
          </PopoverContent>
        ) : null}
      </Popover>
    </>
  )
}
