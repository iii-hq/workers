# wrapped

A look back at the year you spent with your agents: how much you prompted and
when, which models did the work, how many agents ran at once, what they did
while you were away, and what it cost at API prices.

Everything is counted where your iii runs, from times, models and costs.
`session::messages` is asked for `content: "usage"`, which leaves out what was
said, and nothing is sent anywhere. Nobody is compared with other people.

## Install

```bash
iii call compose::add worker=wrapped
```

It reads the chats of the `session-manager` worker, and has nothing to configure.

## Look at your year

Open **Wrapped** from the command palette and press **Start**. The story plays by
itself. The arrow keys, a swipe or the buttons turn a slide, Space pauses, and
Escape goes back to the start. A slide with nothing true to say is left out.
Point at a chart to see the numbers behind it.

It ends with a card you can copy or save as a picture. The card says how much
you prompted and which models did the work. It has no money, project, chat or
machine name on it.

## Get the numbers

```bash
iii call wrapped::report --json '{ "time_zone": "Europe/Zurich" }'
```

`wrapped::report` takes:

- `year`: defaults to this year, and in January to the year that ended.
- `time_zone`: your IANA time zone, so days and hours are yours. UTC without
  one. A zone nobody knows is refused.

Any other field is refused too, so a misspelt one can't go unnoticed.

It answers with:

- `report`: the numbers. A part is missing when there is too little for it, so
  a short history gets a short report. Every part is in the function's
  registered response format.
- `titles`: the titles of the chats the report points at, by id. A title can
  hold words of the chat's first message.
- `unread_chats`: how many chats could not be read and are not counted. The
  worker's log says how many, and why the first of them could not.

The function is internal: the page and you call it, agents are not offered it.
It counts every chat of a person in the store, like the chat list, and does not
tell people apart. Where several people share one session manager, whoever may
call it sees the numbers of all of them. An agent that finds it anyway needs your
yes, as it does for `session::list` and `session::messages`: the approval gate
has no rule for any of them. If you add one for those, add one for
`wrapped::report`.

## What counts

- A **prompt** is a message sent from the ADE, iii's terminal app or a chat's
  Claude Code terminal, but not one into a sub-agent's chat. It is told by the
  key those clients send, as written down in
  [`harness/contracts/typed-messages.json`](../harness/contracts/typed-messages.json).
  Messages from agents, observers, scripts and other workers are none, and
  neither are the answer to a question card and the ADE's rounds of auto-fix.
  Only the key decides: rounds and answers from clients older than December 2026
  went out with the key of a typed message, so they count. Messages from Slack, Telegram and voice calls are left out
  too: a shared bot would count your colleagues' as yours. A command a harness
  takes as a message, such as `/compact` in Claude Code, counts. Several messages
  in one chat within two seconds of each other are one prompt.
- A **day** starts at 6 AM on your clock, so a late night belongs to the evening
  before.
- An **agent at work** is the time from a message, or from the moment an agent
  went on by itself, to the last answer to it. A message that waits in the queue starts
  when the answer before it is done. A
  stretch of more than three hours may have been waiting for you, so it is left
  out of the hours.
- **Cost** is the sum of the answers whose price is known. It is what they
  would cost at API prices, not what you paid. Chats in Claude Code's own CLI
  and other coding agents often store no price, so the total is a lower bound.
- Automations, test runs, and the part of a chat that was copied from another
  one or imported are not counted.
- A **model** is named only when its name is public. Any other is counted under
  its family, or under the rest.

## The title

The report ends with a job title, taken from what stands out most in your own
numbers. Each is held against a fixed limit, and the one furthest past its
limit wins. The limits are in one place, `LIMITS` in
[`src/report/title.ts`](src/report/title.ts):

| Title | Earned by | Limit |
| --- | --- | --- |
| Air Traffic Controller | agents working at the same moment | 10 |
| Middle Manager | tasks agents handed to each other | one for every 2 prompts, and at least 50 |
| Absentee Boss | minutes agents worked for each prompt | 45 |
| Sprinter | prompts on the busiest day | 120 |
| Night Shift | share of prompts from midnight to 5 AM | 20% |
| Opening Shift | share of prompts from 5 to 9 AM | 30% |
| Weekend Shift | share of prompts on a Saturday or Sunday | 40% |

Past none of them, you are a Free Agent if models of three labs or more worked
for you, and a Regular otherwise. The minutes and the shares need 50 prompts,
and with fewer than 20 prompts everybody is a Regular.

## Develop

```bash
pnpm install
pnpm test
pnpm run build:bundle
```

`pnpm run test:e2e` runs the worker against a real engine and session manager,
whose binaries it takes from `III_BIN` and `SESSION_MANAGER_BIN`. It also counts
2,000 chats and holds the time and the memory to a budget, which is meant for an
optimized session manager (`cargo build --release`).

The tests make up a whole year in [`tests/made-up.ts`](tests/made-up.ts). Never
put a real one there.

The numbers, their rules and the drawings come from [T3 Code](https://github.com/pingdotgg/t3code),
whose licence is in [`NOTICE`](NOTICE).
