---
name: canvas-craft
description: >-
  How to draw screens worth looking at on a canvas: what leads, real content,
  type, colour, space, the states that hurt, the same screen on phone, foldable,
  tablet and computer, and what to look for in the picture before showing it.
type: how-to
---

# Drawing well

## One idea, before any HTML

Write three lines for yourself. **Who** is there and what they want in the next
ten seconds. **What leads**: the one thing on this screen they came for. **The
idea**: something from the world of this product that gives it its shape. A
bakery's orders are a rack of tickets; a sleep log is a night with its hours; an
invoice is a sheet of paper. Take one such thing and carry it through the
layout, the type and the way numbers are written, on every screen. It is not an
ornament: if you can take it out and nothing changes, it wasn't the idea.

What shows that nobody chose anything: a purple gradient, three equal cards in
a row, every group in a rounded box with a shadow, an icon beside each title,
emoji as icons, a big centred welcome over what the person came for.

## What leads

- One thing is clearly the largest or the heaviest. If two compete, one of them
  belongs lower, smaller or on another screen.
- Order by what the person needs first, not by how the data is stored.
- One main button per screen, with the verb of what happens: "Pay R$ 84,90",
  not "Continue". On a phone it is where the thumb is.
- Take away before you add. A line of help is often a label that wasn't clear.

## Words and numbers

- Real, plausible content, in the language of the product: names of different
  lengths, prices that aren't round, dates that make sense today. Never lorem,
  "Item 1" or "John Doe".
- **When the person gives you a file of theirs, keep its shape and not its
  people**: as many rows, names as long, somebody as late; but the names,
  phones, e-mails, addresses and documents on a board are made up. A canvas can
  be shared. The prices, products and opening hours of the business may stay.
- Check the weekday of every date you write: "Sat 27 Dec" was a Sunday.
- Make it agree: the total is the sum, the order of screen two is the one of
  screen three, "4 items" shows four. If numbers come from one rule (a price, a
  tide, a week), work them out once and use them everywhere.
- What a number needs to be read is beside it: its unit, its day, since when.
- Short words, sentences without a full stop in buttons, no exclamation marks.

## Type, space, colour

- **Bring the letters, always.** `system-ui`, Helvetica or Arial is another face
  on each device: the person plays a screen you never saw. Link one of Google's
  (`<link rel="stylesheet" href="https://fonts.googleapis.com/css2?family=Inter:wght@400;700&display=swap">`)
  or put the product's own in `assets/` and say in `assets/ui.css`
  `@font-face { font-family: Own; src: url(own.woff2) }`. Naming a font doesn't
  bring it. Buttons and fields don't take the page's letters by themselves:
  `button, input, select, textarea { font: inherit }`.
- One family, two at most, each with its job. Five sizes: 12, 14, 17, 22 and
  one large for what leads (32 to 56). Two weights. Nothing under 12, and a
  field's text is 16 or more on a phone. Numbers in a column line up:
  `font-variant-numeric: tabular-nums`.
- Space says what belongs together: less inside a group than between groups
  (8 and 24, say). Everything from one step of 4. Few edges: what starts at the
  left starts at the same left.
- A ground, an ink, a quieter ink, a line, and one accent with one job (what
  can be pressed, or what is new, not both). Good, warning and bad only where
  they mean it, with a word beside them. Text at 4.5:1 with its ground, grey
  text too.
- A hairline or a gap divides better than a box.
- Icons: drawn inline as SVG, one stroke, one size. A word beside the ones that
  aren't obvious.

## The screens that hurt

The happy one is a third of the work. For each main screen ask which of these a
person will meet, and draw those as boards of their own, in the section of that
screen: beside it, in the same row or the next.

| State | What it owes the person |
|---|---|
| Empty, first time | What will be here, and the one thing to do now |
| A lot, or long | 200 rows, a name of 60 letters, a sum of nine digits |
| Wrong | What happened in their words, what is safe, what to do next |
| Slow | The shape of what comes, and what already works meanwhile |
| Offline, or no permission | What can still be done here |
| Done | That it worked, and where it went |

## Phone, foldable, tablet and computer

