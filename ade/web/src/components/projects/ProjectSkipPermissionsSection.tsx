import { type Ref, useId } from 'react'
import { SkipFlagText } from '@/components/chat/SkipFlagText'
import { useConfirm } from '@/components/ui/ConfirmDialog'
import {
  CONFIRM_CANCEL,
  CONFIRM_SKIP,
  CONFIRM_TITLE,
  choiceLabel,
  confirmBody,
  SECTION_HELP,
  SECTION_TITLE,
  type SkipPermissionsMode,
} from '@/lib/skip-permissions'
import { ProjectSegments } from './ProjectSegments'

const MODES: readonly SkipPermissionsMode[] = ['inherit', 'on', 'off']

/**
 * The project dialog's "Permission prompts" (claude-code-skip-permissions
 * §5), beside the Claude Code account: follow the global switch ("Default
 * (Ask)" or "Default (Skip)", naming what it is now), always skip, or always
 * ask. Choosing Skip asks first, with the global switch's confirmation
 * scoped to this project; Default and Ask never ask (the person already
 * confirmed the global switch). The dialog keeps the draft and sends it with
 * `harness::projects::create|update` (`skip_permissions: {mode}`).
 */
export function ProjectSkipPermissionsSection({
  mode,
  onModeChange,
  globalSkip,
  error,
  choiceRef,
}: {
  mode: SkipPermissionsMode
  onModeChange: (next: SkipPermissionsMode) => void
  /** The global switch (`claude_code.skip_permissions`), for the Default label. */
  globalSkip: boolean
  error?: string
  /** The checked choice, for the dialog opened on this section. */
  choiceRef?: Ref<HTMLInputElement>
}) {
  const ids = useId()
  const { confirm, dialog } = useConfirm()
  const choose = (next: SkipPermissionsMode) => {
    if (next !== 'on') {
      onModeChange(next)
      return
    }
    void confirm({
      title: CONFIRM_TITLE,
      description: confirmBody('project'),
      confirmLabel: CONFIRM_SKIP,
      cancelLabel: CONFIRM_CANCEL,
      tone: 'danger',
    }).then((yes) => {
      if (yes) onModeChange('on')
    })
  }
  return (
    <fieldset
      data-project-skip-permissions=""
      aria-describedby={error ? `${ids}-hint ${ids}-error` : `${ids}-hint`}
      className="flex min-w-0 flex-col gap-2"
    >
      <legend className="mb-2 text-sm font-medium text-ink">
        {SECTION_TITLE}
      </legend>
      <ProjectSegments
        wrap
        name={`${ids}-mode`}
        idPrefix={ids}
        segments={MODES.map((value) => ({
          value,
          label: choiceLabel(value, globalSkip),
        }))}
        value={mode}
        onChange={choose}
        choiceRef={choiceRef}
      />
      {error ? (
        <p id={`${ids}-error`} role="alert" className="text-xs text-alert">
          {error}
        </p>
      ) : null}
      <p id={`${ids}-hint`} className="text-xs leading-5 text-ink-faint">
        <SkipFlagText text={SECTION_HELP} />
      </p>
      {dialog}
    </fieldset>
  )
}
