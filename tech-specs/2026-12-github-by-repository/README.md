# GitHub in the iii app: by repository, drafts, the pipeline, artifacts, speed

Status: built. The screens were agreed on as drawings ("boards") first: they are the picture of the result, not code to
copy. The app is built with `@iii-dev/native-ui` components, catalogue 6.

Code: `github/` (worker in Rust, `github/native-ui/` for the screens). SOP: `docs/sops/native-ui.md`.

## Decisions

1. What waits is separated by repository, also on a wide window, in sections that fold.
2. Filters by the next step: All, Fix, Answer, Review, Merge, Drafts, each with its count.
3. Drafts are in the list, with how their pipeline stands on each row.
4. A draft has the button "Ready for review", with a choice of reviewers.
5. The pipeline shows as soon as the pull request opens; with no checks the screen says why.
6. An artifact's picture takes the screen, with no lists beside it on a foldable.
7. Opening a pull request shows at once what the list knows; the rest comes after.
8. Loading must be faster: fetch less, sooner.
9. (2026-12-25, asked and answered) The app may keep every picture of a pull request on the device, 7 days at most, those of
   private repositories too.
10. (2026-12-25, asked and answered) A title in a list takes up to two lines, for you and on a repository's page.

Assumptions:

- "All open", "New issue", "Go through them", search, "Choose repositories" and "Run again" exist today and stay,
  though the boards don't draw all of them. Where there is no room, they go to the "…" menu.
- The strip of ticks for the checks is one `Meter`: a tick for each check, eight at most, and every result that is there has
  one at least. 3 wide, 10 tall, 2 apart. Apps from before their bars were round draw half moons at its two ends. No new
  catalogue component and no higher `CATALOG`.
- At 1100 dp and wider the gallery keeps its three columns, with less margin around the picture.
- Texts of the product stay in English, in the voice of `model/say.ts`.

Added while building it:

- Drafts in the list are the person's own, not those of an agent that is assigned to them. One with a conflict or a request
  for changes stays under Drafts; one with somebody waiting for an answer is under Answer.
- A reply on an issue counts in Answer, though section 1 names it for pull requests only.
- `github::pr::ready` checks no `head_sha`: it neither approves nor merges anything. Reviewers are asked through REST, since
  `gh pr edit` needs a scope more. When the asking fails, the pull request stays out of draft and the answer says so. The
  two are written by one account: when somebody else signed in between them, nobody is asked (`account_changed`).
- GitHub said `viewerCanEnableAutoMerge: false` for every draft seen, and no repository seen allows auto-merge, so it is not
  proven that it always does. "Merge it by itself" is offered on a draft when the repository allows it and the login can
  write; GitHub's refusal is shown. It isn't offered with conflicts.
- Only the first person GitHub suggests is chosen beforehand, and can be taken out.
- "Moments ago" is two minutes, by the date of the commit or of a force-push: GitHub no longer gives when it was pushed.
- A list with a part that GitHub did not answer is shown only when there is no whole one of a moment ago. It says what is
  missing, and offers no merge. A repository with nothing in it then says `none so far`, as it does while the list is the
  one the device kept or has a page after it: `nothing waits` is only for what is known.
- The list kept on the device is that of the repositories chosen last, with its texts cut at 300 characters. It leaves the
  screen when the first reading fails: whose it is was not confirmed.
- The title of a `Page` can't be pressed in catalogue 6: a button beside it opens the choice of artifact and version.
- From 1100 dp the pipeline isn't repeated over the text, since the side column lists every check.
- A picture's payload names the login besides its key, and the worker refuses it to anybody else with `account_changed`.
  A key alone would keep under one name what gh, signed in as another meanwhile, had fetched. `github::pr::artifacts` and
  `github::pr::artifact` say who reads, so that the login is known together with the addresses.
- Only pictures have a key. A recording can take half of the 200 MB the app keeps, and an HTML report changes with its version.
- `iii.env` says no density: 3 pixels a point on Android and iPhone, 2 elsewhere.
- Of a GIF or a WebP that moves, the smaller one is its first frame, which is all the app draws of a GIF.
- The app says nothing when a file is there. The stage asks for the whole picture 150 ms after the small one when the device
  had that, 400 ms when not, and 1.5 s for the ones beside it.
- Reading ahead stops at 12 pictures of the first artifact. An artifact can have a hundred, 60 MB of them.

## 1. By repository, with filters (`pages/desk.tsx`, `pages/repos.tsx`)

Today: the phone groups by repository; the wide window became one flat list in #2632. That change also brought pages
(`next`/`before`, `usePages`, `LoadMore`): keep them. A page loaded later adds its items to the sections that are there.

- Sections in the order of `repos`; a press on the header folds it, a way to open the repository stays. What is folded is
  kept on the device with the other settings.
- One step for each card, worked out on the device, in one function with tests. In this order: somebody waits for the
  person's answer -> Answer; a review asked of them -> Review; their own draft -> Drafts; checks, conflicts or a request
  for changes -> Fix; ready -> Merge. Assigned issues have no filter in the boards: they show under All.
