// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import type { PaletteEntry, PaletteLiveSearch } from '@/lib/palette/sources'
import { CommandPalette } from './CommandPalette'
import { RegistrySearch } from './RegistrySearch'

;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const readInventory = () =>
  Promise.resolve({ workers: [], functions: [], error: null })

const entries: PaletteEntry[] = [
  {
    id: 'command:chat.focus',
    kind: 'command',
    title: 'Focus message box',
    detail: 'Start typing a message',
    meta: 'Chat',
    run: () => {},
  },
  {
    id: 'page:browser',
    kind: 'page',
    title: 'Browser',
    detail: 'Browser sessions and automation.',
    meta: 'browser',
    metaMono: true,
    run: () => {},
  },
]

describe('CommandPalette row tags', () => {
  let host: HTMLDivElement
  let root: Root
  beforeEach(() => {
    host = document.createElement('div')
    document.body.append(host)
    root = createRoot(host)
  })
  afterEach(() => {
    act(() => root.unmount())
    host.remove()
  })

  it('keeps All selected and returns focus after a keyboard registry search', async () => {
    let clicked = false
    await act(async () => {
      root.render(
        <CommandPalette
          open
          onClose={() => {}}
          localEntries={entries}
          onOpenWorker={() => {}}
          onOpenFunction={() => {}}
          readInventory={readInventory}
          registryNotice={
            <RegistrySearch
              reason="missing"
              failed={false}
              searchOnce={() => {
                clicked = true
              }}
            />
          }
        />,
      )
    })
    const input = document.querySelector<HTMLInputElement>(
      '[aria-label="Search the ADE"]',
    )
    if (!input) throw new Error('missing palette input')
    act(() => {
      input.dispatchEvent(
        new KeyboardEvent('keydown', {
          key: 'Tab',
          shiftKey: true,
          bubbles: true,
          cancelable: true,
        }),
      )
    })
    const button = document.activeElement as HTMLButtonElement
    expect(clicked).toBe(false)
    expect(document.body.textContent).not.toContain(
      'Start or update III Directory',
    )
    expect(button.textContent).toBe('Search registry once')
    act(() => button.click())
    expect(clicked).toBe(true)
    expect(document.activeElement).toBe(input)
    expect(
      document.querySelector('[role="radio"][aria-checked="true"]')
        ?.textContent,
    ).toContain('All')
  })

  // Prevents: a Japanese, Chinese or Korean word finished with Enter that runs
  // the first result.
  it.each([
    ['isComposing', { isComposing: true }],
    ['keyCode 229', { keyCode: 229 }],
  ])('leaves keys marked %s to the input method', async (_, mark) => {
    const ran: string[] = []
    let closed = 0
    await act(async () => {
      root.render(
        <CommandPalette
          open
          onClose={() => {
            closed += 1
          }}
          localEntries={entries.map((entry) => ({
            ...entry,
            run: () => ran.push(entry.id),
          }))}
          onOpenWorker={() => {}}
          onOpenFunction={() => {}}
          readInventory={readInventory}
          initialQuery=">"
        />,
      )
    })
    const input = document.querySelector('[aria-label="Search the ADE"]')
    const press = (key: string, extra: KeyboardEventInit = {}) =>
      act(() => {
        const init = { key, bubbles: true, cancelable: true, ...extra }
        input?.dispatchEvent(new KeyboardEvent('keydown', init))
      })
    press('Enter', mark)
    expect([ran, closed]).toEqual([[], 0])
    press('Enter')
    expect(ran).toHaveLength(1)
  })

  // QA 2026-11-16 F11: the right-hand tag read "C…", "B…", "F." The tag's
  // own `max-w-[40%]` was a percentage of its shrink-wrapped slot — circular,
  // so it resolved to less than the word. The slot carries the 40% cap (of
  // the row) and the tag only truncates inside it.
  it('caps the tag slot at 40% of the row, not the tag at 40% of itself', async () => {
    await act(async () => {
      root.render(
        <CommandPalette
          open
          onClose={() => {}}
          localEntries={entries}
          onOpenWorker={() => {}}
          onOpenFunction={() => {}}
          readInventory={readInventory}
          initialQuery=">"
        />,
      )
    })
    const tags = [...document.querySelectorAll('[data-slot="item-actions"]')]
    expect(tags.length).toBeGreaterThan(0)
    for (const slot of tags) {
      expect(slot.className).toContain('max-w-[40%]')
      expect(slot.className).toContain('min-w-0')
      for (const tag of slot.querySelectorAll('span')) {
        expect(tag.className).not.toContain('max-w-[40%]')
      }
    }
    expect(document.body.textContent).toContain('Chat')
  })

  // Chats are found by what was said in them: a live hit replaces the
  // title-only row with its id and shows the message that matched under the
  // title, with the matched words marked.
  it('replaces a chat row with its live hit and shows the snippet', async () => {
    const asked: string[] = []
    const noop = () => {}
    const liveSearch = async ({ text }: { text: string }) => {
      asked.push(text)
      const entries = [
        {
          id: 'chat:s_1',
          kind: 'chat',
          title: 'Setup notes',
          titleRanges: [[0, 5]] as const,
          snippet: {
            text: 'we streamlined the ADE setup',
            ranges: [[3, 14]] as const,
          },
          run: () => {},
        } satisfies PaletteEntry,
      ]
      return { entries, unread: 0 }
    }
    const open = (title: string) =>
      act(async () => {
        root.render(
          <CommandPalette
            open
            onClose={() => {}}
            localEntries={[
              ...entries,
              { id: 'chat:s_1', kind: 'chat', title, run: () => {} },
            ]}
            onOpenWorker={noop}
            onOpenFunction={noop}
            readInventory={readInventory}
            liveSearch={liveSearch}
            initialQuery="@stremlined"
          />,
        )
      })
    await open('Setup notes')
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 200))
    })
    expect(asked).toEqual(['stremlined'])
    const rows = () => [...document.querySelectorAll('[data-palette-index]')]
    const marked = () =>
      [...rows()[0].querySelectorAll('mark')].map((mark) => mark.textContent)
    expect(rows()).toHaveLength(1)
    expect(rows()[0].textContent).toContain('Setup notes')
    expect(rows()[0].textContent).toContain('we streamlined the ADE setup')
    expect(marked()).toEqual(['Setup', 'streamlined'])

    // It gets another name while its row is on screen: no new search.
    await open('How the ADE starts')
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 200))
    })
    expect(rows()).toHaveLength(1)
    expect(rows()[0].textContent).toContain('How the ADE starts')
    expect(marked()).toEqual(['streamlined'])
    expect(asked).toEqual(['stremlined'])
  })

  it('shows the chats that are known while the rest is still read', async () => {
    const row = (id: string): PaletteEntry => ({
      id: `chat:${id}`,
      kind: 'chat',
      title: `Chat ${id}`,
      run: () => {},
    })
    let finish = () => {}
    const liveSearch: PaletteLiveSearch = ({ onRows }) => {
      onRows?.([row('known')])
      return new Promise((resolve) => {
        finish = () =>
          resolve({ entries: [row('read'), row('known')], unread: 0 })
      })
    }
    await act(async () => {
      root.render(
        <CommandPalette
          open
          onClose={() => {}}
          localEntries={[]}
          onOpenWorker={() => {}}
          onOpenFunction={() => {}}
          readInventory={readInventory}
          liveSearch={liveSearch}
          initialQuery="@chat"
        />,
      )
    })
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 200))
    })
    const count = () => document.querySelectorAll('[data-palette-index]').length
    expect(document.body.textContent).toContain('Chat known')
    expect(count()).toBe(1)
    await act(async () => finish())
    expect(count()).toBe(2)
    // It came in above, and Enter still opens what was lit.
    const lit = document.querySelectorAll('[data-selected]')
    expect(lit).toHaveLength(1)
    expect(lit[0].textContent).toContain('Chat known')
  })

  // Prevents: every chat found late, or not at all, because the archive is
  // slow or can't be read.
  it('shows what is found first, and puts what takes longer below', async () => {
    const row = (id: string): PaletteEntry => ({
      id: `chat:${id}`,
      kind: 'chat',
      title: id,
      run: () => {},
    })
    const titles = () =>
      [...document.querySelectorAll('[data-palette-index]')].map(
        (shown) => shown.textContent,
      )
    for (const answers of [true, false]) {
      let finish = (_: { entries: PaletteEntry[]; unread: number }) => {}
      let fail = (_: Error) => {}
      const more = new Promise<{ entries: PaletteEntry[]; unread: number }>(
        (resolve, reject) => {
          finish = resolve
          fail = reject
        },
      )
      await act(async () => {
        root.render(
          <CommandPalette
            key={String(answers)}
            open
            onClose={() => {}}
            localEntries={[]}
            onOpenWorker={() => {}}
            onOpenFunction={() => {}}
            readInventory={readInventory}
            liveSearch={async () => ({
              entries: [row('Harbour')],
              unread: 0,
              more,
            })}
            initialQuery="@lighthouse"
          />,
        )
      })
      await act(async () => {
        await new Promise((resolve) => setTimeout(resolve, 200))
      })
      expect(titles()).toEqual([expect.stringContaining('Harbour')])
      await act(async () => {
        if (answers) finish({ entries: [row('Storm')], unread: 0 })
        else fail(new Error('offline'))
      })
      expect(titles()).toEqual(
        ['Harbour', ...(answers ? ['1 more in archived chats'] : [])].map(
          (title) => expect.stringContaining(title),
        ),
      )
      if (answers) {
        const input = document.querySelector('input') as HTMLInputElement
        const second = document.querySelector<HTMLElement>(
          '[data-palette-index="1"]',
        )
        if (!second) throw new Error('missing archive row')
        second.scrollIntoView = () => {}
        for (const key of ['ArrowDown', 'Enter']) {
          act(() => {
            input.dispatchEvent(
              new KeyboardEvent('keydown', { key, bubbles: true }),
            )
          })
        }
        expect(titles()[1]).toContain('Storm')
        act(() => {
          Object.getOwnPropertyDescriptor(
            HTMLInputElement.prototype,
            'value',
          )?.set?.call(input, 'shore')
          input.dispatchEvent(new Event('input', { bubbles: true }))
        })
        expect(titles()).toEqual([])
        await act(async () => {
          await new Promise((resolve) => setTimeout(resolve, 200))
        })
        expect(titles()[1]).toContain('1 more in archived chats')
      }
    }
  })

  it('offers the archive when it holds the only match', async () => {
    await act(async () => {
      root.render(
        <CommandPalette
          open
          onClose={() => {}}
          localEntries={[]}
          onOpenWorker={() => {}}
          onOpenFunction={() => {}}
          readInventory={readInventory}
          initialQuery="shore"
          liveSearch={async () => ({
            entries: [],
            unread: 0,
            more: Promise.resolve({
              entries: [
                {
                  id: 'chat:old',
                  title: 'Old shore',
                  kind: 'chat',
                  run: () => {},
                },
              ],
              unread: 0,
            }),
          })}
        />,
      )
    })
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 200))
    })
    const row = document.querySelector<HTMLElement>('[data-palette-index]')
    if (!row) throw new Error('missing archive row')
    expect(row.textContent).toContain('1 more in archived chats')
    const told = () =>
      document.querySelector('[data-archive-shown]')?.textContent
    expect(told()).toBe('')
    // The row stands for a chat that isn't shown: no chip counts it as one.
    const chip = [...document.querySelectorAll('button')].find((button) =>
      button.textContent?.startsWith('Chats'),
    )
    expect(chip?.textContent).toBe('Chats')
    act(() => row.click())
    expect(document.body.textContent).toContain('Old shore')
    expect(told()).toBe('1 archived chat shown. Enter opens it.')
  })

  it('does not ask the live search for a one-letter query', async () => {
    const asked: string[] = []
    const liveSearch = async ({ text }: { text: string }) => {
      asked.push(text)
      return { entries: [], unread: 0 }
    }
    await act(async () => {
      root.render(
        <CommandPalette
          open
          onClose={() => {}}
          localEntries={entries}
          onOpenWorker={() => {}}
          onOpenFunction={() => {}}
          readInventory={readInventory}
          liveSearch={liveSearch}
          initialQuery="s"
        />,
      )
    })
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 200))
    })
    expect(asked).toEqual([])
  })

  // "No results" for a chat that exists, with nothing that says why.
  it('says that a matching chat could not be loaded, where chats are searched', async () => {
    const show = async (initialQuery: string) => {
      await act(async () => {
        root.render(
          <CommandPalette
            key={initialQuery}
            open
            onClose={() => {}}
            localEntries={[]}
            onOpenWorker={() => {}}
            onOpenFunction={() => {}}
            readInventory={readInventory}
            liveSearch={async ({ text }) => ({
              entries: [],
              unread: text === 'one' ? 1 : 2,
              more:
                text === 'stormy'
                  ? Promise.resolve({
                      entries: [],
                      unread: 0,
                      missed: 'Couldn’t search the archive.',
                    })
                  : undefined,
            })}
            initialQuery={initialQuery}
          />,
        )
      })
      await act(async () => {
        await new Promise((resolve) => setTimeout(resolve, 200))
      })
      return document.querySelector('[data-unread-chats]')?.textContent
    }
    const heard = () => document.querySelector('[role=status]')?.textContent
    expect(await show('@one')).toBe('Couldn’t load a matching chat.')
    expect(await show('stormy')).toBe(
      'Couldn’t load 2 matching chats. Couldn’t search the archive.',
    )
    expect(await show('other')).toBe('Couldn’t load 2 matching chats.')
    // A screen reader hears it once nobody types any more.
    expect(heard()).toBe('')
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 1_000))
    })
    expect(heard()).toBe('Couldn’t load 2 matching chats.')
    // The next query is news of its own, also with the same words.
    const input = document.querySelector('input') as HTMLInputElement
    const setValue = Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set
    await act(async () => {
      setValue?.call(input, 'another')
      input.dispatchEvent(new Event('input', { bubbles: true }))
    })
    expect(heard()).toBe('')
    for (const wait of [200, 1_000])
      await act(async () => {
        await new Promise((resolve) => setTimeout(resolve, wait))
      })
    expect(heard()).toBe('Couldn’t load 2 matching chats.')
    expect(await show('>other')).toBeUndefined()
  })

  // CodeRabbit on #1892: rows answered for one query must not stand once the
  // query changes, while the next answer is still in flight.
  it('drops live rows that answered an earlier query', async () => {
    const liveSearch = ({ text }: { text: string }) =>
      text === 'alpha'
        ? Promise.resolve({
            entries: [
              {
                id: 'chat:s_alpha',
                kind: 'chat',
                title: 'Alpha chat',
                run: () => {},
              } satisfies PaletteEntry,
            ],
            unread: 0,
          })
        : new Promise<never>(() => {})
    await act(async () => {
      root.render(
        <CommandPalette
          open
          onClose={() => {}}
          localEntries={entries}
          onOpenWorker={() => {}}
          onOpenFunction={() => {}}
          readInventory={readInventory}
          liveSearch={liveSearch}
          initialQuery="@alpha"
        />,
      )
    })
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 200))
    })
    expect(document.body.textContent).toContain('Alpha chat')

    const input = document.querySelector('input') as HTMLInputElement
    const setValue = Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set
    await act(async () => {
      setValue?.call(input, '@beta')
      input.dispatchEvent(new Event('input', { bubbles: true }))
    })
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 200))
    })
    expect(document.body.textContent).not.toContain('Alpha chat')
  })

  it('shows source rows without waiting for the chat search', async () => {
    const sources = [
      {
        key: 'files.files',
        scope: 'files',
        source: {
          id: 'files',
          title: 'Files',
          kind: 'file' as const,
          prefix: '#',
          search: async () => [{ id: 'r', title: 'report.md', run: () => {} }],
        },
      },
    ]
    await act(async () => {
      root.render(
        <CommandPalette
          open
          onClose={() => {}}
          localEntries={entries}
          onOpenWorker={() => {}}
          onOpenFunction={() => {}}
          readInventory={readInventory}
          sources={sources}
          liveSearch={() => new Promise<never>(() => {})}
          initialQuery="#report"
        />,
      )
    })
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 200))
    })
    expect(document.body.textContent).toContain('report.md')
  })
})
