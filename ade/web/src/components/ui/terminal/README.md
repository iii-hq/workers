# Shared terminal

One terminal for the places iii shows one, on the Ghostty VT engine
(libghostty). The IDE and the window where an agent signs in use it; the pages
of Claude Code and pi follow. tmux keeps its own xterm with WebGL: it repaints
whole screens all the time, and with a graphics chip that is 2.7 ms of work for
a full pane there against 15.3 ms here (macOS runner, December 2026).

- `SharedTerminal.tsx` is the component: it starts the engine, keeps output that
  arrives before it, follows the app's theme, and falls back to xterm.
- `backend.ts` is what the component drives; the engine's surface and
  `xterm-fallback.ts` both implement it.
- `src/` is T3 Code's adapter, kept close to the original so that its fixes can
  be merged in. [PROVENANCE.md](PROVENANCE.md) says from which commit and what
  differs. `vendor/` holds the engine and the symbols font, [NOTICE](NOTICE)
  their licences; `ade/web/notice.ts` puts both into `/NOTICE.txt`.

Worker pages get it as `components.SharedTerminal` from `@iii-dev/console-ui`. It
is undefined on a console from before it, so a page keeps its own terminal for
that case (`ide/ui/src/page/terminal-view.ts`).

## When it loads

`ade/web/src/lib/console-api.ts` registers it with `lazy()`: the code comes with
the first terminal that is shown, the WebAssembly with its mount. Never import it
statically from a module that is always loaded.

## When the engine breaks

An error while output is written or the screen is cleared ends the terminal: the
component throws while rendering, and the page's error boundary takes over (the
IDE replays the shell on its own xterm). An error while drawing isn't noticed: the
picture stands still until the next write runs into it.

## Whose key it is

The console's shortcuts with ⌘ and Ctrl+/ (`console-keys.ts`) and the page's
(`pageShortcuts`) leave the terminal. It keeps copy, select all and paging through
the scrollback. The rest goes to the program.

## On a phone

While the terminal has the focus on a touch screen, `TouchKeys.tsx` shows the keys
its keyboard lacks. The list is in `touch-keys.ts`. A key goes to the backend
(`press`), which knows how the program wants it, for example an arrow in vim.
Some keyboards hold a word back until it is finished: `commit` sends it first, or a
key would overtake it. Ctrl and Alt are for the next key, or the next typed
character. A word stays a word, so ^C has a key of its own. There is no Paste among
them, because the clipboard is never read. The browser's own paste works.

## What a program in the terminal cannot do

Stricter than T3, and to be kept when `src/` is brought up to date:

- **Links** open only on the user's click. Addresses only as http or https
  (`openableLink` in `SharedTerminal.tsx`). File paths and `file:` links go to the
  page that has the terminal and never to the browser, and only when it gives
  `files`. It is asked whether a file is there for a path under the pointer or
  clicked, not for one that only stands in the output (`file-links.ts`). A link
  opens on the first click, so a double click opens it too; dragging marks its
  text. The xterm fallback opens addresses only.
- **The clipboard** is never read. T3's `surface.ts` calls
  `navigator.clipboard.readText` on the paste shortcut; that block is taken out.
  Paste is the browser's own paste event. OSC 52 neither reads nor writes.
