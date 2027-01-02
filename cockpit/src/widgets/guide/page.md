# A page

A widget with `places: ["page"]`. The person opens it beside the conversation, as large as they make it, and finds it
there again. In the conversation it is a card: a small picture of it, with `Open`.

Write one when the person means to come back to it, or when what they ask has several answers that belong together, like
how a sale went. For one answer write a widget in the conversation, and never both of the same thing.

- `Main` draws both. With `place` `'page'` it is the page. With `'message'` it is the picture in the card: the one thing
  that matters most and nothing to press, for a touch there only opens the page.
- The app gives the page its ground and its margins, and scrolls it. Start with a `Tiles`, which puts the blocks one under
  the other or side by side by the room there is, or with a `Column` with `gap={12}`. No `Scroll` around it.
- A block is a `Card` or a `Band`, says one thing, and has it in its title: "Friday sold most", not "Sales by day". What
  the person asked comes first and is the largest.
- A `Band` has a colour of the widget's own, which you don't choose and which may be the blue of a chart. A bar `Chart` on
  it has `tones` with `'accent'` for each bar, which is the Band's ink there.
- Give each block a `testTag` of its own, like `testTag="steps"`. It is the name of the block, and it stays the same in the
  versions after. What is in none of them can only be pointed at as the page.
- The person can point at blocks. Their message then begins with a quote for each,
  `> [Where people leave](iii://widget/w_…#steps)`. After `iii://widget/` is the `widget_id`, after `#` the `testTag` of
  the block in your file, and in the brackets what the person reads on it. Without `#…` they mean the whole page.
- Do what they ask of it. Asked a question, answer in words and change nothing. Asked for a change, read the widget and
  change that block alone, or what they name of the page, and say in words only what the page doesn't show.
- A page stays open for days: `useObserve` what it shows, so that it is never old.
- A new version starts the page again. Change what was asked, and leave the other blocks as they are.
- On the person's Dashboard there are pages alone, and only they put one there, with `Keep` over it. When they want it
  there, write a page and tell them so. `places: ["dashboard"]` puts nothing there.
- `kept: true`, in what `cockpit::widgets::read` answers: the person has it on their Dashboard. A function that a new version calls or
  observes for the first time waits there until they say yes, so add one only for what they asked.
