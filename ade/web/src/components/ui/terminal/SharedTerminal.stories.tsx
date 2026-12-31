import type { Meta, StoryObj } from '@storybook/react-vite'
import { useEffect, useRef, useState } from 'react'
import { SharedTerminal, type SharedTerminalHandle } from './SharedTerminal'

const ESC = '\u001b'
const CSI = `${ESC}[`

/* One screenful that exercises what the engine, not a parser, has to get
   right: the 16 colours, 256-colour and truecolor, bold, a double-width CJK
   run, glyphs from the vendored Nerd Font, box drawing, and a live prompt to
   select, copy and paste into. `\r\n` because the PTY, not a browser, ends a
   line. */
const SAMPLE = [
  `${CSI}1mShared terminal — Ghostty VT engine${CSI}0m`,
  '',
  `${CSI}31m● red${CSI}0m  ${CSI}32m● green${CSI}0m  ${CSI}33m● yellow${CSI}0m  ${CSI}34m● blue${CSI}0m  ${CSI}35m● magenta${CSI}0m  ${CSI}36m● cyan${CSI}0m`,
  `${CSI}91m● bright${CSI}0m ${CSI}1;31mbold red${CSI}0m  ${CSI}38;5;208m256-colour (208)${CSI}0m  ${CSI}38;2;120;200;255mtruecolor rgb(120,200,255)${CSI}0m`,
  `${CSI}7m reversed ${CSI}0m  ${CSI}4munderline${CSI}0m  ${CSI}2mdim${CSI}0m  ${CSI}3mitalic${CSI}0m`,
  '',
  `wide characters:  ${CSI}1m你好世界${CSI}0m  日本語  ${CSI}36m한국어${CSI}0m  (each cell two columns)`,
  '',
  // Nerd Font glyphs from SymbolsNerdFontMono: branch, folder, check, cross,
  // github, rocket, and two powerline separators.
  `nerd font:  \uf126 main   \uf07b src   \uf00c ok   \uf00d fail   \uf09b repo   \uf135 ship`,
  `${CSI}38;2;40;44;52m${CSI}48;2;97;175;239m powerline ${CSI}0m${CSI}38;2;97;175;239m\ue0b0${CSI}0m${CSI}48;2;60;64;72m separator \uE0B1 ${CSI}0m`,
  '',
  '┌──────────────┬───────────────┐',
  '│ box drawing  │ renders sharp │',
  '├──────────────┼───────────────┤',
  '│ ╭─ rounded   │ ║ heavy  ═══  │',
  '└──────────────┴───────────────┘',
  '',
  `${CSI}32m~/src/workers${CSI}0m ${CSI}36m(main)${CSI}0m $ echo 'select me, copy with ⌘C, paste with ⌘V'`,
  'select me, copy with ⌘C, paste with ⌘V',
  `${CSI}32m~/src/workers${CSI}0m ${CSI}36m(main)${CSI}0m $ `,
].join('\r\n')

/** A box the terminal fills, so resize and selection have room. */
function Mount({ fontSize }: { fontSize?: number }) {
  const ref = useRef<SharedTerminalHandle>(null)
  const [error, setError] = useState<unknown>(null)

  useEffect(() => {
    const handle = ref.current
    if (!handle) return
    handle.resize(78, 22)
    handle.write(SAMPLE)
    handle.focus()
  }, [])

  if (error) {
    return (
      <div className="font-mono text-sm text-alert">
        terminal engine failed to start: {String(error)}
      </div>
    )
  }

  return (
    <div className="h-[460px] w-[680px] overflow-hidden rounded-md border border-line">
      <SharedTerminal ref={ref} onError={setError} fontSize={fontSize} />
    </div>
  )
}

const meta = {
  title: 'UI/SharedTerminal',
  component: SharedTerminal,
  parameters: { layout: 'padded' },
} satisfies Meta<typeof SharedTerminal>

export default meta
type Story = StoryObj<typeof meta>

// `render` supplies the terminal through `Mount`, which owns the ref and
// `onError`; the story-level `args` only satisfy the required prop's type.
const args = { onError: () => {} }

/** Colours, wide characters, Nerd Font glyphs, box drawing and a live prompt —
    the engine loads its WebAssembly on mount. */
export const Showcase: Story = { args, render: () => <Mount /> }

/** Larger cells, to check the glyph and CJK metrics hold at another size. */
export const LargerFont: Story = { args, render: () => <Mount fontSize={16} /> }
