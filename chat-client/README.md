# chat-client

`chat-client` is your team's chat on your machine: channels, direct messages,
threads, reactions, files, mentions and search, as a page of the ADE and as a
native app in the iii app. It connects to the engine that
[`chat-server`](https://github.com/iii-hq/workers/tree/main/chat-server) runs on.
Private channels and direct messages are encrypted on your machines, so only the
people in them can read them. What you write without a connection goes out when
there is one.

## Install

```bash
iii call compose::add worker=chat-client
```

Install it on each machine you work on. Compose starts it with
[`identity`](https://github.com/iii-hq/workers/tree/main/identity), which holds
your place on the team, and
[`secrets`](https://github.com/iii-hq/workers/tree/main/secrets), which holds
this machine's keys.

## Quickstart

Open **Team chat** in the ADE, or in the iii app. When your team is on a
computer of iii cloud and you are signed in on this machine with an account that
may open it, the team is listed: press **Join**. Otherwise paste the invite that
an admin gave you. Save the recovery code it shows: with your machines lost, it
is the only way back to your private messages.

Only computers of the iii cloud teams you accepted to be in are asked. Each says
itself whether you are on its chat, and one that says so opens without a question.

To bring others, press the pencil and **Invite people** in the iii app, which
hands over how to come in, or copy the **team link** in the ADE: press **Team
chat** over the list, then **People**. It is one for everybody, with the team's
address and no secret, on a team that takes accounts (see
[`identity`](https://github.com/iii-hq/workers/tree/main/identity)). It opens the
ADE at `http://localhost:3113`; with yours somewhere else, or in the iii app,
paste it where Team chat asks for an invite.

### With a message

Its menu, **…** beside it, or the bar over it in the ADE, has more than answers
and reactions:

- **Forward** passes it on to up to five people and channels, with its files and
  a note of yours. It keeps who wrote it and when, also when it is passed on
  again. Who is not in the private conversation it comes from sees only that,
  not which one. When it goes from there to an open channel, you are asked first:
  everyone on the team can read it then.
- **Copy link** is for a chat, a task or a commit. It has ids in it and no words,
  and opens for who can read the message. In the chat it shows where it leads,
  `#general, Ana, 9:41`; elsewhere it opens the ADE at `http://localhost:3113`.
  To anybody else it says "This message is not in your chat."
- **Pin** keeps it in the details of the conversation, for everyone in it. Who
  can write there can pin, and take down any pin.
- **Quote** puts its first words and the link to it into the field.
- An answer in a thread can go to the channel, too: check **Also send to** at the
  field, in the ADE once you wrote something. It is one message, read in one
  place it is read in the other.

Who can read the first message sees its own words in every copy: as they are now
when it was edited, and none once it was deleted. Everybody else reads them as
they were when somebody forwarded them, so to take them from everyone, delete
the copies as well. Files are those that whoever forwarded it sent along.

Long code folds, and in the ADE so does text of more than 60 lines. A text file
of up to 64 KB shows its first lines in the ADE; in the iii app it opens from its
card.

### Questions, cards and voice

- **A question** has 2 to 5 answers to press. A new answer takes the place of the
  one before, unless several can be chosen, and an answer can say how many. It
  shows who answered what, and who did not yet: those it names, or everybody in a
  direct message. Passed on, a question is words only, for its answers stay where
  it was asked.
- **A card** shows a ticket of
  [`kanban`](https://github.com/iii-hq/workers/tree/main/kanban), a pull request of
  [`github`](https://github.com/iii-hq/workers/tree/main/github) or up to 12 rows
  of a [`database`](https://github.com/iii-hq/workers/tree/main/database), as it was
  when you sent it: who reads it needs none of these workers, and sees nothing
  newer. An object of
  [`storage`](https://github.com/iii-hq/workers/tree/main/storage) becomes a file of
  the conversation. Only what runs on your machine is offered. There can be 5 in a
  message.

  In the ADE the field offers to make a question of what you write as soon as it
  has the answers in it, as "Thursday, Friday or Monday?": press Tab. Or type it
  behind **+**, where the cards are as well. You change what was made before it is
  sent, and it waits with your draft in that browser. A card opens what it shows
  when you press it; one that leads to a page of the ADE opens in yours.
- **A ticket of a message** has its words, who wrote them and its link. From an
  open channel it goes to your team's board, or to your own when this machine is
  on no team's. From a private conversation it goes to your own, after a question:
  whoever sees that board reads the words. In the ADE it is in the message's menu,
  **Make a ticket of it**, and its card can go into your next message.
- **A voice message** has up to 5 minutes, and is a WAV file of the conversation.
  When [`voice`](https://github.com/iii-hq/workers/tree/main/voice) runs on your
  machine, what you say is written down, too, by whom you chose in its settings,
  and stands under the sound. A service outside your machine hears nothing before
  you say yes to it in the chat: until then the message is its sound alone. The yes
  is kept on this machine for the next ones (`voice::agree`), `voice::agreed` lists
  yours, and `voice::forget` takes one back, also while you speak. When no words
  were heard, the sound is still there to send. What you began and left is thrown
  away after 5 minutes.

  In the ADE the microphone is in the field. While you talk, choose whether it goes
  as **Voice** or whether only its **Words** come into the field. Enter uses it and
  Escape throws it away. When you go to another conversation it stops, and waits
  where you began it. A browser gives a page the microphone at `localhost` or over
  `https` only.

### Agents and programs

Your agents can use the chat, too:

```bash
iii call chat-client::message::send conversation='#general' text='The release is out'
iii call chat-client::message::send conversation='@bia' text='Can you look at it?'
iii call chat-client::message::search query='release from:@bia after:7d'
```

An agent writes as you, and the message is marked as an agent's. Reading and
sending wait for your approval, unless its session may do everything: what an
agent reads goes to its model. Your machines, your keys and your recovery code
are refused to agents in any session. A program you let run commands on this
machine, though, can do here what you can.

You can also give a message to an agent of
[`harness`](https://github.com/iii-hq/workers/tree/main/harness) on your machine
(`agent::give`). It gets the message with its thread, or with the 10 before it, and
what you want done. Those words go to the model it runs on, so for a private
conversation you are asked first. Without an agent of your own choice it can only
answer, and look up which functions there are; one that you chose may do what its
profile says. In the ADE it is **Give it to an agent**, on the bar over the message
and in its menu. Over the field you see that it is at it, and open its chat.

It sends nothing. What it writes waits where you write, on this machine only, and
you send, change or drop it. Any agent can leave words there with `held::offer`; at
most 5 wait in one place. They go when the message they answer is deleted. A chat
that was given a message can leave its answer in that conversation only, and
nowhere once the message is deleted.

A program that posts for you, such as a deploy script, gives its name and one
emoji. They stand in place of your name and picture, with the badge **app** and
"for Ana" beside them, so that everyone sees whose machine it runs on:

```bash
iii call chat-client::message::send --json '{
  "conversation": "#general",
  "text": "Build **0.9.3** passed all checks.",
  "app": { "name": "Release notes", "icon": "🚀" }
}'
```

`also: true` with `thread` sends an answer to the conversation, too, and an `id`
(a UUID) makes it safe to call again. The other functions are
`message::forward`, `message::link`, `message::quote`, `message::pin` and
`conversation::pins`.

A program can ask, too, and send cards of its own:

```bash
iii call chat-client::message::send --json '{
  "conversation": "#general",
  "text": "**0.9.3** is ready.",
  "ask": { "question": "Do we ship today?", "options": ["Ship it", "Wait"] },
  "things": [{
    "kind": "pull", "key": "#212", "title": "Release 0.9.3", "state": "Open", "tone": "info",
    "url": "https://github.com/acme/site/pull/212", "marks": [{ "name": "tests", "tone": "success" }]
  }]
}'
```

`message::answer` answers with the `option`, counted from 0. A card may have any
`kind`; one that the page does not know shows its title, text, state and link.
`thing::search` and `thing::get` find and make those of the workers above.
`ticket::make` and `agent::give` refuse a private conversation with the code
`LEAVES_PRIVATE` until they are called with `sure: true`. That is yours to say: an
agent is refused with `PERSON_ONLY`, as it is for `agent::give` and `voice::*`
everywhere.

### Your other machines

Sign in with the same account on the other machine and open Team chat: it knows
you, and your channels are there. Who came with an invite makes one for the other
machine under **Your machines**, in the ADE, and pastes it in Team chat there.

Until you let the new machine in, it shows the open channels, which the whole
team can read, and how many private conversations wait. Nothing can be written
from it. It shows a code; the one you are on shows the same code and lets it in,
with your earlier private messages. The recovery code does that, too. A machine
that leaves the team by itself is taken off your list by your next machine that
connects.

You remove a machine under **Your machines**. It deletes its copy the next time
it connects, and when it comes back it reads nothing until it is let in, nor can
it start over in your name. This goes by its place on the team: with a new sign-in
to your account, or a new invite, it is a new machine again and reads the open
channels. If you lost a machine, end its sign-in to your account as well. On a
team with invites, have an admin remove you, and come back with a new invite.

Your machines tell you when another one asks to come in, or came in elsewhere.
If one that asks is not yours, press **Not mine**: it cannot ask again, nor start
over in your name. If one that came in is not yours, remove it.

### Your list, and a conversation

You arrange the list for yourself, on all your machines:

- A **star** puts a conversation at the top. **Move to section** puts it in a
  part of your own, such as "Release"; it stands in one of them at most, and
  moving it takes the star off. Take a section away and its conversations are
  back under Channels. An empty one is not shown, though it is still there to
  move to; to delete it, put something in it first. There can be 50.
- The list can show what is unread only, and sort by name: behind **Team chat**
  over it, in the iii app behind the chat's tile there. That and what you fold
  stay in this browser, or on this device in the iii app.
- Right-click a conversation, or hold it in the iii app, for its menu. It is also
  behind the name over the conversation, and on a phone behind **…** there. In the
  ADE a part of your own has one, too: right-click its name, or hold it.
- **Team chat** over the list has what is yours and the team's: your status, a
  pause, people, your machines, preferences and settings. The pen beside it
  begins a message, and in the ADE the **+** at **Channels** makes a channel.

**Browse channels** finds the channels you are not in, with or without the
accents. Archived ones stand at its end. A private channel is there only for who
is in it: not even the team's server knows what it is called. So two can have one
name, when somebody makes a channel that is called as a private one they are not
in. An agent or a command that names it is then asked for its id.

The details of a conversation say what it is for, what you are told of, its
people, pins and files. Whoever writes there can put up to 20
**bookmarks** over it, for everyone: links that begin with `https://`, `http://`
or `iii://`. When two people change them at once, the one who saves second is
told and looks again; when neither machine could know, the last one wins. Without
a connection the change goes out later. If you may not write there by then, the
conversation says why it was not saved, with the links you typed, to copy, until
you put that away.

On your machines the last change wins, too, so two at the same moment can leave a
conversation where the other machine put it. None is lost or listed twice.

### Writing

Mark words in the field as **bold** or `code`, in a list or a link, with the row
of buttons or by hand. After an `@`, a `#`, a `:` and, at the beginning, a `/`,
people, channels, emoji and commands are offered; in an open channel no private
one is. In the ADE the words look in the field as they will in the message. In
the iii app names are offered at the end of what you write. **Aa** has the marks,
and the arrow beside **Send** has **Send later**. On a computer the iii app sends
with Cmd+Enter or Ctrl+Enter, for there Enter begins a new line. Where a
conversation is encrypted, the field says so. A message has up to 12,000
characters, and you are told when few are left. The ADE offers to send a longer
text as a file.

- **Commands** do what you would press: `/me`, `/msg`, `/invite`, `/topic`,
  `/remind`, `/status`, `/pause`, `/mute` and `/leave`. A line with another name
  is not sent until you say that it is a message.
- **`@channel`** gives everybody in the conversation a notice, **`@here`** those
  who are active. From 10 people up you are asked first.
- **Drafts** wait on all your machines, sealed as what else is only yours. Text
  alone: files stay in the page where you attached them. What you wrote in the
  last minute is not replaced by what another machine has, unless that goes on
  from it. When somebody takes you out of a conversation, what you began there
  stays in **Drafts & sent**, to copy or delete. The ADE says that you are out,
  with what you were writing.
  Words that did not get to the worker yet are kept by the page or the app itself,
  on that device and not sealed, until they do.
- **Files**, up to 10 in a message, are dropped, pasted or chosen in the ADE. In
  the iii app **+** has **Photos, camera and files**, on a computer **Files from
  this computer**, in a version of the app that can choose them; an older one shows
  what others sent. Send at once if you like: the message goes when its files are
  there. One that you take out again is taken from the server, too (`file::drop`),
  and what was never sent goes after 7 days.
- **Something to press**: write "Thursday, Friday or Monday?" and press **Make it
  something they can press** over the buttons, or press **+** and **Make it**. The
  question then stands in the field, where you change its words and answers. **+**
  has the cards, too, under **From your workers**: a kind that is not ready says
  why, and without any there is no such part. The microphone records a voice
  message, or words for the field. A question and cards wait in the field on that
  device only.
- **In the menu of a message** are **Give it to an agent** and **Make a ticket of
  it**. What the agent writes stands over your field with **Send it**, **Change
  it** and **Drop it**: nobody else sees it before you send it.
- **Send later** holds text, up to 100 messages and a year ahead. The server does
  not hold them, for it could not read them: one of your machines has to be on at
  that time. One that was missed goes out late, up to 24 hours; after that it
  stays in **Drafts & sent**, marked "Not sent", until you send or delete it.
- **`:name:`** becomes the emoji of that name, `:tada:` or `:white_check_mark:`,
  also when an agent writes it.
- **The team's own emoji** are added in the picker of the ADE, by anybody: a
  picture, made 128×128 there, and a name. Who added one, or an admin, removes
  it, and its messages show the name again. The server sees them, as it does an
  open channel. A team has up to 500.

A **link** that you send gets a card with the title of its page. Your machine
reads the page, once, and sends what it found along; who reads the message asks
nothing of that site, and the site learns the address of your machine only. Not
asked for: anything that is not on the open web, a link with something that looks
like a key, and one that does something when opened, such as an invite. A machine
that reaches the web through a proxy alone makes no cards. Switch them off under
**Preferences**, or remove one from its message.

### Is it really them?

Each two people have a number, on the person's page. When both see the same,
nobody is in between, not even the server. If somebody's key changes, private
messages to them stop until you accept the new one: ask them first, in person or
on a call. Until then what is written, edited or deleted with the new key says
so, and a reaction, a pin, a bookmark, an emoji or a private channel's new name
made with it is not shown.

### When not everybody has updated

People update when they like, and what a newer version writes may be unknown to
an older one:

- This worker keeps what it does not know and shows nothing of it. Once you
  update, it stands in its place in the conversation, without a notice.
- When the people of a private channel changed in a way it does not know, nobody
  can write there from this machine until you update: a message could go to the
  wrong people.
- 0.1 dropped what it did not know. The first start after an update from it reads
  your conversations once more, in the background, and brings that back. So does
  the first one after 0.1 ran on this machine again for a while.
- What the team's server does not take yet is not offered.
- A question, a card and a voice message are in the text of the message, too, so a
  version that can not draw them shows them as words. A reaction with 1️⃣ to 5️⃣ on a
  question is an answer to it.

After an update the data on this machine is of the new version, and an older
chat-client may not open it.

### Find it again

The search takes words, in any order and without their accents, and filters. In
the ADE and in the iii app they are also buttons, **From**, **In**, **Date** and
**Has**, under the field:

| Typed | Finds |
|---|---|
| `release notes` | Messages with both words, or words that begin so |
| `"release notes"` | The two as they stand |
| `release -draft` | Without the second |
| `from:@bia`, `from:me` | What somebody wrote |
| `in:#general`, `in:@bia` | One channel, or your direct messages with somebody |
| `has:link`, `has:file`, `has:pin`, `is:saved` | What has one, is pinned, or you saved |
| `on:today`, `on:2026-12-01` | One day, where you are |
| `after:yesterday`, `after:7d`, `before:2026-12-01` | After or before a day; `7d` is seven days ago |

In the ADE a filter that you typed in full leaves the field and becomes its
button. What was found stays beside a message you open from it, and Escape
anywhere in the search leaves it.

A filter that names nobody, or no day, finds nothing and says why. **Files** has
the pictures, documents and links by name, **People** the team. The files of one
conversation are in its details.

The search looks through this machine's copy only. While older messages are still
on their way to it, it says so.

### Unreads, Activity and Later

- **Unreads** has every conversation with something new, but the muted ones, and
  its first messages.
  Reading there marks nothing. **Mark as read** and **Mark all as read** do, and
  **Undo** brings the marks back as they were, on your other machines, too. It
  shows up to 50 conversations at once, and up to 200 messages of each.
- **Activity** is what happened around you in the last 30 days: who named you,
  answered in your threads, reacted to what you wrote, or wrote one of your
  words. Once you looked, it is not new on any machine of yours.
- **Later** has the messages you saved and your reminders, of a message or of
  words of your own. What is due stands first. Done on one machine is done on
  all.

A reminder is told once on each machine that is on, also without a connection: by
the ADE where it is open, and by the iii app while Team chat is open there. While
your notices are paused, and in your quiet hours, it only counts in Later, and is
told when they end. A machine that was off tells it when it is back, unless you
were done with it elsewhere or it is a day old: then it only stands in Later. The
team's server knows nothing of it, so it cannot reach you with all your machines
off.

A saved message is not a copy. When it is deleted, or you left its conversation,
Later says so in its place.

### What is only yours

What you keep for yourself, such as a star, a saved message or a reminder, is on
all your machines, and the recovery code brings it back. It travels encrypted, in the conversation you have
with yourself, so the server sees that and when it changed, not what it is.

### Who is there, and what you are told of

Press your own name, under the list in the ADE, or the tile before "Team chat" in
the iii app, to set a status, to pause notices, to look away, and for your preferences. Press
somebody's name for theirs: what they do on the team, what time it is where they
are, their status, and the channels you are both in.

- **Active** means that the ADE, or Team chat in the iii app, was used on one of
  the person's machines in the last 10 minutes. It takes up to 5 seconds to reach
  the others. "Show me as away" holds on all your machines until you change it.
- **A status** goes away at the time you give it, also when none of your machines
  is on.
- **Pausing** stops the notices, not the messages. The others see a small moon
  beside your name, and a line over the field when they write to you. Quiet hours
  do the same every week, and nobody sees them.

A notice comes for a direct message, an answer in a thread you are in, your name,
`@channel`, one of your keywords, and `@here` while you are active. Choose more or
less for everything in your preferences, or for one conversation:

| | You are told of |
|---|---|
| All new messages | everything said there; in threads you are not in, only what names you or has a keyword |
| Mentions and direct messages | the list above; chosen for one direct conversation, only what names you, a keyword or your threads there |
| Nothing | nothing at all |
| Muted | only your name, `@channel`, and `@here` while you are active; the badge stays away for the rest |

Badges count what you did not read, also what you were not told of. A keyword
gives a notice and a line in **Activity**, and no number of its own. Notices and
their sound come from the ADE, while it is open in a browser; the iii app gives
none yet.

Your preferences are yours: they travel encrypted, and another machine of yours
follows in a second or two. Changed on two machines at the same moment, the last
one holds. Your status, your title, the time zone of your machine, whether you are
active and until when you paused are for the others, so the team's server sees
them. On a team whose server is older than this, there is no status, title or
who is active, and a pause is only on your own machines.

## Configuration

```yaml
data_path: data/chat-client   # this machine's copy, readable by its user only
server: ""                    # which team to open when this machine is on several, host[:port]
```

- This machine's copy is not encrypted on the disk. Use your system's disk
  encryption.
- A browser keeps a message on its own disk only while it cannot reach this
  machine, and drops it once this worker has it.

## Event functions

`chat-client::on-event` says what changed. Observe it with `{ "types": [...] }`
to hear only some:

| `type` | When |
|---|---|
| `arrived` | A message you are to be told of, by your preferences: a direct one, one that names you, one in your thread; `sound` says whether with a sound |
| `messages` | Messages are new or changed; `gone` lists the ones that were taken away |
| `reload` | Many changed at once: read the conversation again (`*`: all of them) |
| `lists` | Conversations, unread counts, people or waiting machines changed |
| `people` | Who is active, a status, a title or a pause changed: `people` has these people as they are now, and no list has to be read again |
| `reminded` | A reminder is due, and notices are not paused: `item` is what it is about, as `saved::list` has it; `sound` says whether with a sound |
| `emoji` | The team's own emoji changed |
| `personal` | What you keep for yourself changed; `keys` says what, and is empty when it is much |
| `typing` | Somebody is writing |
| `voice` | You speak into this machine: the `words` heard until now, `seconds`, and how loud it is as `level`, 0 to 100. They may come in another order: leave out one whose `seq` is lower than the last |
| `held` | What agents wrote for you to send changed in this `conversation`, or in this `thread` of it |
| `machine` | A machine of yours asks to come in (`waiting`), or came in from elsewhere |
| `status` | The connection, or where this machine stands, changed |

The events carry the text of private messages, so observe them only from workers
you trust with it.
