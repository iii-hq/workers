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
import { FlipMenu } from './FlipMenu'
import { SlashRow } from './MentionRow'
import { $createSlashCommandNode } from './SlashCommandNode'

class SlashCommandOption extends MenuOption {
  entry: SlashCommand
  constructor(entry: SlashCommand) {
    super(entry.command)
    this.entry = entry
  }
}

interface SlashCommandsPluginProps {
  /** True while the menu shows options, so the composer's Enter and arrow
 handlers yield those keys to the typeahead. */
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

/**
 * Keeps the highlight on its row when a list that lands late moves it, so
 * Enter picks what the person was looking at.
 */
function useSteadyHighlight(
  options: SlashCommandOption[],
  query: string | null,
  selected: number | null,
  highlight: (index: number) => void,
) {
  const last = useRef<{
    options: SlashCommandOption[]
    query: string | null
    command: string | undefined
  } | null>(null)
  useLayoutEffect(() => {
    const before = last.current
    const moved =
      before && before.query === query && before.options !== options
        ? options.findIndex((o) => o.entry.command === before.command)
        : -1
    const at = moved >= 0 ? moved : selected
    last.current = {
      options,
      query,
      command: at === null ? undefined : options[at]?.entry.command,
    }
    if (moved >= 0 && moved !== selected) highlight(moved)
  }, [options, query, selected, highlight])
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

  /* The trigger fires on any `/slug`, so the typeahead counts as open on
 text that matches nothing ("hello /foo"). Only a menu that actually
 shows options may claim Enter — otherwise the message could never be
 sent — so the flag follows the option count, not the trigger. A list
 that fills in after the fetch lands flips it on without a keystroke.
 Written only while this menu is open, so a fetch landing late never
 clears another menu's claim. */
  const openRef = useRef(false)
  // The chat moved to another harness under the open menu.
  useEffect(() => {
    if (openRef.current) refresh()
  }, [refresh])
  useEffect(() => {
    if (menuOpenRef && openRef.current) {
      menuOpenRef.current = options.length > 0
    }
  }, [options, menuOpenRef])

  /* The typeahead plugin wraps this callback in editor.update() and passes us
 the TextNode currently holding "/<query>". We replace it with the command
 pill and append a trailing space so the caret lands cleanly after it. */
  const onSelectOption = useCallback(
    (
      option: SlashCommandOption,
      textNodeContainingQuery: TextNode | null,
      closeMenu: () => void,
    ) => {
      if (option.entry.disabled) return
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
    [],
  )

  return (
    <LexicalTypeaheadMenuPlugin<SlashCommandOption>
      options={options}
      onQueryChange={(next) => {
        setQuery(next)
        if (next !== null) setLeads($slashLeads())
      }}
      onSelectOption={onSelectOption}
      onOpen={() => {
        openRef.current = true
        if (menuOpenRef) menuOpenRef.current = options.length > 0
        refresh()
      }}
      onClose={() => {
        openRef.current = false
        if (menuOpenRef) menuOpenRef.current = false
      }}
      triggerFn={other ? agentSlashTriggerFn : slashTriggerFn}
      // NORMAL so the typeahead consumes Enter before the composer's send,
      // which listens at the front of LOW.
      commandPriority={COMMAND_PRIORITY_NORMAL}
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
                : null)
            }
            options={options}
            selectedIndex={props.selectedIndex}
            selectOptionAndCleanUp={props.selectOptionAndCleanUp}
            setHighlightedIndex={props.setHighlightedIndex}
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
  selectedIndex,
  setHighlightedIndex,
  ...menu
}: {
  anchorEl: HTMLElement
  frameEl: HTMLElement | null
  query: string | null
  note: string | null
  options: SlashCommandOption[]
  selectedIndex: number | null
  selectOptionAndCleanUp: (option: SlashCommandOption) => void
  setHighlightedIndex: (index: number) => void
}) {
  useSteadyHighlight(options, query, selectedIndex, setHighlightedIndex)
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
