/** The palette around a pane's question, for tests: `App`'s own window state
 *  (`usePaletteWindow`) with a stand-in for the "Add project" page. */
import { CommandPalette } from '@/components/CommandPalette'
import { Pressable } from '@/components/ui/Pressable'
import { useKeybindings } from '@/hooks/use-keybindings'
import { usePaletteWindow } from '@/hooks/use-palette-window'
import { newChatKeys } from '@/lib/new-chat-keys'
import { useNewChatQuestion } from '@/lib/palette/new-chat-page'
import { newChatPage } from './new-chat-page'

const readInventory = async () => ({ workers: [], functions: [], error: null })
const nothing = () => {}

export function PaletteFrame() {
  const question = useNewChatQuestion()
  const { open, setOpen, page, setPage, toggle, close } = usePaletteWindow()
  useKeybindings({
    'palette.toggle': toggle,
    ...newChatKeys({ closePalette: close, openChat: nothing, covered: false }),
  })
  const exit = () => {
    if (!page?.onBack?.()) setPage(null)
  }
  return (
    <CommandPalette
      open={open}
      onClose={() => {
        question?.dismiss()
        setOpen(false)
        setPage(null)
      }}
      localEntries={[]}
      onOpenWorker={nothing}
      onOpenFunction={nothing}
      readInventory={readInventory}
      page={
        question
          ? newChatPage(question)
          : page
            ? {
                label: page.page,
                onEscape: exit,
                content: <Pressable data-page-back onClick={exit} />,
              }
            : null
      }
    />
  )
}
