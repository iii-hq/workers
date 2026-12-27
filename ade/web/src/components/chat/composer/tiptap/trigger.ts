import type { Node as ProseMirrorNode } from '@tiptap/pm/model'
import type { EditorState } from '@tiptap/pm/state'
import { findMentionProvider } from '@/lib/mentions/providers'
import { hashTriggerFn } from '../../lexical/FileMentionsPlugin'
import { atTriggerFn } from '../../lexical/MentionsPlugin'
import {
  agentSlashTriggerFn,
  slashTriggerFn,
} from '../../lexical/SlashCommandsPlugin'
import { isInCode } from './code-position'
import { COMPOSER_ATTACHMENT_NODE } from './nodes'
import { findSkillSign } from './skill-signs'

/**
 * The half-typed `/…`, `@…`, `#…`, `$…` or `:…` before the caret, and where it
 * sits. `skill` lists the skills, `skill-text` too, to put one's text here.
 */
export interface ComposerTrigger {
  kind: 'slash' | 'mention' | 'file' | 'skill' | 'skill-text'
  query: string
  from: number
  to: number
  /** Nothing but blanks stands before it: a `/` can be a command. */
  leads: boolean
}

/** A file travels beside the message: a command behind its chip still leads. */
const words = (leaf: ProseMirrorNode) =>
  leaf.type.name === COMPOSER_ATTACHMENT_NODE ? '' : '\uFFFC'

/**
 * Only a worker's own list is searched with spaces, `@kanban:fix the`. Behind
 * `@bob: ` the other signs still count.
 */
function findMention(line: string) {
  const match = atTriggerFn(line)
  if (!match || !/\s/.test(match.matchingString)) return match
  const [name] = match.matchingString.split(':')
  return findMentionProvider(name) ? match : null
}

export function findTrigger(
  state: EditorState,
  {
    ownCommands,
    hasFiles,
    hasPulls,
  }: { ownCommands: boolean; hasFiles: boolean; hasPulls: boolean },
): ComposerTrigger | null {
  const { selection } = state
  const { $from } = selection
  // Code is literal.
  if (!selection.empty || isInCode(state)) return null
  const line = $from.parent.textBetween(
    0,
    $from.parentOffset,
    undefined,
    '\uFFFC',
  )
  const leads =
    $from.depth === 1 &&
    $from.parent.type.name === 'paragraph' &&
    /^\s*\/\S*$/.test(
      $from.parent.textBetween(0, $from.parentOffset, '', words),
    ) &&
    state.doc.textBetween(0, $from.before(), '\n', words).trim() === ''
  const found = (
    kind: ComposerTrigger['kind'],
    match: { matchingString: string; replaceableString: string } | null,
  ) =>
    match && {
      kind,
      query: match.matchingString,
      from: $from.pos - match.replaceableString.length,
      to: $from.pos,
      leads,
    }
  const skill = findSkillSign(line)
  return (
    found(
      'slash',
      (ownCommands ? agentSlashTriggerFn : slashTriggerFn)(line),
    ) ??
    found('mention', findMention(line)) ??
    (skill && found(skill.kind, skill)) ??
    (hasFiles || hasPulls ? found('file', hashTriggerFn(line)) : null) ??
    // Alone it lists the pull requests; the space of a heading ends that.
    (hasPulls && /(?:^|\s|\()#$/.test(line)
      ? found('file', { matchingString: '', replaceableString: '#' })
      : null)
  )
}
