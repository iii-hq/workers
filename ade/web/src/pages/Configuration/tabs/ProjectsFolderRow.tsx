import { useRef, useState } from 'react'
import { Input } from '@/components/shadcn/input'
import { useChatSettings } from '@/hooks/use-chat-settings'
import { getDefaultBackend } from '@/lib/backend'
import { parseProjectError } from '@/lib/backend/projects'
import { errText } from '@/lib/errors'
import { SettingsRow } from '../components/primitives'
import {
  GENERAL_ANCHOR,
  PROJECTS_FOLDER_DESCRIPTION,
  PROJECTS_FOLDER_TITLE,
} from '../lib/general-settings-index'

/**
 * Settings › Chat: the folder that clones and new projects go into. The "Add
 * project" screen doesn't ask for it. Renders only on a harness that has it.
 */
export function ProjectsFolderRow() {
  const { projectsFolder, setProjectsFolder } = useChatSettings(
    getDefaultBackend().id === 'real',
  )
  const [typed, setTyped] = useState<string | null>(null)
  const [refused, setRefused] = useState<string | null>(null)
  const latest = useRef(0)
  if (projectsFolder === undefined) return null

  const save = async () => {
    const next = typed?.trim() ?? ''
    if (typed === null || next === (projectsFolder ?? '')) {
      setTyped(null)
      return
    }
    const seq = ++latest.current
    try {
      await setProjectsFolder(next || null)
      if (seq === latest.current) setTyped(null)
    } catch (error) {
      // What was typed stays, to be put right.
      if (seq === latest.current)
        setRefused(
          `Not saved: ${parseProjectError(error)?.message ?? errText(error)}`,
        )
    }
  }
  return (
    <SettingsRow
      id={GENERAL_ANCHOR.projectsFolder}
      label={PROJECTS_FOLDER_TITLE}
      description={
        refused ? (
          <span role="alert">{refused}</span>
        ) : (
          PROJECTS_FOLDER_DESCRIPTION
        )
      }
      control={
        <Input
          aria-label={PROJECTS_FOLDER_TITLE}
          className="w-full @[30rem]:w-72"
          placeholder="~"
          spellCheck={false}
          autoCapitalize="off"
          autoCorrect="off"
          value={typed ?? projectsFolder ?? ''}
          onChange={(event) => {
            latest.current += 1
            setRefused(null)
            setTyped(event.target.value)
          }}
          onBlur={() => void save()}
          onKeyDown={(event) => {
            if (event.key === 'Enter' && !event.nativeEvent.isComposing)
              void save()
          }}
        />
      }
    />
  )
}