- A filter hides sections with nothing in it. Search and filter work together. The counts say `+` when there are more pages.
- The same on phone and wide.

## 2. Drafts and checks in the list (`src/reads/facts.rs`, `src/reads/pending.rs`, `model/say.ts`)

Today: `pull_waits` never gives a reason to a draft of the person's whose only trouble is a failed check, nor to one that
is fine, so they are not in `github::pending`. Seen on real data: two open drafts with failed checks were not in it. And
`why()` returns "Draft" or "Has conflicts" before it looks at the checks.

- A new reason `draft` for the person's own open draft with nothing more pressing (an answer, a request for changes or
  conflicts keep theirs). In `order` it comes after what others wait for. Update the description, the schemas, the skill
  and README, and every place that switches on the reason (widgets, "one at a time", `attention`, if they do).
- Look at what the widgets say ("N wait for you"): it has to agree with the first page.
- The row says both: `Draft, 1 of 11 checks failed`, `Draft, 2 of 18 checks running`, `Draft, 11 checks passed`,
  `Draft, has conflicts`; and each row shows its checks at the end, `no checks` only when that is known.

## 3. Out of draft (`src/functions/pr.rs`, `src/functions/writes.rs`, `pages/pull.tsx`)

There is no function for it today; the merge sheet only says "It is still a draft."

- A typed function (proposed: `github::pr::ready`, with `undo` to make it a draft again; `gh pr ready` does both). It
  follows what the other writes do: repository checks, permissions (`github/iii-permissions.yaml` and the root one),
  `titles.rs`, `events.rs`, goldens, contract tests, README, skill, `forget` of what was kept.
- Asking for reviewers: `gh pr edit --add-reviewer` or GraphQL, in the same function or its own; if the pull request left
  the draft and asking failed, say exactly that, never one error for both.
- `can` of `github::item` says whether the person may do it.
- Screen: the footer's main button is "Ready for review" while it is an open draft, and the merge button is not there. The
  sheet lists who can be asked (GitHub's `suggestedReviewers` first, then the repository's people), nobody preselected
  unless GitHub suggests them; the reason under a name only when GitHub gives one. The button says what it does: "Take out
  of draft" or "Take out of draft and ask Mira". "Merge it by itself" is there only when `can.auto_merge` allows it, and
  is not sent when who was picked could not be asked.
- "Make it a draft again" is in the "…" menu. A write respects `Act` and `seen`, as the others.
- The same in "one at a time" (`pages/next.tsx`).

## 4. The pipeline when it opens (`pages/pull.tsx`, `src/reads/item.rs`)

- Over the description: `Pipeline`, how many passed, failed and run, and one line per workflow; a press goes to Checks.
- With no checks, say why, and only what is known: with conflicts, that GitHub starts no `pull_request` workflow until they
  are solved, with "Give the conflicts to an agent"; on a commit pushed moments ago, that nothing started yet; else what is
  said today. The last commit before it that had checks is shown under it as old, read only in this case.
- The board says "conflicts in 2 files". GitHub's API doesn't give the number: say "Conflicts with main".

## 5. Artifacts (`pages/gallery.tsx`, `pages/picture.tsx`, `shots.tsx`)

Today `Stage.room()` subtracts fixed sizes: an open foldable of 884 by 1104 leaves about 474 by 762 for the picture, inside
a Card with 20 of padding, and `Whole` never draws it larger than its pixels.

- Under 1100 dp: no side column. The title opens the choice of artifact and of version; the film strip, the caption and
  "N comments" (a sheet with what was said and the field) are in one bar under the picture; "Only the picture" hides the bars.
- The picture takes what is left by layout (weight and `fit="contain"`, as `picture.tsx` does when near), not by arithmetic. A
  small picture may grow to twice its size. Before and after side by side share the width.
- Approve, the older version's notice and zoom stay.

## 6. Speed (`src/reads/*`, `native-ui/src/store.ts`)

Measured on 2026-12-25 with `gh api graphql`, three runs each:

