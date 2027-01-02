import { useLexicalComposerContext } from '@lexical/react/LexicalComposerContext'
import {
  LexicalTypeaheadMenuPlugin,
  MenuOption,
} from '@lexical/react/LexicalTypeaheadMenuPlugin'
import {
  $createTextNode,
  $getSelection,
  $isParagraphNode,
  $isRangeSelection,
  $isTextNode,
  COMMAND_PRIORITY_NORMAL,
  type LexicalEditor,
  type LexicalNode,
  type TextNode,
} from 'lexical'
import {
  type RefObject,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { createPortal } from 'react-dom'
import { DEFAULT_HARNESS_ID } from '@/lib/harnesses'
import {
  fuzzyFilterSlash,
  type SlashCommand,
  slashCommandLabel,
} from '@/lib/slash-commands'
import { useSlashEntries } from '@/lib/slash-lists'
import { namesIt } from '@/lib/slash-search'
import { FlipMenu } from './FlipMenu'
import { SlashRow } from './MentionRow'
import { $createSlashCommandNode } from './SlashCommandNode'
import { $typedWord } from './typed-word'

class SlashCommandOption extends MenuOption {
  entry: SlashCommand
  constructor(entry: SlashCommand) {
    super(entry.command)
    this.entry = entry
  }
}

interface SlashCommandsPluginProps {
  /** True while the menu shows what was typed, so the composer's Enter yields
 to the typeahead. The arrows are the menu's own as long as it is open. */
  menuOpenRef?: React.RefObject<boolean>
  /** The composer card the menu aligns to. */
  frameRef?: RefObject<HTMLElement | null>
  /** Offer `/compact`; false when the chat's harness cannot compact (chat harnesses D10). */
  compact?: boolean
  /** The commands the page around the composer carries out itself. */
  page?: readonly SlashCommand[]
  /** The chat's harness: one other than iii lists its own commands too. */
  harness?: string
}

/* `/` after a start-of-line, whitespace or `(` — the same boundary as `@`
   — so a command can be picked mid-sentence while "either/or" never fires.
 The query is a plain slug or the `/skill:<id>` form (ids are
   `/`-separated paths); a bare second `/` ("/home/…") disarms the palette
 at once instead of shadowing a typed path. */
const SLASH_PATTERN = /(^|\s|\()(\/(skill:[\w./-]*|[\p{L}\p{M}\p{N}_:-]*))$/u
/* Another harness's agent names its commands with `:` and `.`
 (`plugin:cmd`, `mcp:server:prompt`). */
const AGENT_SLASH_PATTERN =
  /(^|\s|\()(\/(skill:[\w./-]*|[\p{L}\p{M}\p{N}_.:-]*))$/u

function triggerOf(pattern: RegExp) {
  return (text: string, _editor: LexicalEditor) => {
    const match = pattern.exec(text)
    if (!match) return null
    return {
      leadOffset: match.index + match[1].length,
      matchingString: match[2].slice(1),
      replaceableString: match[2],
    }
  }
}

export const slashTriggerFn = triggerOf(SLASH_PATTERN)
export const agentSlashTriggerFn = triggerOf(AGENT_SLASH_PATTERN)

/** Whether nothing but blanks stands before the `/` at the caret. */
function $slashLeads(): boolean {
  const selection = $getSelection()
  if (!$isRangeSelection(selection)) return false
  const { anchor } = selection
  let node: LexicalNode = anchor.getNode()
  if (!$isTextNode(node) || !$isParagraphNode(node.getTopLevelElement())) {
    return false
  }
  if (!/^\s*\/\S*$/.test(node.getTextContent().slice(0, anchor.offset))) {
    return false
  }
  for (;;) {
    const blank = node
      .getPreviousSiblings()
      .every((before) => before.getTextContent().trim() === '')
    if (!blank) return false
    const parent: LexicalNode | null = node.getParent()
    if (!parent) return true
    node = parent
  }
}

function rowOf(option: SlashCommandOption | undefined): string | undefined {
  return option?.entry.id ?? option?.entry.command
}

/**
 * Which row Enter picks. For a new word the first one, when it is `sure` to be
 * what was typed, else none until somebody moves to one. When a list lands
 * late, the row the person was looking at, wherever it is by then.
 */
function useHighlight(
  options: SlashCommandOption[],
  sure: boolean,
  query: string | null,
  selected: number | null,
  highlight: (index: number | null) => void,
  takesEnter: (taken: boolean) => void,
) {
  const last = useRef<{
    options: SlashCommandOption[]
    query: string | null
    row: string | undefined
    /** The highlighted row went away under this word: Enter picks no other. */
    gone: boolean
  } | null>(null)
  useLayoutEffect(() => {
    const before = last.current
    const same = before?.query === query ? before : null
    let at = selected
    let gone = Boolean(same?.gone) && selected === null
    if (same?.options !== options) {
      const row = same?.row
      const kept =
        row === undefined ? -1 : options.findIndex((o) => rowOf(o) === row)
      // For a bare `/` nobody has named one yet: there the first row is as good.
      gone ||= Boolean(query) && row !== undefined && kept < 0
      at = kept >= 0 ? kept : sure && !gone ? 0 : null
    }
    takesEnter(at !== null)
    last.current = {
      options,
      query,
      row: at === null ? undefined : rowOf(options[at]),
      gone,
    }
    if (at !== selected) highlight(at)
  }, [options, sure, query, selected, highlight, takesEnter])

  // Lexical names the row to a screen reader for its own arrows only.
  const [editor] = useLexicalComposerContext()
  useLayoutEffect(() => {
    const root = editor.getRootElement()
    if (selected === null || !options[selected])
      root?.removeAttribute('aria-activedescendant')
    else
      root?.setAttribute('aria-activedescendant', `typeahead-item-${selected}`)
  }, [editor, options, selected])
}

export function SlashCommandsPlugin({
  menuOpenRef,
  frameRef,
  compact = true,
  page,
  harness,
}: SlashCommandsPluginProps = {}) {
  const [query, setQuery] = useState<string | null>(null)

  // Whether the `/` starts the message; behind other words only skills count.
  const [leads, setLeads] = useState(true)
  const other = Boolean(harness && harness !== DEFAULT_HARNESS_ID)
  const triggerFn = other ? agentSlashTriggerFn : slashTriggerFn
  const { entries, note, refresh } = useSlashEntries({
    harness,
    compact,
    page,
    leads,
  })
  const options = useMemo(
    () =>
      fuzzyFilterSlash(query ?? '', entries).map(
        (entry) => new SlashCommandOption(entry),
      ),
    [query, entries],
  )
  const sure = options.length > 0 && namesIt(query ?? '', options[0].entry)

  /* The trigger fires on any `/slug`, so the typeahead counts as open on
 text that matches nothing ("hello /foo"). Only a highlighted row may claim
 Enter — otherwise the message could never be sent, or a word in it would
 turn into another — so the flag follows the highlight, not the trigger.
 Written only while this menu is open, so a fetch landing late never
 clears another menu's claim. */
  const openRef = useRef(false)
  const release = () => {
    openRef.current = false
    if (menuOpenRef) menuOpenRef.current = false
  }
  // The chat moved to another harness under the open menu.
  useEffect(() => {
    if (openRef.current) refresh()
  }, [refresh])
  const takesEnter = useCallback(
    (taken: boolean) => {
      if (menuOpenRef && openRef.current) menuOpenRef.current = taken
    },
    [menuOpenRef],
  )

  /* The typeahead plugin wraps this callback in editor.update() and passes us
 the TextNode currently holding "/<query>". We replace it with the command
 pill and append a trailing space so the caret lands cleanly after it. */
  const onSelectOption = useCallback(
    (
      option: SlashCommandOption,
      known: TextNode | null,
      closeMenu: () => void,
    ) => {
      if (option.entry.disabled) return
      const textNodeContainingQuery = $typedWord(known, triggerFn)
      const typed = textNodeContainingQuery?.getTextContent().slice(1)
      // Typed on since the menu was drawn, and this row isn't meant any more.
      if (
        typed !== undefined &&
        typed !== query &&
        !namesIt(typed, option.entry)
      ) {
        textNodeContainingQuery?.selectEnd()
        return
      }
      if (option.entry.run) {
        textNodeContainingQuery?.remove()
        closeMenu()
        // Once the editor has let go of its letters.
        queueMicrotask(option.entry.run)
        return
      }
      if (textNodeContainingQuery && option.entry.text) {
        const text = $createTextNode(`${option.entry.command} `)
        textNodeContainingQuery.replace(text)
        text.selectEnd()
      } else if (textNodeContainingQuery) {
        const command = $createSlashCommandNode(option.entry.command)
        const trailing = $createTextNode(' ')
        textNodeContainingQuery.replace(command)
        command.insertAfter(trailing)
        trailing.selectEnd()
      }
      closeMenu()
    },
    [triggerFn, query],
  )

  return (
    <LexicalTypeaheadMenuPlugin<SlashCommandOption>
      options={options}
      onQueryChange={(next) => {
        setQuery(next)
        if (next !== null) setLeads($slashLeads())
        // Typed on before the menu was drawn: the plugin calls no `onClose`,
        // and Enter would do nothing from then on.
        else if (openRef.current) release()
      }}
      onSelectOption={onSelectOption}
      onOpen={() => {
        openRef.current = true
        if (menuOpenRef) menuOpenRef.current = sure
        refresh()
      }}
      onClose={release}
      triggerFn={triggerFn}
      // NORMAL so the typeahead consumes Enter before the composer's send,
      // which listens at the front of LOW.
      commandPriority={COMMAND_PRIORITY_NORMAL}
      // `useHighlight` does it: Lexical would take the first row of any list.
      preselectFirstItem={false}
      menuRenderFn={(anchorElementRef, props) => {
        if (!anchorElementRef.current) return null
        return createPortal(
          <SlashMenu
            query={query}
            anchorEl={anchorElementRef.current}
            frameEl={frameRef?.current ?? null}
            note={
              note ??
              (options.length === 0
                ? 'No matching command. It goes out as text.'
                : sure
                  ? null
                  : 'No command of this name. It goes out as text unless you pick one.')
            }
            options={options}
            sure={sure}
            takesEnter={takesEnter}
            selectedIndex={props.selectedIndex}
            selectOptionAndCleanUp={props.selectOptionAndCleanUp}
            // A state's setter: null is no row, where Down and Up start anew.
            setHighlightedIndex={
              props.setHighlightedIndex as (index: number | null) => void
            }
          />,
          anchorElementRef.current,
        )
      }}
    />
  )
}

function SlashMenu({
  query,
  note,
  options,
  sure,
  takesEnter,
  selectedIndex,
  setHighlightedIndex,
  ...menu
}: {
  anchorEl: HTMLElement
  frameEl: HTMLElement | null
  query: string | null
  note: string | null
  options: SlashCommandOption[]
  sure: boolean
  takesEnter: (taken: boolean) => void
  selectedIndex: number | null
  selectOptionAndCleanUp: (option: SlashCommandOption) => void
  setHighlightedIndex: (index: number | null) => void
}) {
  useHighlight(
    options,
    sure,
    query,
    selectedIndex,
    setHighlightedIndex,
    takesEnter,
  )
  const listed = options.length > 0
  return (
    <FlipMenu
      {...menu}
      title={listed ? 'Commands and skills' : undefined}
      titleMeta={options.length}
      rowSize="md"
      footer={note}
      options={options}
      selectedIndex={selectedIndex}
      setHighlightedIndex={setHighlightedIndex}
      getOptionKey={(opt) => opt.entry.command}
      isDisabled={(opt) => Boolean(opt.entry.disabled)}
      renderOption={(opt) => (
        <SlashRow
          name={slashCommandLabel(opt.entry.command)}
          detail={opt.entry.disabled ?? opt.entry.description}
          origin={opt.entry.origin}
        />
      )}
    />
  )
}
