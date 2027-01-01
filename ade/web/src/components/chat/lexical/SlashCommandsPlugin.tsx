import {
  LexicalTypeaheadMenuPlugin,
  MenuOption,
} from '@lexical/react/LexicalTypeaheadMenuPlugin'
import {
  $createTextNode,
  COMMAND_PRIORITY_NORMAL,
  type LexicalEditor,
  type TextNode,
} from 'lexical'
import {
  type RefObject,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { createPortal } from 'react-dom'
import { listSkills } from '@/lib/backend/directory-prompts'
import {
  DEFAULT_HARNESS_ID,
  getHarnessCatalog,
  harnessEntry,
} from '@/lib/harnesses'
import { getIiiClient } from '@/lib/iii-client'
import {
  COMPACT_COMMAND,
  fetchHarnessCommands,
  fuzzyFilterSlash,
  mergeSlashEntries,
  SECRET_COMMAND,
  SLASH_COMMANDS,
  type SlashCommand,
  setDynamicSlashEntries,
  slashCommandLabel,
} from '@/lib/slash-commands'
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
  /** The chat's harness: one other than iii lists its own commands instead of the skills. */
  harness?: string
  /** Opens "Add a secret"; absent, `/secret` isn't offered. */
  onAddSecret?: () => void
}

/* `/` after a start-of-line, whitespace or `(` — the same boundary as `@`
   — so a command can be picked mid-sentence while "either/or" never fires.
 The query is a plain slug or the `/skill:<id>` form (ids are
   `/`-separated paths); a bare second `/` ("/home/…") disarms the palette
 at once instead of shadowing a typed path. */
const SLASH_PATTERN = /(^|\s|\()(\/(skill:[\w./-]*|[\w-]*))$/
/* Another harness's agent names its commands with `:` and `.`
 (`plugin:cmd`, `mcp:server:prompt`). */
const AGENT_SLASH_PATTERN = /(^|\s|\()(\/[\w.:-]*)$/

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

export function SlashCommandsPlugin({
  menuOpenRef,
  frameRef,
  compact = true,
  harness,
  onAddSecret,
}: SlashCommandsPluginProps = {}) {
  const [query, setQuery] = useState<string | null>(null)
  const offersSecret = onAddSecret !== undefined
  const onAddSecretRef = useRef(onAddSecret)
  onAddSecretRef.current = onAddSecret

  /* Directory-backed skills, or another harness's own commands, refetched
 on EVERY open. Only the skills go to the module registry that gates
 submit-time expansion: every composer shares it, and a harness's
 commands are plain text that never expands. A failed or absent source
 degrades to built-ins only. */
  const own = harness && harness !== DEFAULT_HARNESS_ID ? harness : null
  const ownRef = useRef(own)
  ownRef.current = own
  const [dynamic, setDynamic] = useState<SlashCommand[] | null>(null)
  // The list a switch of harness left behind is another agent's.
  // biome-ignore lint/correctness/useExhaustiveDependencies: clears on a change of source only.
  useEffect(() => setDynamic(null), [own])
  /* The source being fetched (null: the skills), so a switch of harness
 starts its own fetch. */
  const loadingRef = useRef<string | null | undefined>(undefined)
  const loadDynamic = useCallback(async () => {
    const from = ownRef.current
    if (loadingRef.current === from) return
    loadingRef.current = from
    try {
      const entries = from
        ? await fetchHarnessCommands(from).catch(() => [])
        : (await listSkills(await getIiiClient()).catch(() => [])).map((s) => ({
            command: `/skill:${s.id}`,
            description: s.description || s.title,
          }))
      if (ownRef.current !== from) return
      setDynamic(entries)
      if (!from) setDynamicSlashEntries(entries)
    } catch {
      /* No client: keep whatever list the last open produced. */
    } finally {
      if (loadingRef.current === from) loadingRef.current = undefined
    }
  }, [])

  const options = useMemo(
    () =>
      fuzzyFilterSlash(
        query ?? '',
        // Built-ins go first, so a harness's own `/compact` shows when iii's is not offered.
        mergeSlashEntries(dynamic ?? [], [
          ...SLASH_COMMANDS.filter(
            (entry) => compact || entry.command !== COMPACT_COMMAND,
          ),
          ...(offersSecret ? [SECRET_COMMAND] : []),
        ]),
      ).map((entry) => new SlashCommandOption(entry)),
    [query, dynamic, compact, offersSecret],
  )

  /* What the menu lists, as its 14px title: the skills on iii, another
 harness's own commands there, built-ins only until the list lands. */
  const title = own
    ? `${harnessEntry(getHarnessCatalog(), own).name} commands`
    : dynamic?.length
      ? 'Skills'
      : 'Commands'

  /* The trigger fires on any `/slug`, so the typeahead counts as open on
 text that matches nothing ("hello /foo"). Only a menu that actually
 shows options may claim Enter — otherwise the message could never be
 sent — so the flag follows the option count, not the trigger. A list
 that fills in after the fetch lands flips it on without a keystroke.
 Written only while this menu is open, so a fetch landing late never
 clears another menu's claim. */
  const openRef = useRef(false)
  useEffect(() => {
    if (menuOpenRef && openRef.current) {
      menuOpenRef.current = options.length > 0
    }
  }, [options, menuOpenRef])

  const release = () => {
    openRef.current = false
    if (menuOpenRef) menuOpenRef.current = false
  }

  /* The typeahead plugin wraps this callback in editor.update() and passes us
 the TextNode currently holding "/<query>". We replace it with the command
 pill and append a trailing space so the caret lands cleanly after it. */
  const onSelectOption = useCallback(
    (
      option: SlashCommandOption,
      textNodeContainingQuery: TextNode | null,
      closeMenu: () => void,
    ) => {
      if (option.entry.opens) {
        textNodeContainingQuery?.remove()
        onAddSecretRef.current?.()
      } else if (textNodeContainingQuery && option.entry.text) {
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
        // Typed on before the menu was drawn: the plugin calls no `onClose`,
        // and Enter would do nothing from then on.
        if (next === null && openRef.current) release()
      }}
      onSelectOption={onSelectOption}
      onOpen={() => {
        openRef.current = true
        if (menuOpenRef) menuOpenRef.current = options.length > 0
        void loadDynamic()
      }}
      onClose={release}
      triggerFn={own ? agentSlashTriggerFn : slashTriggerFn}
      // NORMAL so the typeahead consumes Enter before the composer's send,
      // which listens at the front of LOW.
      commandPriority={COMMAND_PRIORITY_NORMAL}
      menuRenderFn={(anchorElementRef, props) => {
        if (!anchorElementRef.current || options.length === 0) return null
        return createPortal(
          <FlipMenu
            anchorEl={anchorElementRef.current}
            frameEl={frameRef?.current ?? null}
            title={title}
            titleMeta={options.length}
            rowSize="md"
            options={options}
            selectedIndex={props.selectedIndex}
            selectOptionAndCleanUp={props.selectOptionAndCleanUp}
            setHighlightedIndex={props.setHighlightedIndex}
            getOptionKey={(opt) => opt.entry.command}
            renderOption={(opt) => (
              <SlashRow
                name={slashCommandLabel(opt.entry.command)}
                detail={opt.entry.description}
              />
            )}
          />,
          anchorElementRef.current,
        )
      }}
    />
  )
}