| Query | Time | Answer |
|---|---|---|
| `author:@me`, 10 full `PullCard`s (today's) | 2.6 to 2.8 s | 235 KB |
| 10 with mergeable, review decision and the rollup's `state` | 1.4 to 1.5 s | 5 KB |
| 30 with the same | 3.6 to 6.2 s | 16 KB |
| 30 with only title, author, draft, date | about 1.0 s | 9 KB |
| one pull request whole | 0.9 to 1.0 s | 39 KB |
| its head without checks and conversation | about 0.6 s | 3 KB |

- **The last answer is kept on the device.** Today slots live in memory only, so the app always opens empty. Keep the first
  page of what waits in `iii.storage`, show it at once with "from 2 min ago, updating", and read behind it. It is for one
  `host/login`: signed out, or with somebody else signed in, it is deleted and not shown again. Nothing can be decided from it:
  buttons that write wait for a reading. Respect the limits of `iii.storage`.
- **The list asks for less.** Leave out of the list's query what no row uses, and measure the whole of `github::pending`
  before and after. If a quick first answer is worth it, it must not make rows come and then go, nor say "no checks" for what
  was not read yet.
- **A pull request opens from its card.** Until `github::item` answers, the page shows title, author, how it stands, size and
  checks from the card the list has, and the shape of the rest. No spinner alone in the middle of the pane.
- **The stretched loader.** On Android a `Spinner` that is the direct child of a ListDetail's detail fills the pane and draws
  an ellipse. The app is fixed apart; people have older apps, so here a `Spinner` is never the root of that pane.

## 7. Pictures that come at once (`src/reads/media.rs`, `src/reads/artifacts.rs`, `model/text.ts`, `shots.tsx`, `store.ts`)

In a build of parts 1 to 6 an artifact's picture took longer in the app than on github.com. Measured on 2026-12-25:

| What | Time or size |
|---|---|
| A picture, GitHub to the worker, the first time | 1.3 to 1.8 s |
| The same from the worker's disk | 0.04 to 0.07 s |
| `github::pr::artifact`, `github::pr::artifacts` | 0.8 to 1.0 s each |
| `github::item` | 1.1 to 3.8 s |
| One `gh api graphql`, the smallest | 0.32 s, 0.03 s of it the process |
| A picture | 500 to 650 KB, a third more in base64 |

So it is how much is sent, and how often. Causes in the code:

- `fileOf` gives no `key`, so the app keeps nothing: the tile, the film strip and the stage fetch the same bytes, and again
  each time a page opens.
- A tile of 72 or 180 points fetches the whole picture.
- `shapeOf` makes a call for each picture only to learn its size.
- The artifacts are read when their tab opens, the artifact when it is pressed, and only then its pictures, one after another.
- `artifacts` and `whole` wait for the commits before they ask for the artifacts.

What to do:

- **A key.** For an address whose bytes never change (an attachment, `is_attachment`; a raw file at a full commit sha). Not for a
  file on a branch. The key holds who is signed in, as the worker's own file name does, so another login never gets it; while
  the login isn't known there is no key. Update the comment on `fileOf`, which says the opposite of decision 9.
- **Small ones.** `github::pr::artifact-media` takes the width wanted and answers the picture made smaller, in one of a few
  fixed widths, never larger than it is. It is made once and kept beside the original, under the same 200 MB and the same
  rules of login. Decoding is of strangers' bytes: limit pixels and memory before it, do it off the async threads, few at a
  time; what can't be made smaller is answered whole. Keep transparency. Tiles, the strip, widgets and the pictures inside a
  text ask for the width they are drawn at, by the device's density when `iii.env` says it.
- **The stage shows something at once.** An `Image` whose `file` changes keeps its picture until the new one is there: begin
  with the small one the tile already has, then the whole one. Text in a screenshot has to be sharp in the end.
- **Ask before the press.** When a pull request with artifacts is open, read the first artifact and have the worker fetch its
  pictures to its disk; in the gallery, the next picture and the one before. Reading ahead never holds up what the person
  asked for, and stops when the page goes.
- **Fewer trips.** Say width and height with `media` when the worker already has the file, so `shapeOf` isn't called for it.
  Read the commits and the artifacts at the same time, keeping today's answers for a pull request that isn't there and for
  a preview that is off.
- Older apps without `key` or with the old payload keep working; the contract only gains optional fields.

Measure before and after, with the same pull request of fixtures or a public one, read only: calls and bytes from opening the
pull request to the picture in the gallery, the first time and the second.

## What it cost, before and after

`github::pending`, whole, median of five reads: 2.95 s before, 1.58 s after, for 15 points of the hour's instead of 12.

From opening a pull request to its artifact's whole picture in the gallery, on a public pull request with five pictures of
530 to 645 KB. The phone and a connection of 8 Mbit/s with 40 ms are played by a script:

| | Before, 1st time | After, 1st time | Before, 2nd time | After, 2nd time |
|---|---|---|---|---|
| Calls for pictures | 11 | 9 | 11 | 0 |
| Bytes of pictures | 6.42 MB | 1.06 MB | 6.42 MB | 0 |
| From the press to something | 2.6 to 2.7 s | up to 0.03 s | 2.5 to 2.7 s | 0.5 s |
| From the press to the whole picture | 2.6 to 2.7 s | 1.0 s | 2.5 to 2.7 s | 0.6 s |

The worker of "before" was a debug build, so its times are a little high; calls and bytes don't depend on that.

## Limits

- No write on real GitHub: the fixtures (`github/tests/fixtures`). Reads for measuring are fine.
- Open pull requests touch the same files: #2747 (linked items read), #2758 (approval by repository), #2700 (gists).
- The native UI bundle has its own limit (`nativeUi.failBytes`, 270336).

## Done means

- `cargo fmt --check`, `cargo clippy`, `cargo test` in `github/`; build, typecheck and `vitest` in `github/native-ui/`.
- Tests for: the step of each card, a draft in the list, `ready` and `undo` with a failure halfway, no checks with and without
  conflicts, the kept list with another person signed in, the page opened from a card, the stage's layout at 884 by 1104.
- The times of the table for `github::pending` before and after, with how they were measured.