A screen at four sizes is four boards: `inbox-phone` 390 by 844, `inbox-fold`
884 by 1104, `inbox-tablet` 820 by 1180 (lying down, 1180 by 820) and
`inbox-computer` 1440 by 900. Draw the sizes somebody asked for or will use, not
all of them because they exist. **One section for each screen** ("Inbox"), and
no other kind: its sizes first, in this order, so that they are compared at a
glance, and then its bad states (`inbox-empty-phone`). Leave the places to the
canvas. If you do choose them (`canvas::board::place`), leave 120 between two
boards and 300 over a row: the names keep their size on the glass, and on a
phone they need it.

- **First ask what the person does with each device**, where they stand, and
  with which hand. The computer at the desk lends and calls; the tablet at the
  shelves only takes books back, held in one hand: it is another job.
- **The same job keeps the same parts at every size**, in the same order of
  importance. Something the phone doesn't have is something nobody needed, or
  it is behind a name the phone shows. What changes is what stands **beside**
  what.
- **Another job gets a screen of its own**, with only what that job needs, and
  a section of its own.
- The facts, the words, the colours and the type are the same everywhere,
  whatever the job.
- **Phone**: one thing at a time. The list, then the detail. Things to press
  are 44 or more, the main one at the bottom.
- **Foldable**: two halves with the crease in the middle, at 442. List on the
  left, detail on the right; no text, button or picture's face across the
  crease. Still a finger: 44.
- **Tablet**: a finger too, so 44. Standing, one column with more of it, never a
  phone made wider; lying down, a list and its detail side by side.
- **Computer**: a mouse, so 32 is enough and rows can be closer. The room goes
  to what people go back and forth to, never to longer lines: text stops at
  about 70 letters. No phone in the middle of an empty page.
- More room belongs to what leads: it grows, or shows more of itself (three
  days in place of one night). A gap that came with the size is not a decision.
- Draw the phone first, if there is one; it decides what matters. Then the
  computer, which decides what goes beside. The ones between follow from both.

## The page itself

- Whole and still: `<!doctype html>`, `<meta charset>`, a viewport of
  `width=device-width`, `body { margin: 0 }`.
- **The board shows one frame, and nobody scrolls a picture.** What is below
  it, or under a bar that stays, isn't seen. If all of it matters, make the
  board as tall as the page (`h`). If it is a list that goes on, put it in a box
  with `overflow-y: auto` and let the bottom cut a row in half: it is plain that
  there is more, and whoever plays it scrolls.
- Put the colours, sizes and shared parts in one stylesheet: send it once as an
  asset (`assets/ui.css`) with the first board and link it from all of them. A
  note about the colour is then one change. What belongs to one screen stays in
  its page.
- Screens that lead to each other are linked by file name, `<a
  href="payment.html">`, so the person can walk through them while playing. A
  link to a screen you haven't drawn is `href="#"`.
- A little script for what must be felt (a tab, a counter, a sheet that opens)
  is welcome. What matters must be there without a click: the picture shows the
  page as it opens.
- For another state, a board of its own, not a switch hidden in the page.

## Look, as somebody else

After `canvas::look`, before you read what it measured:

1. Look away and back. What did you see first? Is it what leads?
2. Say what the screen is for from the picture alone. If you need the title of
   the board, it isn't there yet.
3. Go along the edges: left edges that almost line up, a word alone on a last
   line, text that touches a border, a mark on top of another, a gap that is
   larger for no reason.
4. Read every word aloud. Cut the ones nobody would miss.
5. Put it beside its neighbours: same bar, same button, same date format, and
   nothing that one size has and another lost.
6. Read side by side the facts that stand on more than one board: names, times,
   prices, durations, counts. A service of 60 minutes on one and 40 on another
   is what the person sees first, and nothing measures it.
7. Would you know this product with the logo covered? If any product could wear
   this screen, go back to the idea.

Then fix what was measured. `check` finds words that are cut, too small, too
pale or over other words, what can't be pressed because it is small or covered,
and links that lead nowhere. What it says is "no fault" is fine if you meant it:
a list that goes on below, a screen half empty.

It doesn't see a part that sits a little off its line, a size that is wrong for
its job, a drawing under another, two screens that disagree, a date that can't
be, or a screen that is dull. That part is yours.
