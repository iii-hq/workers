#!/usr/bin/env python3
"""A gh with one day of acme in it, for the tests of the reads and for a demo.

GH_TOKEN is the path of its state file, not a token; without one it is what the
file `~/active-login` holds. A state file with nothing in it, or with
`{"now": "2026-12-18T17:26:00Z"}`, becomes the day as it was then.
The GraphQL queries are carried out field by field over that state, and one
that asks for something the state does not have fails, so an answer has the
shape GitHub gives. What is written changes the state: a check that runs again
passes 45 seconds later.
"""
import csv
import datetime as dt
import fcntl
import json
import os
import re
import sys
import time

sys.dont_write_bytecode = True
import demo_work

UTC = dt.timezone.utc


def iso(t):
    return t.astimezone(UTC).strftime('%Y-%m-%dT%H:%M:%SZ')


def when(s):
    return dt.datetime.strptime(s, '%Y-%m-%dT%H:%M:%SZ').replace(tzinfo=UTC)


# ---- the day ----

PEOPLE = {
    'ana': {'__typename': 'User', 'login': 'ana', 'name': 'Ana'},
    'leo': {'__typename': 'User', 'login': 'leo', 'name': 'Leo'},
    'mira': {'__typename': 'User', 'login': 'mira', 'name': 'Mira'},
    'acme-agent': {'__typename': 'Bot', 'login': 'acme-agent', 'name': None, 'databaseId': 1042},
}
AGENT = 'acme-agent'
LABELS = {
    'bug': ('d73a4a', 'Something is not working'),
    'checkout': ('1d76db', 'From the cart to the payment'),
    'emails': ('fbca04', 'What we write to people'),
    'enhancement': ('0e8a16', 'Something new'),
    'good first issue': ('7057ff', 'Small, and well explained'),
    'idea': ('5319e7', 'To talk about'),
    'inventory': ('006b75', 'What the warehouse counts'),
    'performance': ('e11d48', 'Too slow, or too heavy'),
    'release 2.4': ('8b5cf6', 'Goes out today'),
    'search': ('d4a72c', 'Finding things'),
}
SHOT = 'https://github.com/user-attachments/assets/'
SHOTS = {
    'error': '0b5f7a52-9f1c-4d0e-8a33-51a1f0c3d101',
    'again': '1c6a8b63-0a2d-4e1f-9b44-62b2a1d4e202',
    'ok': '2d7b9c74-1b3e-4f20-8c55-73c3b2e5f303',
    'held': '3e8cad85-2c4f-4031-9d66-84d4c3f60404',
    'wide-error': '4f9dbe96-3d50-4142-8e77-95e5d4071505',
    'wide-again': '50aecfa7-4e61-4253-9f88-a6f6e5182606',
    'wide-ok': '61bfd0b8-5f72-4364-8a99-b707f6293707',
    'first': '72c0e1c9-6083-4475-9baa-c81807304808',
    'second': '83d1f2da-7194-4586-8cbb-d92918415909',
    'recording': '94e203eb-82a5-4697-9dcc-ea3a29526a0a',
}
BODY_482 = '''## What changes

The stock check gave up after 3 quick tries, so a slow `warehouse-api` became an error page in the checkout. Now it waits a little longer before each try, and the page says what is going on.

- **5 tries instead of 3**, with pauses of 1, 2, 4 and 8 seconds and a random part, so two syncs never retry together
- The checkout keeps the cart and the address
- After the fifth try the order is reserved, and the person gets an e-mail with the answer

## How to try it

1. Turn the warehouse off in staging: `inventory::pause-warehouse`
2. Open the checkout with two things in the cart
3. Turn it on again within 15 seconds

## What I did not touch

The nightly sync. It has its own retries, and nobody is waiting for it.

> Closes #478. Release 2.4 waits for this one.
'''
BODY_478 = f'''When `warehouse-api` takes more than a few seconds, the last step of the checkout becomes a blank page with “Something went wrong”. The cart and the address are gone, and going back does not bring them.

## How to see it

1. Put two things in the cart and write an address
2. Turn the warehouse off: `inventory::pause-warehouse`
3. Press Continue to payment

<img width="390" height="844" alt="The error page on a phone" src="{SHOT}{SHOTS['error']}">

## What I expected

To keep what I typed, and to know that **it is the stock** we are waiting for, not me.

> “I wrote my whole address twice and then I went to buy it somewhere else.” From support, this week.
'''
BODY_477 = '''The address form was one file of 600 lines that the checkout, the account page and the gift page each used a third of. It is now three pieces.

- `PostcodeField` looks the street up and fills it in
- `AddressLines` is what everybody shows
- `WhoReceives` is only in the checkout and in gifts

Nothing changes on the screen. Most of the lines only moved: start with `PostcodeField.tsx`, it is the only one with new code.
'''


def picture(alt, name):
    return f'![{alt}]({SHOT}{SHOTS[name]})'


ARTIFACT = [
    f'''The first try. It works, but the message is the one of the code, and nobody can touch the form while it waits.

## On a phone

| Before | After |
|---|---|
| {picture('A blank page: the cart and the address were gone', 'error')} | {picture('Red, with the name of the error. The form is off', 'first')} |
''',
    f'''Now it says what is going on, and the form stays as it was. The button still waits for the stock.

## On a phone

| Before | After |
|---|---|
| {picture('A blank page: the cart and the address were gone', 'error')} | {picture('A sentence instead of a code. The button is off', 'second')} |

{picture('It came back on the fourth try', 'ok')}

{picture('It never came. The order is kept', 'held')}
''',
    f'''Recorded on staging with the warehouse off for 7 seconds. The same cart in every picture: two mugs and a lamp.

## On a phone

| Before | After |
|---|---|
| {picture('A blank page: the cart and the address were gone', 'error')} | {picture('The address stays, and the button stays on', 'again')} |

{picture('It came back on the fourth try', 'ok')}

{picture('It never came. The order is kept', 'held')}

## On a computer

| Before | After |
|---|---|
| {picture('The same blank page', 'wide-error')} | {picture('The same message on a computer', 'wide-again')} |

## The recording

{SHOT}{SHOTS['recording']}
''',
]
TESTS = '''| Suite | Passed | New | Took |
|---|---|---|---|
| Unit | 212 | 4 | 0:58 |
| Integration | 38 | 1 | 2:21 |
| By hand, staging | 6 of 6 | 6 | 14:00 |

The new integration test turns the warehouse off for **7 seconds** and checks that the fourth try saves the stock.

Not tested: a warehouse that answers slowly but answers. It behaves as before.
'''
REPORT = '''<!doctype html><html lang="en"><meta charset="utf-8"><title>Orders lost with a slow warehouse</title>
<style>body{font:15px/1.5 system-ui;margin:20px;color:#1d1b16;background:#fff}h1{font-size:22px}output{font-size:34px;font-weight:600}input{width:100%}@media(prefers-color-scheme:dark){body{background:#0e0e0e;color:#ededed}}</style>
<h1>Orders lost with a slow warehouse</h1><p>120 orders in a minute, one every half second. The warehouse stops for a while.</p>
<label>It stops for <b id="d">7</b> seconds<input id="s" type="range" min="0" max="30" value="7"></label>
<p>Before <output id="a"></output> orders lost, now <output id="b"></output>.</p>
<script>const T=[1,3,7,15],s=document.getElementById("s");function f(){const d=+s.value;let a=0,b=0;for(let i=0;i<120;i++){const l=10+d-i/2;if(i/2>=10&&l>0){a++;if(!T.some(w=>w>=l))b++}}document.getElementById("d").textContent=d;document.getElementById("a").textContent=a;document.getElementById("b").textContent=b}s.oninput=f;f()</script></html>
'''
LOG = '''checkout.phone.spec.ts
  40  await page.press('Continue to payment')
> 41  await page.see('Everything is in stock')
Not seen after 30 s. The page said:
Try 5 of 5.
warehouse-api: 504 504 504 504 504
##[error]The banner was still there after 30 s: the warehouse answered 504 five times.
##[error]Process completed with exit code 1.'''


def new_file(text):
    lines = text.split('\n')
    return f'@@ -0,0 +1,{len(lines)} @@\n' + '\n'.join('+' + x for x in lines)


FILES_482 = [
    ('checkout/src/Checkout.tsx', 'modified', '''@@ -3,2 +3,3 @@
 import { AddressForm } from './AddressForm'
+import { StockBanner } from './StockBanner'
 import { Summary } from './Summary'
@@ -12,14 +13,10 @@ Checkout({ cart })
   const address = useAddress()
-  const stock = useStock(cart)
-  if (stock.error) {
-    clear(cart)
-    return <ErrorPage code={504} />
-  }
   return (
     <Page step="address">
+      <StockBanner />
       <AddressForm value={address} />
       <Summary cart={cart} />
-      <Button disabled={stock.loading}>
+      <Button onPress={goToPayment}>
         Continue to payment
       </Button>
     </Page>'''),
    ('checkout/src/StockBanner.tsx', 'added', new_file('''import { useRetry } from './useRetry'

const SAY = {
  waiting: 'We’re checking the stock again',
  ok: 'Everything is in stock',
  gaveUp: 'The warehouse isn’t answering',
}

export function StockBanner() {
  const { state, next, of } = useRetry()
  if (state === 'idle') return null
  return (
    <Banner kind={state} title={SAY[state]}>
      {state === 'waiting' &&
        `Try ${next} of ${of}.`}
      Your cart and address are kept.
    </Banner>
  )
}''')),
    ('inventory/src/backoff.ts', 'added', new_file('''// Milliseconds to wait before each try.
const FIRST = 1_000
const MOST = 8_000

export const waits = (tries: number) =>
  Array.from({ length: tries - 1 }, (_, n) =>
    jitter(Math.min(FIRST * 2 ** n, MOST)),
  )

// Up to a fifth more: never two at once.
function jitter(ms: number): number {
  return ms + Math.random() * ms * 0.2
}''')),
    ('inventory/src/sync.ts', 'modified', '''@@ -1,2 +1,3 @@
 import { ask } from './http'
+import { waits } from './backoff'
 import { save } from './stock'
@@ -38,8 +39,11 @@ sync(items)
   const asked = items.map((i) => i.sku)
-  for (let n = 0; n < 3; n++) {
+  const pauses = waits(5)
+  for (let n = 0; ; n++) {
     const res = await ask(API, asked)
     if (res.ok) return save(res.stock)
-    await sleep(200)
+    if (n === pauses.length) break
+    tell({ next: n + 2, of: 5 })
+    await sleep(pauses[n])
   }
-  throw new Error('sent no reply')
+  throw new NoReply(API, 5)
 }'''),
    ('inventory/test/sync.spec.ts', 'modified', '''@@ -20,5 +20,12 @@ describe('sync')
-  it('gives up after 3 tries', async () => {
-    warehouse.failsTimes(3)
+  it('gives up after 5 tries', async () => {
+    warehouse.failsTimes(5)
     await expect(sync(items)).rejects
-    expect(warehouse.asked).toBe(3)
+    expect(warehouse.asked).toBe(5)
   })
+
+  it('saves when the fourth works', async () => {
+    warehouse.failsTimes(3)
+    await sync(items)
+    expect(warehouse.asked).toBe(4)
+    expect(await stock('mug')).toBe(12)
+  })'''),
]
POOL = '''@@ -27,3 +28,6 @@ import { read } from './config'
 const { host, port } = read()
+// The server refuses the fifth connection.
 const pool = new Pool({
+  max: 4,
+  idle: 30_000,
   host,'''


class Day:
    """Builds the state: times are given as the clock of that Friday."""

    def __init__(self, now):
        self.now = now
        self.next_id = 9001

    def at(self, clock, days=0):
        h, m = map(int, clock.split(':'))
        return iso(self.now - dt.timedelta(days=days, minutes=14 * 60 + 26 - h * 60 - m))

    def ago(self, minutes):
        return iso(self.now - dt.timedelta(minutes=minutes))

    def id(self):
        self.next_id += 1
        return self.next_id

    def say(self, who, at, body):
        return {'__typename': 'IssueComment', 'fullDatabaseId': str(self.id()), 'author': who, 'body': body,
                'createdAt': at, 'isMinimized': False, 'minimizedReason': None}

    def review(self, who, at, state, body='', commit=None):
        return {'__typename': 'PullRequestReview', 'fullDatabaseId': str(self.id()), 'author': who, 'body': body,
                'submittedAt': at, 'createdAt': at, 'state': state, 'isMinimized': False,
                'minimizedReason': None, 'commit': {'oid': commit and commit + '0' * (40 - len(commit))}}

    def commit(self, sha, at, headline, who=AGENT):
        return {'__typename': 'PullRequestCommit', 'createdAt': at, 'commit': {
            'oid': sha + '0' * (40 - len(sha)), 'abbreviatedOid': sha, 'messageHeadline': headline,
            'committedDate': at, 'author': {'name': who, 'user': who}}}

    def thread(self, path, line, start=None, review=None, hunk='', resolved=False, said=()):
        return {'isResolved': resolved, 'isOutdated': False, 'path': path, 'line': line, 'startLine': start,
                'originalLine': line, 'diffSide': 'RIGHT', 'comments': [
                    {'fullDatabaseId': str(self.id()), 'author': who, 'body': body, 'createdAt': at,
                     'diffHunk': hunk, 'pullRequestReview': {'fullDatabaseId': review}} for who, at, body in said]}

    def checks(self, run, start, failed=None, names=(('Lint', 18), ('Unit tests', 72), ('Integration', 160), ('Build', 65), ('e2e phone', 252))):
        return [{'name': n, 'run': run, 'startedAt': start, 'seconds': s, 'conclusion': 'FAILURE' if n == failed else 'SUCCESS'} for n, s in names]

    def pull(self, repo, number, title, who, minutes, body, **more):
        opened = more.pop('opened', self.ago(minutes))
        sha = more.pop('sha', f'{number * 7919 % 0xfffffff:07x}')
        talk = more.pop('talk', None)
        if talk is None:
            talk = [self.commit(sha, opened, title, who)]
        checks = more.pop('checks', None)
        if checks is None:
            checks = self.checks(400000 + number, opened)
        return {'kind': 'pr', 'repo': repo, 'number': number, 'title': title, 'author': who, 'createdAt': opened,
                'updatedAt': max([opened] + [t.get('createdAt') or opened for t in talk]), 'body': body,
                'state': 'OPEN', 'draft': False, 'assignees': [], 'labels': [], 'milestone': None,
                'files': [], 'extra': [0, 0, 0], 'asked': [], 'threads': [], 'closes': [], 'conflicts': False,
                'auto': None, 'viewed': [], 'mergedAt': None, 'mergedBy': None, 'closedAt': None,
                'head': f'{who}/{number}', 'sha': sha, 'talk': talk, 'checks': checks, 'artifacts': [], **more}

    def issue(self, repo, number, title, who, minutes, body, labels=(), comments=0, **more):
        opened = more.pop('opened', self.ago(minutes))
        others = [p for p in ('leo', 'mira', 'ana') if p != who]
        talk = more.pop('talk', None)
        if talk is None:
            words = ['I can see it too.', 'It is the same on my phone.', 'It can wait for January.', 'I wrote down how to see it.', 'Thank you.']
            talk = [self.say(others[i % 2], self.ago(minutes * (comments - i) // (comments + 1)), words[i % 5]) for i in range(comments)]
        return {'kind': 'issue', 'repo': repo, 'number': number, 'title': title, 'author': who, 'createdAt': opened,
                'updatedAt': max([opened] + [t['createdAt'] for t in talk]), 'body': body, 'state': 'OPEN',
                'reason': None, 'assignees': [], 'labels': list(labels), 'milestone': None, 'talk': talk,
                'closedAt': None, **more}

    def items(self):
        at, ago, say = self.at, self.ago, self.say
        asked_change = self.review('mira', at('13:20'), 'CHANGES_REQUESTED', 'About [Checkout with a slow warehouse](https://github.com/acme/shop/pull/482/artifacts/1), version 2:\n\nThe button must stay on while we wait. People think that the page is stuck.', 'a7733e1')
        yes = self.review('mira', at('14:02'), 'APPROVED', 'Much better. I tried it with the warehouse off and on, on my phone.', '9f2c1ab')
        too_long = self.review('mira', at('12:31'), 'COMMENTED', '', '41d0e7c')
        leo_asks = self.review('leo', at('14:05'), 'CHANGES_REQUESTED')
        day = 1440
        pulls = [
            self.pull('shop', 482, 'Retry warehouse-api with backoff', AGENT, 0, BODY_482, opened=at('11:52'), sha='9f2c1ab',
                      head='warehouse-backoff', labels=['inventory', 'release 2.4'], milestone='Release 2.4', assignees=['ana'], closes=['shop#478'],
                      files=FILES_482, talk=[
                          self.commit('41d0e7c', at('11:50'), 'Wait longer before each try'),
                          too_long,
                          self.commit('a7733e1', at('12:58'), 'Say what is going on, in a sentence'),
                          asked_change,
                          self.commit('9f2c1ab', at('13:44'), 'Keep the button on while we wait'),
                          say(AGENT, at('13:46'), 'Done in `9f2c1ab`. Whoever presses it goes to the payment, and the answer of the stock arrives there. New pictures in [Checkout with a slow warehouse](https://github.com/acme/shop/pull/482/artifacts/1), version 3.'),
                          yes,
                          say('leo', at('14:10'), '2.4 waits for this, #481 and #470. The freeze starts at 16:00.')],
                      threads=[self.thread('inventory/src/sync.ts', 46, review=too_long['fullDatabaseId'], hunk=FILES_482[3][2].split('\n   }')[0], resolved=True, said=[
                          ('mira', at('12:31'), 'Adds up to 15 seconds. Is it not too long with somebody looking at the page?'),
                          (AGENT, at('12:40'), 'The page does not wait for it: they can go on to the payment. Only the sync waits.')])],
                      checks=self.checks(482001, at('13:48'), 'e2e phone', (('Lint', 18), ('Unit tests', 72), ('Integration', 160), ('Build', 65), ('e2e phone', 590))),
                      artifacts=[
                          {'number': 1, 'type': 'generic', 'name': 'Checkout with a slow warehouse', 'by': AGENT, 'versions': [
                              (at('11:58'), '41d0e7c', ARTIFACT[0]), (at('13:05'), 'a7733e1', ARTIFACT[1]), (at('13:49'), '9f2c1ab', ARTIFACT[2])]},
                          {'number': 2, 'type': 'embedded_html', 'name': 'Orders lost with a slow warehouse', 'by': AGENT, 'versions': [(at('13:06'), 'a7733e1', REPORT)]},
                          {'number': 3, 'type': 'generic', 'name': 'Test report', 'by': AGENT, 'versions': [
                              (at('12:06'), '41d0e7c', TESTS.replace('| 38 | 1 |', '| 37 | 0 |')), (at('13:49'), '9f2c1ab', TESTS)]}]),
            self.pull('shop', 481, 'Count the stock once a minute, not on every page', 'leo', 300, 'Every product page asked for the count again. Now one sync a minute writes it in `state`, and the pages read it there. The home page goes from 31 questions to one.',
                      labels=['inventory', 'release 2.4'], milestone='Release 2.4', asked=[('leo', 'mira', ago(290))], extra=[88, 41, 6]),
            self.pull('shop', 477, 'Split the address form', 'mira', 0, BODY_477, opened=at('17:40', 1), labels=['checkout'], asked=[('mira', 'ana', at('17:41', 1))],
                      files=[('checkout/src/address/PostcodeField.tsx', 'added', new_file('''import { useState } from 'react'
import { streetOf } from './postcode'

export function PostcodeField({ onStreet }) {
  const [code, setCode] = useState('')
  const [looking, setLooking] = useState(false)

  async function type(text: string) {
    setCode(text)
    if (text.replace(/\\D/g, '').length < 8) return
    setLooking(true)
    onStreet(await streetOf(text))
    setLooking(false)
  }

  return <Field label="Postcode" value={code} onChange={type} busy={looking} />
}'''))], extra=[294, 280, 11]),
            self.pull('shop', 474, 'Thumbnails in WebP', AGENT, 2 * day, 'Pictures weigh a third of what they did. The old ones stay until the new ones are checked, one folder at a time.', draft=True, labels=['performance'], extra=[140, 12, 9]),
            self.pull('shop', 470, 'Move to Postgres 17', 'leo', 3 * day, 'Needs `backup` to run once before and once after. I will take it out of 2.4 if #482 is late.', conflicts=True, labels=['release 2.4'], milestone='Release 2.4', extra=[61, 58, 7]),
            self.pull('shop', 463, 'Search by size and colour', 'mira', 4 * day, 'Two filters over the results. They are kept in the address, so a link opens with them on.', labels=['search'], extra=[210, 34, 8],
                      talk=[self.commit('5be0c21', ago(4 * day), 'Search by size and colour', 'mira'), self.review('leo', ago(2 * day), 'APPROVED', '', '5be0c21')]),
            self.pull('billing', 212, 'Invoice footer for 2027', AGENT, 0, 'The footer had the year typed in. It changes in the page and in the plain text version.', opened=at('09:12'), asked=[('leo', 'ana', at('09:20'))], files=[
                ('invoice/footer.html', 'modified', '@@ -14 +14 @@\n-© 2026 Acme Ltda\n+© 2027 Acme Ltda'), ('invoice/footer.txt', 'modified', '@@ -9 +9 @@\n-© 2026 Acme Ltda\n+© 2027 Acme Ltda')],
                checks=self.checks(212001, at('09:13'), names=(('Lint', 12), ('Tests', 64), ('PDF', 41)))),
            self.pull('billing', 209, 'Invoices in two currencies', 'leo', day, 'The customer’s currency first and ours under it, with the rate of the day of the sale.', labels=['enhancement'], extra=[172, 20, 6],
                      checks=self.checks(209001, ago(day), 'Tests', (('Lint', 12), ('Tests', 64), ('PDF', 41)))),
            self.pull('billing', 206, 'Charge again after a refused card', AGENT, 2 * day, 'After 1 day, 3 days and 7 days, and an e-mail before each one. It stops when the card changes.', asked=[(AGENT, 'leo', ago(2 * day))], extra=[96, 8, 5]),
            self.pull('mailer', 96, 'Keep at most 4 SMTP connections', 'ana', 0, 'The mail server refuses the fifth connection with a 421. The mailer now keeps a pool of 4 and lets the rest wait their turn, instead of opening one for each e-mail.', opened=at('13:38'), labels=['emails'],
                      files=[('mailer/src/smtp.ts', 'modified', POOL), ('mailer/test/smtp.spec.ts', 'modified', '''@@ -8,3 +8,6 @@ describe('smtp')
   it('sends', async () => {
     await send(receipt)
+    expect(server.open).toBeLessThanOrEqual(4)
   })''')], extra=[14, 4, 0],
                      talk=[self.commit('c40d1aa', at('13:36'), 'Keep at most 4 SMTP connections', 'ana'), leo_asks],
                      threads=[self.thread('mailer/src/smtp.ts', 31, review=leo_asks['fullDatabaseId'], hunk=POOL.rsplit('\n', 2)[0], said=[
                          ('leo', at('14:05'), 'Is this 4 for each copy of the mailer, or 4 for all? At lunch we run three copies, so this can still open 12.')])],
                      checks=self.checks(96001, at('13:39'), names=(('Lint', 9), ('Unit tests', 31), ('Integration', 88), ('Build', 22)))),
            self.pull('mailer', 93, 'Birthday e-mails, once a year', 'mira', 3 * day, 'Only for who said yes to them. At 9 in the morning of the person’s own zone.', labels=['enhancement'], extra=[120, 3, 5],
                      talk=[self.commit('77ab0c3', ago(3 * day), 'Birthday e-mails, once a year', 'mira'), self.review('leo', ago(2 * day), 'APPROVED', '', '77ab0c3')]),
            self.pull('docs', 58, 'How the freeze works', 'mira', day, 'When it starts, who can lift it, and what still goes in: fixes that somebody is losing money for.', asked=[('mira', 'leo', ago(day))], extra=[42, 0, 1], checks=self.checks(58001, ago(day), names=(('Links', 9),))),
            self.pull('shop', 475, 'Mailer waits its turn in the checkout', 'leo', 2 * day, 'The page no longer waits for the e-mail to leave.', labels=['emails'], extra=[30, 44, 3], state='MERGED', mergedAt=ago(day), mergedBy='ana', closedAt=ago(day), milestone='Release 2.4'),
            self.pull('shop', 471, 'Two mugs in one box', 'mira', 3 * day, 'The box was too large for one and too small for three.', extra=[12, 9, 2], state='MERGED', mergedAt=ago(2 * day), mergedBy='leo', closedAt=ago(2 * day)),
        ]
        issues = [
            self.issue('shop', 484, 'Stock says 3, the shelf says 0', 'mira', 36, 'The brass lamp shows 3 in stock and the warehouse has none since this morning. Two people bought it today. It may be the sync of 11:30 that never came.', ['bug', 'inventory'], 1),
            self.issue('shop', 483, 'Gift note is lost when you go back to the cart', 'leo', 120, 'Write a note, go back to change the quantity, come again: the note is empty. It happens on the phone and on the computer.', ['bug', 'checkout']),
            self.issue('shop', 480, 'Say how much is missing for free shipping', 'ana', 300, 'Free shipping starts at R$ 250 and nobody knows until the last page. A line in the cart, “R$ 32 more and shipping is free”.', ['enhancement', 'checkout'], 2),
            self.issue('shop', 479, 'The receipt has no order number in its subject', 'mira', 1140, 'People look for it in their mail by the number. “Your order at Acme” finds all of them.', ['emails', 'good first issue']),
            self.issue('shop', 478, 'Checkout shows an error page when the warehouse is slow', 'leo', 0, BODY_478, ['bug', 'checkout'], opened=at('18:12', 1), assignees=['ana'], talk=[
                say('mira', at('09:20'), 'Me too, twice, always around noon. And the address is gone when I go back.'),
                say(AGENT, at('11:53'), 'I opened #482. The page keeps what was typed, tries 5 times and says what it is waiting for. Pictures and a recording are in its artifacts.'),
                say('leo', at('12:02'), 'Three people wrote to support between 11:30 and 11:44. One of them gave up. @ana this should go in 2.4.')]),
            self.issue('shop', 476, 'Shoe sizes sort as text, 10 before 9', 'leo', day, 'In the filter of sizes: 10, 11, 36, 37, 8, 9.', ['bug', 'search', 'good first issue'], 1),
            self.issue('shop', 472, 'The first open of the checkout takes 4 seconds', 'mira', 2 * day, 'Only the first one of the day in each region. After that it is under one second.', ['performance', 'checkout'], 4),
            self.issue('shop', 469, 'Accept an address with no number', 'mira', 3 * day, 'Farms and some new streets have none. Today people type 0 and the courier calls us.', ['checkout'], 2),
            self.issue('shop', 465, 'Let each gift have its own address', 'ana', 4 * day, 'One order, three presents, three people. Today it takes three orders.', ['enhancement'], 5),
            self.issue('shop', 458, 'A dark product page', 'leo', 9 * day, 'The pictures already have no background. It would be a day of work and I would like to try.', ['idea'], 1),
            self.issue('shop', 451, 'Stock goes below zero after a refund', 'mira', 14 * day, 'A refund of an order that was never shipped takes the item off twice. The count of mugs was -2 on Monday.', ['bug', 'inventory'], 3),
            self.issue('shop', 440, 'Photos from some phones are upside down', 'leo', 21 * day, 'In the reviews. The picture is right in the phone and turns when we make the thumbnail.', ['bug'], 2),
            self.issue('shop', 473, 'The cart forgets the coupon', 'mira', 3 * day, 'It was the cookie. Fixed in #475.', ['bug'], 2, state='CLOSED', reason='COMPLETED', closedAt=ago(day)),
            self.issue('shop', 467, 'Sell by the metre', 'leo', 5 * day, 'We don’t sell anything by the metre.', ['idea'], 1, state='CLOSED', reason='NOT_PLANNED', closedAt=ago(3 * day)),
            self.issue('billing', 211, 'December invoices leave on the 31st, not the 1st', 'leo', day, 'The accountants asked for them in the same year.', ['release 2.4'], 2),
            self.issue('billing', 205, 'Refund receipt shows the gross total', 'leo', 0, 'A refund of R$ 118 for an order with a coupon says R$ 131 on the receipt, the price before the coupon. The money that goes back is right, only the paper is wrong.', ['bug'], opened=at('16:05', 2), assignees=['ana'], talk=[
                say('ana', at('16:20', 2), 'I have it. The order in the example is 10418.')]),
            self.issue('billing', 203, 'Show the tax by item, not only the sum', 'mira', 5 * day, 'Two customers with their own companies asked for it this month.', ['enhancement']),
            self.issue('billing', 198, 'The PDF has an empty second page', 'leo', 8 * day, 'Only when the order has exactly 14 items.', ['bug'], 1),
            self.issue('billing', 190, 'Send a copy to a second address', 'ana', 16 * day, 'For who buys and for who pays.', ['idea']),
            self.issue('mailer', 95, 'SMTP 421 too many connections', 'mira', 0, 'Since 13:11 the mail server closes the door on us with `421 too many connections`. Receipts leave, but late: 18 are waiting now, the oldest for 9 minutes.', ['bug', 'emails'], opened=at('13:24'), talk=[
                say('ana', at('13:41'), 'It opens one for each e-mail. I am on it.'),
                say('mira', at('13:51'), '@ana is #96 for this? I would rather not restart the mailer by hand while people are at lunch.')]),
            self.issue('mailer', 91, 'Stop after three refusals from the same address', 'leo', 5 * day, 'We are still writing to 140 addresses that do not exist.', ['enhancement'], 1),
            self.issue('mailer', 88, 'Accents are broken in old mail programs', 'mira', 9 * day, '“São Paulo” arrives as “S?o Paulo”.', ['bug'], 3),
            self.issue('mailer', 80, 'Preview an e-mail before it goes to everybody', 'ana', 20 * day, 'Send it to me first, then ask.', ['idea'], 2),
            self.issue('docs', 57, 'The page about refunds is from last year', 'leo', 4 * day, 'It still talks about the form on paper.', ['good first issue']),
            self.issue('docs', 55, 'Write down who answers what', 'ana', 8 * day, 'Leo has billing, Mira has the shop at lunch. It is only in our heads.', [], 1),
            self.issue('docs', 49, 'A drawing of how an order travels', 'mira', 17 * day, 'From the click to the courier, on one page.', ['idea']),
        ]
        return pulls + issues

    def state(self):
        evening = self.now + dt.timedelta(hours=4)
        january = self.now + dt.timedelta(days=17)
        return {
            'login': 'ana', 'next': 600, 'items': self.items(), 'id': self.next_id, 'calls': [],
            'rate': {'limit': 5000, 'remaining': 4210},
            'repos': {
                'shop': {'description': 'The shop of Acme: catalogue, cart and checkout', 'private': True, 'pushed': self.ago(42), 'milestones': [
                    {'number': 4, 'title': 'Release 2.4', 'dueOn': iso(evening), 'closed': 10}, {'number': 5, 'title': 'January', 'dueOn': iso(january), 'closed': 0}]},
                'billing': {'description': 'Invoices, refunds and cards', 'private': True, 'pushed': self.ago(314), 'milestones': []},
                'mailer': {'description': 'Every e-mail Acme sends', 'private': True, 'pushed': self.ago(50), 'milestones': []},
                'docs': {'description': 'How we work', 'private': False, 'pushed': self.ago(1440), 'milestones': []},
            },
        }


# ---- the state as GitHub's graph ----

class Missing(Exception):
    pass


class Refused(Exception):
    pass


class Graph:
    def __init__(self, state, now):
        self.s, self.now = state, now

    def labels(self):
        return {**LABELS, **self.s.get('labels', {})}

    def person(self, login):
        known = PEOPLE.get(login) or {'__typename': 'User', 'login': login, 'name': None}
        return {**known, 'avatarUrl': f'https://avatars.githubusercontent.com/{login}'}

    def find(self, repo, number, kind=None):
        for i in self.s['items']:
            if i['repo'] == repo and i['number'] == number and kind in (None, i['kind']):
                return i
        return None

    def checks(self, i):
        out = []
        for n, c in enumerate(i['checks']):
            start = when(c['startedAt'])
            end = start + dt.timedelta(seconds=c['seconds'])
            done = end <= self.now
            out.append({'__typename': 'CheckRun', 'databaseId': c['run'] * 10 + n, 'name': c['name'],
                        'status': 'COMPLETED' if done else c.get('status', 'IN_PROGRESS'), 'conclusion': c['conclusion'] if done else None,
                        'startedAt': c['startedAt'], 'completedAt': iso(end) if done else None,
                        # `link`: another service has its own, and so has what a job reports as a check.
                        'detailsUrl': c.get('link') or f"https://github.com/acme/{i['repo']}/actions/runs/{c['run']}/job/{c['run'] * 10 + n}",
                        # Every job is of GitHub's own app for Actions.
                        'checkSuite': {'app': {'databaseId': c['run'] if c.get('service') else 15368},
                                       'workflowRun': None if c.get('service') else {'databaseId': c['run'], 'event': 'pull_request', 'workflow': {'databaseId': 1, 'name': 'CI'}}}})
        return out

    def job(self, repo, number):
        """The check with this number, which is that of its job."""
        for i in self.s['items']:
            for n, c in enumerate(i['checks'] if (i['kind'], i['repo']) == ('pr', repo) else []):
                if c['run'] * 10 + n == number:
                    return c
        return None

    def requires(self, i):
        """`required` of a pull request: the first in the older protection of its branch, the others in a ruleset."""
        names = i.get('required', [])
        rule = {'__typename': 'RequiredStatusChecksParameters', 'requiredStatusChecks': [{'context': name} for name in names[1:]]}
        return {'refUpdateRule': {'requiredStatusCheckContexts': names[:1]} if names else None, 'rules': [{'parameters': None}, {'parameters': rule}] if names[1:] else []}

    def tie(self, ref):
        repo, number = ref.split('#')
        return self.find(repo, int(number))

    def milestone(self, repo, title):
        for m in self.s['repos'][repo]['milestones']:
            if m['title'] == title:
                items = [i for i in self.s['items'] if i['repo'] == repo and i['milestone'] == title]
                return {'number': m['number'], 'title': title, 'dueOn': m['dueOn'], 'openIssueCount': sum(i['state'] == 'OPEN' for i in items),
                        'closedIssueCount': m['closed'] + sum(i['state'] != 'OPEN' for i in items)}
        return None

    @staticmethod
    def comment_fields(row):
        return {**row, 'lastEditedAt': row.get('lastEditedAt'),
                'updatedAt': row.get('updatedAt') or row.get('createdAt'),
                'authorAssociation': row.get('authorAssociation') or 'NONE'}

    def talk(self, i):
        """The conversation with its people and addresses, the oldest first."""
        out = []
        for t in sorted(i['talk'], key=lambda t: t.get('createdAt') or ''):
            t = dict(t)
            for who in ('author', 'actor', 'assignee', 'requestedReviewer'):
                if isinstance(t.get(who), str):
                    t[who] = self.person(t[who])
            if t['__typename'] == 'PullRequestCommit':
                author = t['commit']['author']
                t['commit'] = {**t['commit'], 'author': {'name': author['name'], 'user': self.person(author['user']) if author['user'] else None}}
            if 'fullDatabaseId' in t:
                t = self.comment_fields(t)
                if t['__typename'] == 'PullRequestReview':
                    t['comments'] = t.get('comments') or []
                t.update(demo_work.of_comment(self, i, t, t['__typename']))
            if isinstance(t.get('closer'), str):
                t['closer'] = self.item(self.tie(t['closer']))
            if isinstance(t.get('source'), str):
                t['source'] = self.item(self.tie(t['source']))
            out.append(t)
        return out

    def opinions(self, i):
        last = {}
        for t in self.talk(i):
            if t['__typename'] == 'PullRequestReview' and t['state'] in ('APPROVED', 'CHANGES_REQUESTED', 'DISMISSED'):
                last[t['author']['login']] = t
        return list(last.values())

    def item(self, i):
        repo, number = i['repo'], i['number']
        kind = 'pull' if i['kind'] == 'pr' else 'issues'
        talk = self.talk(i)
        mine = i['author'] == self.s['login']
        node = {
            '__typename': 'PullRequest' if i['kind'] == 'pr' else 'Issue', 'id': f"{'PR' if i['kind'] == 'pr' else 'I'}_{repo}_{number}", 'number': number, 'title': i['title'],
            'url': f'https://github.com/acme/{repo}/{kind}/{number}', 'state': i['state'], 'createdAt': i['createdAt'], 'updatedAt': i['updatedAt'],
            'body': i['body'], 'repository': lambda: self.repo(repo),
            'author': self.person(i['author']), 'assignees': [self.person(a) for a in i['assignees']],
            'labels': [{'name': n, 'color': self.labels().get(n, ('ededed', ''))[0]} for n in i['labels']],
            'milestone': self.milestone(repo, i['milestone']), 'comments': [t for t in talk if t['__typename'] == 'IssueComment'],
            'timelineItems': talk, 'closedAt': i['closedAt'], 'locked': i.get('locked', False), 'viewerCanUpdate': True, 'viewerCanClose': i['state'] == 'OPEN', 'viewerCanReopen': i['state'] == 'CLOSED',
        }
        if i['kind'] == 'issue':
            ref = f'{repo}#{number}'
            node.update(stateReason=i['reason'], closedByPullRequestsReferences=lambda: [self.item(p) for p in self.s['items'] if p['kind'] == 'pr' and ref in p['closes']])
            return node
        checks, opinions = self.checks(i), self.opinions(i)
        states = {o['state'] for o in opinions}
        decision = 'CHANGES_REQUESTED' if 'CHANGES_REQUESTED' in states else 'APPROVED' if 'APPROVED' in states else 'REVIEW_REQUIRED'
        passed = all(c['conclusion'] == 'SUCCESS' for c in checks)
        merge = i.get('merge_state') or 'DIRTY' if i['conflicts'] or i.get('merge_state') else 'DRAFT' if i['draft'] else 'CLEAN' if passed and decision == 'APPROVED' else 'BLOCKED'
        added = sum(1 for _, _, p in i['files'] for x in p.split('\n') if x.startswith('+'))
        removed = sum(1 for _, _, p in i['files'] for x in p.split('\n') if x.startswith('-'))
        reviews = [o for o in opinions if o['author']['login'] == self.s['login']]
        waits = [who for _, who, _ in i['asked'] if who not in {o['author']['login'] for o in opinions}]
        requested = [{'__typename': 'ReviewRequestedEvent', 'createdAt': at, 'actor': self.person(by), 'requestedReviewer': self.person(who)} for by, who, at in i['asked']]
        node['timelineItems'] = sorted(talk + requested, key=lambda t: t['createdAt'])
        oid = i['sha'] + '0' * (40 - len(i['sha']))
        threads = []
        for t in i['threads']:
            comments = [{'isMinimized': False, 'minimizedReason': None, **self.comment_fields(c), 'author': self.person(c['author']), **demo_work.of_comment(self, i, c, 'PullRequestReviewComment')} for c in t['comments']]
            started = {'originalStartLine': t['startLine'], 'startDiffSide': t['diffSide'] if t['startLine'] else None, 'subjectType': 'LINE'}
            threads.append({**started, **t, 'id': demo_work.thread_id(i, t), 'viewerCanResolve': self.writes() and not t['isResolved'], 'viewerCanUnresolve': self.writes() and t['isResolved'], 'comments': [{**c, 'replyTo': comments[0] if n else None} for n, c in enumerate(comments)]})
        # GitHub works it out once somebody asks: `unsettled` more times it does not know.
        unknown = i['state'] != 'OPEN' or self.s.get('unsettled', 0) > 0
        merge = 'UNKNOWN' if self.s.get('unsettled', 0) > 0 else merge
        node.update(
            isDraft=i['draft'], additions=added + i['extra'][0], deletions=removed + i['extra'][1], changedFiles=len(i['files']) + i['extra'][2],
            mergeable='UNKNOWN' if unknown else 'CONFLICTING' if i['conflicts'] else 'MERGEABLE', mergeStateStatus=merge, reviewDecision=decision,
            autoMergeRequest={'mergeMethod': i['auto']} if i['auto'] else None, reviewRequests=[{'requestedReviewer': self.person(w)} for w in waits],
            latestOpinionatedReviews=opinions, reviewThreads=threads, reviews=[t for t in talk if t['__typename'] == 'PullRequestReview'], closingIssuesReferences=lambda: [self.item(self.tie(r)) for r in i['closes']],
            commits=self.commits(i, checks), headRefOid=oid, headRefName=i['head'], baseRefName=i.get('base', 'main'), baseRef=lambda: self.requires(i), isCrossRepository=False, isMergeQueueEnabled=bool(i.get('queue')), isInMergeQueue=bool(i.get('queue')),
            viewerMergeBodyText=i.get('merge_bodies', {}),
            mergeQueueEntry={'position': i['queue'], 'state': 'QUEUED'} if i.get('queue') else None,
            mergedAt=i['mergedAt'], mergedBy=self.person(i['mergedBy']) if i['mergedBy'] else None,
            mergeCommit={'abbreviatedOid': i['mergeSha'], 'oid': demo_work.oid(i['mergeSha']), 'parents': [{'oid': demo_work.BEFORE_MERGE}]} if i.get('mergeSha') else None, viewerDidAuthor=mine, viewerCanEnableAutoMerge=merge == 'BLOCKED' or 'merge_state' in i, viewerCanUpdateBranch=i['state'] == 'OPEN' and bool(i.get('behind')) and self.writes(),
            viewerLatestReview=reviews[-1] if reviews else None, baseRefOid='1' * 40, statusCheckRollup=self.rollup(checks),
            suggestedReviewers=[{'isAuthor': wrote, 'isCommenter': read, 'reviewer': self.person(who)} for who, wrote, read in i.get('suggested', [])],
            id=f'PR_{repo}_{number}',
            files=[{'path': p, 'viewerViewedState': 'VIEWED' if p in i['viewed'] else 'UNVIEWED'} for p, _, _ in i['files']])
        return node

    def writes(self):
        return self.s.get('permission', 'WRITE') == 'WRITE'

    def rollup(self, checks):
        ended = [c['conclusion'] for c in checks]
        state = 'FAILURE' if 'FAILURE' in ended else 'PENDING' if None in ended else 'SUCCESS'
        # A token that may not read checks gets a null for each.
        return {'state': state, 'contexts': [None] * len(checks) if self.s.get('checks_hidden') else checks} if checks else None

    def commits(self, i, checks):
        """statusCheckRollup is the last one's."""
        rollup = self.rollup(checks)
        found = [{'commit': {**t['commit'], 'statusCheckRollup': None}} for t in i['talk'] if t['__typename'] == 'PullRequestCommit']
        found = found or [{'commit': {'oid': i['sha'], 'abbreviatedOid': i['sha'], 'messageHeadline': i['title']}}]
        for c in found[:-1]:
            c['commit']['statusCheckRollup'] = {'contexts': self.checks({**i, 'checks': i['before'][c['commit']['abbreviatedOid']]})} if c['commit']['abbreviatedOid'] in i.get('before', {}) else None
        found[-1]['commit']['statusCheckRollup'] = rollup
        return found

    def repo(self, name):
        r = self.s['repos'].get(name)
        if r is None:
            return None
        return {
            **demo_work.wants(self, name),
            '__typename': 'Repository', 'id': f'R_{name}', 'nameWithOwner': f'acme/{name}', 'description': r['description'], 'url': f'https://github.com/acme/{name}',
            'isPrivate': r['private'], 'isArchived': r.get('archived', False), 'hasIssuesEnabled': True, 'viewerPermission': self.s.get('permission', 'WRITE'), 'pushedAt': r['pushed'],
            'squashMergeAllowed': True, 'mergeCommitAllowed': True, 'rebaseMergeAllowed': True, 'viewerDefaultMergeMethod': 'SQUASH', 'deleteBranchOnMerge': False, 'autoMergeAllowed': True,
            'pullRequests': lambda: [self.item(i) for i in self.s['items'] if i['repo'] == name and i['kind'] == 'pr'],
            'issues': lambda: [self.item(i) for i in self.s['items'] if i['repo'] == name and i['kind'] == 'issue'],
            'milestones': [self.milestone(name, m['title']) for m in r['milestones']],
            'labels': [{'name': n, 'color': c, 'description': d} for n, (c, d) in sorted(self.labels().items())],
            # `crowd` of the state: so many more, whom nobody knows.
            'assignableUsers': [self.person(p) for p in ('ana', 'leo', 'mira', *(f'c{n:03}' for n in range(self.s.get('crowd', 0))))],
            'mentionableUsers': [self.person(p) for p in ('ana', 'leo', 'mira', 'zoe')],
            'defaultBranchRef': None if self.s.get('headless') else {'name': 'main'}, 'ref': lambda qualifiedName: self.ref(name, qualifiedName), 'object': lambda expression=None, oid=None: self.ends(name, oid or expression),
        }

    def branches(self, repo):
        """By their names, the commit each ends at: main, and those of the open pull requests."""
        kept = self.s.setdefault('branches', {})
        if repo not in kept:
            kept[repo] = {'main': '1' * 40, **{i['head']: oid(i['sha']) for i in self.s['items'] if i['repo'] == repo and i['kind'] == 'pr' and i['state'] == 'OPEN'}}
        return kept[repo]

    def ref(self, repo, name):
        at = self.branches(repo).get(name.removeprefix('refs/heads/'))
        return at and {'__typename': 'Ref', 'id': f"REF_{repo}_{name.removeprefix('refs/heads/')}", 'target': {'oid': at}}

    def ends(self, repo, expression):
        if ':' in expression:
            return demo_work.folder(self, repo, expression.split(':', 1)[1])
        if expression == demo_work.LEFT:
            return {'__typename': 'Commit', 'oid': expression, '__call__': True, 'file': lambda path: demo_work.entry_at(self, repo, path, 'left')}
        found = self.branches(repo)
        at = expression if expression in found.values() else found.get('main' if expression == 'HEAD' else expression.removeprefix('refs/heads/'))
        return at and {'__typename': 'Commit', 'oid': at, '__call__': True, 'file': lambda path: demo_work.entry_at(self, repo, path)}

    def create_ref(self, given):
        repo, name = given['repositoryId'].removeprefix('R_'), given['name'].removeprefix('refs/heads/')
        if name in self.branches(repo):
            raise Refused('UNPROCESSABLE', f'A ref named "{given["name"]}" already exists in the repository.')
        self.branches(repo)[name] = given['oid']
        return {'ref': {'target': {'oid': given['oid']}}}

    def commit_to(self, given):
        """One that arrives in between is in `pushes`: a commit, by the branch it goes to."""
        _, repo, name = given['branch']['id'].split('_', 2)
        found = self.branches(repo)
        found.update(self.s.pop('pushes', {}))
        if found[name] != given['expectedHeadOid']:
            raise Refused('STALE_DATA', f'Expected branch to point to "{given["expectedHeadOid"]}" but it did not.  Pull and try again.')
        self.s.setdefault('commits', []).append(given)
        found[name] = f"{len(self.s['commits']):x}".rjust(40, 'c')
        for i in self.s['items']:
            if (i['repo'], i['kind'], i['state'], i.get('head')) == (repo, 'pr', 'OPEN', name):
                i['sha'] = found[name]
                i['talk'].append(Day(self.now).commit(found[name], iso(self.now), given['message']['headline'], self.s['login']))
        return {'commit': {'oid': found[name], 'url': f'https://github.com/acme/{repo}/commit/{found[name]}'}}

    def search(self, words):
        me, found = self.s['login'], []
        for i in self.s['items']:
            keep = True
            for w in re.findall(r'[\w-]+:"[^"]*"|\S+', words):
                no = w.startswith('-')
                k, _, v = w.lstrip('-').partition(':')
                v = v.replace('@me', me).strip('"').removeprefix('app/')
                node = self.item(i) if k in ('draft', 'review', 'status') else {}
                hit = {
                    'is': lambda: v in (i['kind'], 'open' if i['state'] == 'OPEN' else 'closed', 'merged' if i['state'] == 'MERGED' else 'unmerged'),
                    'draft': lambda: v == json.dumps(node.get('isDraft')),
                    'review': lambda: v == {'REVIEW_REQUIRED': 'required'}.get(node.get('reviewDecision'), str(node.get('reviewDecision')).lower()),
                    'status': lambda: v == str((node.get('statusCheckRollup') or {}).get('state')).lower(),
                    'repo': lambda: v == f"acme/{i['repo']}", 'author': lambda: v == i['author'], 'assignee': lambda: v in i['assignees'],
                    'mentions': lambda: any('@' + v in t.get('body', '') for t in i['talk'] + [i]), 'archived': lambda: True, 'sort': lambda: True,
                    'updated': lambda: self.item(i)['updatedAt'] <= v.removeprefix('<='),
                    'label': lambda: v in i['labels'],
                    'review-requested': lambda: i['kind'] == 'pr' and any(r['requestedReviewer']['login'] == v for r in self.item(i)['reviewRequests']),
                }.get(k, lambda: w.lower() in f"{i['title']} {i['number']} {i['body']} {i['author']}".lower())()
                keep = keep and (not hit if no else hit)
            if keep and ('is:open' not in words or i['state'] == 'OPEN'):
                found.append(self.item(i))
        # `repo:a repo:b` is either of them, on GitHub.
        repos = re.findall(r'repo:acme/(\S+)', words)
        if len(repos) > 1:
            rest = re.sub(r'\s*repo:\S+', '', words)
            found = [n for r in repos for n in self.search(f'{rest} repo:acme/{r}')]
        by = 'createdAt' if 'sort:created' in words else 'updatedAt'
        return sorted(found, key=lambda n: n[by], reverse='sort:created-asc' not in words)


# ---- GraphQL, as much of it as the worker writes ----

def parse(text):
    tokens = re.findall(r'\.\.\.|[A-Za-z_]\w*|\$\w+|"(?:[^"\\]|\\.)*"|-?\d+|[{}()\[\]:!=]', text)
    pos = 0

    def take(want=None):
        nonlocal pos
        t = tokens[pos]
        if want and t != want:
            raise Missing(f'expected {want}, found {t}')
        pos += 1
        return t

    def value():
        t = take()
        if t == '[':
            out = []
            while tokens[pos] != ']':
                out.append(value())
            take(']')
            return out
        if t == '{':
            out = {}
            while tokens[pos] != '}':
                k = take()
                take(':')
                out[k] = value()
            take('}')
            return out
        if t[0] == '"':
            return json.loads(t)
        if t[0] == '$':
            return ('var', t[1:])
        return int(t) if re.fullmatch(r'-?\d+', t) else {'true': True, 'false': False, 'null': None}.get(t, t)

    def selections():
        out = []
        take('{')
        while tokens[pos] != '}':
            if tokens[pos] == '...':
                take()
                if tokens[pos] == 'on':
                    take()
                    out.append(('on', take(), selections()))
                else:
                    out.append(('spread', take()))
                continue
            alias = name = take()
            if tokens[pos] == ':':
                take()
                name = take()
            args = {}
            if tokens[pos] == '(':
                take()
                while tokens[pos] != ')':
                    k = take()
                    take(':')
                    args[k] = value()
                take(')')
            out.append(('field', alias, name, args, selections() if tokens[pos] == '{' else None))
        take('}')
        return out

    fragments, operation = {}, None
    while pos < len(tokens):
        word = take()
        if word == 'fragment':
            name = take()
            take('on')
            fragments[name] = (take(), selections())
        else:
            while tokens[pos] != '{':
                take()
            operation = (word, selections())
    return operation, fragments


CONNECTION = {'nodes', 'edges', 'totalCount', 'pageInfo', 'issueCount', 'checkRunCountsByState', 'statusContextCountsByState'}
KINDS = {'Actor': {'User', 'Bot'}, 'Reactable': {'IssueComment', 'PullRequestReview', 'PullRequestReviewComment', 'Issue', 'PullRequest'}}


def points(query, variables):
    """GitHub's formula, as docs.github.com/graphql/overview/rate-limits-and-query-limits-for-the-graphql-api
    has it: the requests of each connection, one for every node it can be under, by a hundred."""
    (_, root), fragments = parse(query)

    def given(v):
        return variables.get(v[1]) if isinstance(v, tuple) else v

    def names(selections):
        for s in selections:
            yield from [s[2]] if s[0] == 'field' else names(s[2] if s[0] == 'on' else fragments[s[1]][1])

    def requests(selections, under):
        total = 0
        for s in selections:
            if s[0] != 'field':
                total += requests(s[2] if s[0] == 'on' else fragments[s[1]][1], under)
            elif s[4] is not None:
                args, many = s[3], under
                if 'ids' in args:
                    many = under * len(given(args['ids']))
                elif CONNECTION & set(names(s[4])):
                    total += under
                    many = under * (given(args.get('first') or args.get('last')) or 1)
                total += requests(s[4], many)
        return total
    return max(1, int(requests(root, 1) / 100 + 0.5))


def carry_out(graph, query, variables, host='github.com'):
    (word, root), fragments = parse(query)

    def fill(v):
        return variables.get(v[1]) if isinstance(v, tuple) else [fill(x) for x in v] if isinstance(v, list) else v

    def names(selections):
        for s in selections:
            if s[0] == 'field':
                yield s[2]
            else:
                yield from names(s[2] if s[0] == 'on' else fragments[s[1]][1])

    def connection(rows, name, args):
        if args.get('query') and name != 'search':
            words = args['query'].lower()
            rows = [r for r in rows if any(words in (r.get(k) or '').lower() for k in ('login', 'name', 'title', 'description'))]
        states = args.get('states')
        if states:
            rows = [r for r in rows if r.get('state', 'OPEN') in (states if isinstance(states, list) else [states])]
        if 'itemTypes' in args:
            wanted = {''.join(p.capitalize() for p in t.split('_')) for t in args['itemTypes']}
            rows = [r for r in rows if r['__typename'] in wanted]
        if 'orderBy' in args and args['orderBy']['field'] == 'UPDATED_AT':
            rows = sorted(rows, key=lambda r: r['updatedAt'], reverse=True)
        if name == 'closedByPullRequestsReferences' and args.get('includeClosedPrs') is False:
            rows = [r for r in rows if r['state'] == 'OPEN']
        total, runs = len(rows), {}
        if None in rows:
            errors.append({'type': 'FORBIDDEN', 'path': [*trail, 'nodes', 0], 'message': 'Resource not accessible by personal access token'})
        for r in rows if name == 'contexts' and None not in rows else ():
            state = r['conclusion'] or r['status']
            runs[state] = runs.get(state, 0) + 1
        before = 0
        if 'last' in args:
            end = int(args['before']) if args.get('before') else total
            before = max(0, end - args['last'])
            rows = rows[before:end]
        elif 'first' in args:
            before = int(args['after']) + 1 if args.get('after') else 0
            rows = rows[before:before + args['first']]
        # The cursor of a page's end is that of its last row.
        return {'nodes': rows, 'edges': [{'cursor': str(before + n), 'node': r} for n, r in enumerate(rows)], 'totalCount': total, 'issueCount': graph.s.get('found', total),
                'pageInfo': {'hasPreviousPage': before > 0, 'startCursor': str(before), 'hasNextPage': 'first' in args and total > before + args['first'], 'endCursor': str(before + len(rows) - 1) if rows else None},
                'checkRunCountsByState': [{'state': k, 'count': v} for k, v in runs.items()], 'statusContextCountsByState': []}

    def merge(into, new):
        for k, v in new.items():
            old = into.get(k)
            if isinstance(old, dict) and isinstance(v, dict):
                merge(old, v)
            elif isinstance(old, list) and isinstance(v, list) and all(isinstance(x, dict) for x in old + v):
                for a, b in zip(old, v):
                    merge(a, b)
            else:
                into[k] = v

    def select(obj, selections, out):
        for s in selections:
            if s[0] != 'field':
                on, inside = (s[1], s[2]) if s[0] == 'on' else fragments[s[1]]
                kind = obj.get('__typename')
                if kind is None or kind == on or kind in KINDS.get(on, ()):
                    select(obj, inside, out)
                continue
            _, alias, name, args, inside = s
            trail.append(alias)
            if name not in obj:
                raise Missing(f"no {name} on {obj.get('__typename', 'this')}")
            v = obj[name]
            args = {k: fill(x) for k, x in args.items()}
            if name == 'viewerMergeBodyText':
                v = v.get(args['mergeType'], '')
            v = v(**args) if name in ('search', 'nodes', 'repository', 'issueOrPullRequest', 'pullRequest', 'ref', 'object', 'node', 'file') and callable(v) and obj.get('__call__') else v() if callable(v) else v
            if isinstance(v, list) and inside and CONNECTION & set(names(inside)):
                v = connection(v, name, args)
            if inside is None:
                merge(out, {alias: v})
            elif isinstance(v, list):
                merge(out, {alias: [x and select(x, inside, {}) for x in v]})
            else:
                merge(out, {alias: None if v is None else select(v, inside, {})})
            trail.pop()
        return out

    def repository(owner, name):
        # One that has another name now is found by the old one too, and the search does not know that.
        # It takes either in any letter case.
        name = graph.s.get('renamed', {}).get(name.lower(), name.lower())
        r = graph.repo(name) if owner.lower() == 'acme' else None
        if r is None:
            errors.append({'type': 'NOT_FOUND', 'path': list(trail), 'message': f"Could not resolve to a Repository with the name '{owner}/{name}'."})
            return None

        def one(kind):
            def get(number):
                i = graph.find(name, number, kind)
                if i is None:
                    errors.append({'type': 'NOT_FOUND', 'path': list(trail), 'message': f'Could not resolve to a PullRequest with the number of {number}.'})
                return i and graph.item(i)
            return get
        return {**r, '__call__': True, 'issueOrPullRequest': one(None), 'pullRequest': one('pr')}

    def node(id):
        found = demo_work.node(graph, id)
        if found is None:
            errors.append({'type': 'NOT_FOUND', 'path': list(trail), 'message': f"Could not resolve to a node with the global id of '{id}'"})
        return found

    errors, trail = [], []
    # What GitHub keeps back, by the field: a kind of error and its words.
    kept = graph.s.get('withheld', {}).get(root[0][2])
    if kept:
        return {'data': {root[0][1]: None}, 'errors': [{'type': kept[0], 'path': [root[0][1]], 'message': kept[1]}]}
    if word == 'mutation':
        _, name, _, args, _ = root[0]
        write = {'createRef': graph.create_ref, 'createCommitOnBranch': graph.commit_to}.get(name)
        if write:
            try:
                return {'data': {name: write(fill(args['input']))}}
            except Refused as e:
                return {'data': {name: None}, 'errors': [{'type': e.args[0], 'path': [name], 'message': e.args[1]}]}
        given = {k: fill(v) for k, v in args['input'].items()}
        if name in demo_work.WRITES:
            try:
                return {'data': {name: demo_work.WRITES[name](graph, graph.now, given)}}
            except demo_work.Refused as e:
                return {'data': {name: None}, 'errors': [{'type': e.args[0], 'path': [name], 'message': e.args[1]}]}
        _, repo, number = given['pullRequestId'].split('_')
        viewed = graph.find(repo, int(number))['viewed']
        if given['path'] in viewed:
            viewed.remove(given['path'])
        if name == 'markFileAsViewed':
            viewed.append(given['path'])
        return {'data': {name: {'clientMutationId': None}}}

    def search(query, type, first, after=None):
        found, hidden = graph.search(query), graph.s.get('hidden', [])
        rows = [None if n['repository']()['nameWithOwner'] in hidden else n for n in found]
        if None in rows:
            errors.append({'type': 'FORBIDDEN', 'path': list(trail), 'message': 'Resource protected by organization SAML enforcement.'})
        return rows
    reset = graph.now.replace(minute=0, second=0) + dt.timedelta(hours=1)

    def by_id(ids):
        """Each time that this is asked GitHub is one step nearer to knowing whether they can go in."""
        graph.s['unsettled'] = max(0, graph.s.get('unsettled', 0) - 1)
        parts = [i.split('_') for i in ids]
        found = [graph.find(repo, int(number), 'pr' if kind == 'PR' else 'issue') for kind, repo, number in parts]
        for n, i in enumerate(found):
            if i is None:
                errors.append({'type': 'NOT_FOUND', 'path': ['nodes', n], 'message': f"Could not resolve to a node with the global id of '{ids[n]}'"})
        return [i and graph.item(i) for i in found]
    top = {
        '__call__': True, 'viewer': {**PEOPLE[graph.s['login']], 'url': f"https://{host}/{graph.s['login']}", 'repositoriesContributedTo': lambda: sorted((graph.repo(r) for r in graph.s['repos']), key=lambda r: r['pushedAt'], reverse=True)},
        'rateLimit': {'resetAt': iso(reset), 'cost': points(query, variables), **graph.s['rate']}, 'repository': repository, 'search': search, 'nodes': by_id,
        'node': node,
    }
    data = select(top, root, {})
    return {'data': data, **({'errors': errors} if errors else {})}


# ---- the command line ----

def flags(args, single=()):
    """gh's flags: `--label a --label b` gives lists, `--approve` True."""
    out, plain, n = {}, [], 0
    while n < len(args):
        a = args[n]
        if not a.startswith('-'):
            plain.append(a)
        elif a in single:
            out[a] = True
        else:
            n += 1
            out.setdefault(a, []).append(args[n])
        n += 1
    return out, plain


CELL = '("([^"]|"")*"|[^",]*)'


def rows(given):
    """What `--add-label a,b` names: gh reads each as a row of a CSV file."""
    out = []
    for text in given:
        if not re.fullmatch(f'{CELL}(,{CELL})*', text):
            fail(f'invalid argument {json.dumps(text)} for "--add-label" flag: parse error on line 1, column 4: bare " in non-quoted-field')
        out += next(csv.reader([text]), [])
    return out


SINGLE = ('--approve', '--request-changes', '--comment-review', '--squash', '--merge', '--rebase', '--auto', '--disable-auto', '--delete-branch',
          '--remove-milestone', '--undo', '--failed', '--log-failed', '--draft', '--paginate', '--include')


def already(item, words):
    """Ends well with a warning and nothing done, as the real one does."""
    kind, title = ('Pull request', '') if item['kind'] == 'pr' else ('Issue', f" ({item['title']})")
    print(f"! {kind} acme/{item['repo']}#{item['number']}{title} {words}", file=sys.stderr)


def fail(say, code=1):
    print(say, file=sys.stderr)
    sys.exit(code)


def refuse(status, message, *errors):
    """`gh api` 2.107 on a refusal: GitHub's body on stdout, `gh: message (HTTP nnn)` on stderr."""
    print(json.dumps({'message': message, **({'errors': list(errors)} if errors else {}), 'documentation_url': 'https://docs.github.com/rest', 'status': str(status)}))
    fail(f'gh: {message} (HTTP {status})')


def unprocessable(*errors):
    refuse(422, 'Unprocessable Entity', *errors)


def comment(day, item, body, now, kind='IssueComment', **more):
    day['id'] += 1
    row = {'__typename': kind, 'fullDatabaseId': str(day['id']), 'author': day['login'], 'body': body, 'createdAt': iso(now),
           'isMinimized': False, 'minimizedReason': None, **more}
    item['talk'].append(row)
    item['updatedAt'] = iso(now)
    return f"https://github.com/acme/{item['repo']}/{'pull' if item['kind'] == 'pr' else 'issues'}/{item['number']}#issuecomment-{row['fullDatabaseId']}"


def merge_in(state, graph, item, now):
    item.update(state='MERGED', mergedAt=iso(now), closedAt=iso(now), mergedBy=state['login'], mergeSha='e81f0d2', auto=None)
    item['talk'].append({'__typename': 'MergedEvent', 'createdAt': iso(now), 'actor': state['login'], 'commit': {'abbreviatedOid': 'e81f0d2'}})
    for ref in item['closes']:
        tied = graph.tie(ref)
        if tied['state'] == 'OPEN':
            tied.update(state='CLOSED', reason='COMPLETED', closedAt=iso(now))
            tied['talk'].append({'__typename': 'ClosedEvent', 'createdAt': iso(now), 'actor': state['login'], 'stateReason': 'COMPLETED', 'closer': f"{item['repo']}#{item['number']}"})


def edit(graph, item, f, me):
    if '--add-assignee' in f or '--remove-assignee' in f:
        # The real one sends the list as it read it: whom somebody else assigned meanwhile is gone.
        item.pop('meanwhile', None)
    given = {flag: [x.replace('@me', me) if 'assignee' in flag else x for x in rows(f.get(flag, []))] for flag in ('--add-label', '--remove-label', '--add-assignee', '--remove-assignee')}
    known = {'label': graph.labels(), 'assignee': PEOPLE}
    for flag, names in given.items():
        for name in names:
            if name not in known[flag.split('-')[-1]]:
                fail(f"failed to update https://github.com/acme/{item['repo']}/issues/{item['number']}: '{name}' not found\nfailed to update 1 issue")
    for key, what in (('labels', 'label'), ('assignees', 'assignee')):
        item[key] += [x for x in given[f'--add-{what}'] if x not in item[key]]
        item[key] = [x for x in item[key] if x not in given[f'--remove-{what}']]
    for flag, key in (('--title', 'title'), ('--body', 'body'), ('--milestone', 'milestone')):
        if flag in f:
            item[key] = f[flag][0]
    if '--remove-milestone' in f:
        item['milestone'] = None


def oid(sha):
    return sha + '0' * (40 - len(sha))


def reviewed(state, item, kind, body, now, commit=None, comments=()):
    """Refuses what GitHub refuses, and keeps the review with its commit."""
    commits = [oid(item['sha'])] + [t['commit']['oid'] for t in item['talk'] if t['__typename'] == 'PullRequestCommit']
    changed = {p for p, _, _ in item['files']}
    if commit is not None and commit not in commits:
        unprocessable('The commit_id is not part of the pull request')
    if kind != 'COMMENTED' and item['author'] == state['login']:
        unprocessable('Review Can not approve your own pull request' if kind == 'APPROVED' else 'Review Can not request changes on your own pull request')
    if not body and (kind == 'CHANGES_REQUESTED' or kind == 'COMMENTED' and not comments):
        unprocessable('Body can not be blank')
    if any(c['path'] not in changed for c in comments):
        unprocessable('Pull request review thread path is invalid')
    return comment(state, item, body, now, 'PullRequestReview', state=kind, submittedAt=iso(now), commit={'oid': commit or commits[0]})


def job(state, graph, now, repo, number, log):
    """One of Actions: what it is with its steps, or all that it printed."""
    c = graph.job(repo, number)
    if c is None or log and state.get('no_logs'):
        refuse(404, 'Not Found')
    start = when(c['startedAt'])
    end = start + dt.timedelta(seconds=c['seconds'])
    second, last = dt.timedelta(seconds=1), end - 5 * dt.timedelta(seconds=1)
    steps = [('Set up job', start, start, 'SUCCESS', 'Ready'), ('Run the tests', start + 2 * second, last, c['conclusion'], c.get('log', LOG)),
             ('Clean up', last + 2 * second, end, 'SUCCESS', 'Post job cleanup.')]
    if log:
        print('\ufeff' + '\n'.join(f'{iso(at)[:-1]}.1234567Z {line}' for _, at, _, _, said in steps for line in said.split('\n')))
        return
    done = end <= now
    print(json.dumps({'id': number, 'run_id': c['run'], 'name': c['name'], 'status': 'completed' if done else 'in_progress', 'conclusion': c['conclusion'].lower() if done else None,
                      'steps': [{'name': name, 'number': n + 1, 'status': 'completed', 'conclusion': how.lower(), 'started_at': iso(at), 'completed_at': iso(to)}
                                for n, (name, at, to, how, _) in enumerate(steps)] if done else []}))


def rest(state, graph, now, args, stdin):
    f, plain = flags(args, SINGLE)
    path, method = plain[0].split('?')[0], f.get('-X', ['GET'])[0]
    try:
        answer = demo_work.rest(graph, now, comment, plain[0], method, stdin)
    except demo_work.Refusal as e:
        refuse(*e.args)
    if answer is not None:
        field = f.get('--jq', ['.'])[0][1:]
        print(answer[field] if field else json.dumps(answer))
        return
    m = re.fullmatch(r'repos/acme/([\w-]+)/issues/(\d+)', path)
    found = m and method == 'GET' and next((i for i in state['items'] if i['repo'] == m[1] and i['number'] == int(m[2])), None)
    if found:
        print(json.dumps({'number': found['number'], 'body': found['body'] or None}))
        return
    m = re.fullmatch(r'repos/acme/([\w-]+)/pulls/(\d+)', path)
    if m and method == 'GET' and graph.find(m[1], int(m[2]), 'pr'):
        item = graph.find(m[1], int(m[2]), 'pr')
        found = {'head': {'sha': oid(item['sha'])}, 'base': {'ref': item.get('base', 'main')}, **demo_work.asked(graph, item)}
        found['state'] = 'open' if item['state'] == 'OPEN' else 'closed'
        found['mergeable_state'] = graph.item(item)['mergeStateStatus'].lower()
        # GitHub works it out once somebody asked.
        if item.pop('settles', None):
            found['mergeable_state'] = 'unknown'
        asked = f.get('--jq', [''])[0]
        if asked in ('.head.sha', '.base.ref'):
            _, side, field = asked.split('.')
            print(found[side][field])
        else:
            print(json.dumps(found))
        return
    if path == 'user':
        print(state['login'])
        return
    m = re.fullmatch(r'repos/acme/([\w-]+)/actions/jobs/(\d+)(/logs)?', path)
    if m and method == 'GET':
        return job(state, graph, now, m[1], int(m[2]), bool(m[3]))
    if path == 'rate_limit':
        rate = {'resetAt': iso(now), **state['rate']}
        print(json.dumps({'resources': {'graphql': {'limit': rate['limit'], 'remaining': rate['remaining'], 'reset': int(when(rate['resetAt']).timestamp())}}}))
        return
    m = re.fullmatch(r'repos/acme/([\w-]+)/pulls/(\d+)/(.+)', path)
    item = m and graph.find(m[1], int(m[2]), 'pr')
    if not item:
        refuse(404, 'Not Found')
    what = m[3]
    url = f"https://github.com/acme/{item['repo']}/pull/{item['number']}"
    if what == 'files':
        size, page = (int(re.search(rf'[?&]{key}=(\d+)', plain[0])[1]) for key in ('per_page', 'page'))
        print(json.dumps([{'filename': p, 'status': s, 'additions': sum(x.startswith('+') for x in d.split('\n')), 'deletions': sum(x.startswith('-') for x in d.split('\n')),
                           'patch': d, 'sha': item['sha'], 'blob_url': f"https://github.com/acme/{item['repo']}/blob/{oid(item['sha'])}/{p}", **({'previous_filename': item['was'][p]} if p in item.get('was', {}) else {})} for p, s, d in item['files'][(page - 1) * size:page * size]]))
        if page == item.get('pushed_after'):
            # Somebody pushes while the rest is still being read.
            item['sha'] = 'eeeeeee'
    elif what == 'artifacts' or re.fullmatch(r'artifacts/\d+', what):
        if state.get('no_artifacts'):
            refuse(404, 'Not Found')
        def card(a, v):
            at, commit, body = v
            return {'id': a['number'], 'number': a['number'], 'type': a['type'], 'name': a['name'], 'body': body, 'commit_oid': commit + '0' * 33,
                    'creator': {'login': a['by']}, 'updated_by_actor': {'login': a['by']}, 'created_at': a['versions'][0][0], 'updated_at': at}
        if what == 'artifacts':
            print(json.dumps([card(a, a['versions'][-1]) for a in item['artifacts']]))
            return
        a = next((a for a in item['artifacts'] if a['number'] == int(what[10:])), None)
        if a is None:
            refuse(404, 'Not Found')
        print(json.dumps({'artifact': card(a, a['versions'][-1]), 'has_next_page': False, 'versions': [
            {'version': n + 1, 'name': a['name'], 'body': v[2], 'commit_oid': v[1] + '0' * 33, 'created_at': v[0], 'actor': {'login': a['by']}}
            for n, v in reversed(list(enumerate(a['versions'])))]}))
    elif what == 'reviews' and method == 'POST':
        given = json.loads(stdin)
        kind = {'APPROVE': 'APPROVED', 'REQUEST_CHANGES': 'CHANGES_REQUESTED', 'COMMENT': 'COMMENTED'}[given['event']]
        comments = given.get('comments', [])
        print(reviewed(state, item, kind, given.get('body', ''), now, given.get('commit_id'), comments))
        for c in comments:
            state['id'] += 1
            side = c.get('side', 'RIGHT')
            item['threads'].append({'isResolved': False, 'isOutdated': False, 'path': c['path'], 'line': c['line'], 'startLine': c.get('start_line'), 'originalLine': c['line'],
                                    'diffSide': side, 'startDiffSide': c.get('start_side', side) if 'start_line' in c else None, 'comments': [{'fullDatabaseId': str(state['id']), 'author': state['login'], 'body': c['body'],
                                                                                     'createdAt': iso(now), 'diffHunk': '', 'pullRequestReview': {'fullDatabaseId': item['talk'][-1]['fullDatabaseId']}}]})
    elif what == 'requested_reviewers' and method == 'POST':
        given = json.loads(stdin)
        if item['author'] in given['reviewers']:
            unprocessable('Review cannot be requested from pull request author.')
        if any(who not in PEOPLE for who in given['reviewers']) or given.get('team_reviewers'):
            unprocessable(f"Reviews may only be requested from collaborators. One or more of the users or teams you specified is not a collaborator of the acme/{item['repo']} repository.")
        item['asked'] += [(state['login'], who, iso(now)) for who in given['reviewers']]
        item['updatedAt'] = iso(now)
        print(json.dumps({'number': item['number']}))
    elif re.fullmatch(r'reviews/\d+/dismissals', what) and method == 'PUT':
        review = next((t for t in item['talk'] if t.get('fullDatabaseId') == what.split('/')[1]), None)
        if review is None:
            refuse(404, 'Not Found')
        review['state'] = 'DISMISSED'
        print(url)
    elif re.fullmatch(r'comments/\d+/replies', what) and method == 'POST':
        body = f['-f'][0].partition('=')[2]
        for t in item['threads']:
            if t['comments'][0]['fullDatabaseId'] == what.split('/')[1]:
                state['id'] += 1
                t['comments'].append({'fullDatabaseId': str(state['id']), 'author': state['login'], 'body': body, 'createdAt': iso(now), 'diffHunk': '', 'pullRequestReview': None})
                item['updatedAt'] = iso(now)
                print(url)
                return
        refuse(404, 'Not Found')
    else:
        refuse(404, 'Not Found')


def command(state, graph, now, argv, stdin):
    verb, args = ' '.join(argv[:2]), argv[2:]
    if argv[0] == 'api':
        sys.stdout = demo_work.Rewritten(sys.stdout)
    if verb == 'auth token':
        print(os.environ['GH_TOKEN'])
        return
    if verb == 'api graphql':
        given = json.loads(stdin)
        # Without a host it goes to gh's own: `own` of the state, when its only login is there.
        own = state.get('own') or os.environ.get('GH_HOST') or 'github.com'
        host = args[args.index('--hostname') + 1] if '--hostname' in args else own
        # One that is listed by another name than it gives itself.
        host = state.get('aliases', {}).get(host, host)
        answer = carry_out(graph, given['query'], given.get('variables', {}), host)
        state.setdefault('points', []).append(points(given['query'], given.get('variables', {})))
        print(json.dumps(answer))
        if answer.get('errors'):
            fail('gh: ' + answer['errors'][0]['message'])
        return
    if argv[0] == 'api':
        return rest(state, graph, now, argv[1:], stdin)
    single = SINGLE + (('--comment',) if verb == 'pr review' else ())
    f, plain = flags(args, single)
    repo = f.get('-R', f.get('--repo', ['']))[0].split('/')[-1]
    number = int(plain[0]) if plain and plain[0].isdigit() else 0
    if verb == 'run rerun' and '--job' in f:
        # The job alone, whatever run is named beside it.
        again = graph.job(repo, int(f['--job'][0]))
        if again is None:
            fail('failed to get job: HTTP 404: Not Found')
        again.update(startedAt=iso(now), seconds=45, conclusion='SUCCESS')
        return
    if verb in ('run rerun', 'run view'):
        found = [i for i in state['items'] if i['kind'] == 'pr' and any(c['run'] == number for c in i['checks'])]
        if not found:
            fail('failed to get run: HTTP 404: Not Found')
        for c in found[0]['checks']:
            if verb == 'run view' and c['conclusion'] == 'FAILURE':
                for line in LOG.split('\n'):
                    print(f"{c['name']}\tRun the tests\t{c['startedAt'][:-1]}.1234567Z {line}")
            elif verb == 'run rerun' and (c['conclusion'] == 'FAILURE' or '--failed' not in f):
                c.update(startedAt=iso(now), seconds=45, conclusion='SUCCESS')
        return
    if verb == 'issue create':
        labels = rows(f.get('--label', []))
        for name in labels:
            if name not in graph.labels():
                fail(f"could not add label: '{name}' not found")
        milestone = f.get('--milestone', [None])[0]
        if milestone and not graph.milestone(repo, milestone):
            fail(f"could not add to milestone '{milestone}': '{milestone}' not found")
        new = Day(now).issue(repo, state['next'], f['--title'][0], state['login'], 0, f['--body'][0], labels,
                             milestone=milestone, assignees=[a.replace('@me', state['login']) for a in rows(f.get('--assignee', []))], opened=iso(now), talk=[])
        state['next'] += 1
        state['items'].append(new)
        print(f"https://github.com/acme/{repo}/issues/{new['number']}")
        return
    item = graph.find(repo, number)
    if item is None:
        fail(f'GraphQL: Could not resolve to an issue or pull request with the number of {number}. (repository.issue)')
    url = f"https://github.com/acme/{repo}/{'pull' if item['kind'] == 'pr' else 'issues'}/{number}"
    if verb in ('issue comment', 'pr comment'):
        print(comment(state, item, f['--body'][0], now))
    elif verb in ('issue edit', 'pr edit'):
        edit(graph, item, f, state['login'])
        print(url)
    elif verb == 'issue close' and item['state'] == 'CLOSED':
        already(item, 'is already closed')
    elif verb == 'issue reopen' and item['state'] == 'OPEN':
        already(item, 'is already open')
    elif verb == 'issue close':
        if '--comment' in f:
            comment(state, item, f['--comment'][0], now)
        reason = f.get('--reason', ['duplicate' if '--duplicate-of' in f else 'completed'])[0].upper().replace(' ', '_')
        if '--duplicate-of' in f and reason != 'DUPLICATE':
            fail('`--duplicate-of` can only be used with `--reason duplicate`')
        item['duplicate_of'] = f.get('--duplicate-of', [None])[0]
        item.update(state='CLOSED', reason=reason, closedAt=iso(now))
        item['talk'].append({'__typename': 'ClosedEvent', 'createdAt': iso(now), 'actor': state['login'], 'stateReason': reason, 'closer': None})
    elif verb == 'issue reopen':
        item.update(state='OPEN', reason='REOPENED', closedAt=None)
        item['talk'].append({'__typename': 'ReopenedEvent', 'createdAt': iso(now), 'actor': state['login']})
    elif verb == 'pr review':
        kind = 'APPROVED' if '--approve' in f else 'CHANGES_REQUESTED' if '--request-changes' in f else 'COMMENTED'
        reviewed(state, item, kind, f.get('--body', [''])[0], now)
    elif verb == 'pr ready':
        undo = '--undo' in f
        if item['state'] != 'OPEN':
            fail(f'X Pull request acme/{repo}#{number} is closed. Only draft pull requests can be marked as "ready for review"')
        if item['draft'] == undo:
            return already(item, 'is already "in draft"' if undo else 'is already "ready for review"')
        item.update(draft=undo, updatedAt=iso(now))
        item['talk'].append({'__typename': 'ConvertToDraftEvent' if undo else 'ReadyForReviewEvent', 'createdAt': iso(now), 'actor': state['login']})
        now_is = 'converted to "draft"' if undo else 'marked as "ready for review"'
        print(f"\u2713 Pull request acme/{repo}#{number} is {now_is}", file=sys.stderr)
    elif verb == 'pr merge':
        node = graph.item(item)
        if item['state'] == 'MERGED' and '--disable-auto' not in f:
            return already(item, 'was already merged')
        if item['state'] == 'CLOSED':
            fail('GraphQL: Pull Request is closed (mergePullRequest)')
        if f.get('--match-head-commit', [oid(item['sha'])])[0] != oid(item['sha']):
            fail('GraphQL: Head branch was modified. Review and try the merge again. (mergePullRequest)')
        if '--disable-auto' in f:
            if not item['auto']:
                fail("GraphQL: Can't disable auto-merge for this pull request. (disablePullRequestAutoMerge)")
            item['auto'] = None
        elif node['mergeStateStatus'] == 'CLEAN':
            merge_in(state, graph, item, now)
        elif '--auto' in f:
            item['auto'] = 'MERGE' if '--merge' in f else 'REBASE' if '--rebase' in f else 'SQUASH'
        else:
            fail('X Pull request acme/%s#%d is not mergeable: the base branch policy prohibits the merge.' % (repo, number))
    elif verb == 'pr revert' and item['state'] != 'MERGED':
        fail(f"X Pull request acme/{repo}#{number} ({item['title']}) can't be reverted because it has not been merged")
    elif verb == 'pr revert':
        new = Day(now).pull(repo, state['next'], f'Revert "{item["title"]}"', state['login'], 0, f'Reverts acme/{repo}#{number}', opened=iso(now), sha='b0c4d11',
                            head=f'revert-{number}', checks=Day(now).checks(state['next'] * 100, iso(now)), files=[])
        state['next'] += 1
        state['items'].append(new)
        print(f"https://github.com/acme/{repo}/pull/{new['number']}")
    else:
        fail(f'unknown command "{verb}" for "gh"')


def main():
    argv = sys.argv[1:]
    path = os.environ.get('GH_TOKEN', '')
    active = os.path.expanduser('~/active-login')
    after = os.path.expanduser('~/switch-login')
    then = os.path.expanduser('~/switch-then')
    ambient = not path
    if ambient and 'graphql' in argv and os.path.exists(after):
        # A `gh auth switch` between the look at the token and the read.
        os.replace(after, active)
    if ambient and os.path.exists(active):
        # What `gh auth switch` changes.
        with open(active, encoding='utf-8') as file:
            path = os.environ['GH_TOKEN'] = file.read().strip()
    if os.path.exists(then):
        # The same, or a logout, right before a run with the second words once there was one with the first.
        with open(then, encoding='utf-8') as file:
            been, now, login = file.read().split('\n')
        with open(path, encoding='utf-8') as file:
            calls = json.loads(file.read() or '{}').get('calls', []) if now in ' '.join(argv) else []
        if any(been in ' '.join(call) for call in calls):
            os.remove(then)
            with open(active, 'w', encoding='utf-8') as file:
                file.write(login)
            if ambient:
                path = os.environ['GH_TOKEN'] = login
    if not path.startswith('/'):
        fail('To get started with GitHub CLI, please run:  gh auth login', 4)
    stdin = sys.stdin.read() if '--input' in argv else ''
    # Without a host it goes to gh's own, which GH_HOST can name.
    own = os.environ.get('GH_HOST') or 'github.com'
    host = argv[argv.index('--hostname') + 1] if '--hostname' in argv else own
    silent = f'{path}.{host}'
    if os.path.exists(silent) and open(silent, encoding='utf-8').read() == 'out':
        # Nobody is signed in there.
        fail(f'no oauth token found for {host}' if argv[:2] == ['auth', 'token'] else 'To get started with GitHub CLI, please run:  gh auth login', 4)
    if 'graphql' in argv and os.path.exists(silent):
        # A host that does not answer. While its file says `waits`, nobody hears that it does not.
        with open(f'{path}.tried', 'a', encoding='utf-8') as file:
            file.write(f'{host}\n')
        while open(silent, encoding='utf-8').read() == 'waits':
            time.sleep(0.02)
        fail(f'error connecting to {host}')
    with open(path, 'r+', encoding='utf-8') as file:
        fcntl.flock(file, fcntl.LOCK_EX)
        text = file.read().strip()
        state = json.loads(text) if text else {}
        now = when(state['now']) if 'now' in state else dt.datetime.now(UTC).replace(microsecond=0)
        if 'items' not in state:
            state = {**json.loads(json.dumps(Day(now).state())), **state}
        graph = Graph(state, now)
        # What waited for its checks goes in when they pass.
        for i in state['items']:
            if i['kind'] == 'pr' and i['auto'] and i['state'] == 'OPEN' and graph.item(i)['mergeStateStatus'] == 'CLEAN':
                merge_in(state, graph, i, now)
        state['calls'] = (state['calls'] + [argv])[-200:]
        try:
            only = state.get('fails_on')
            down = state.get('fails') or (only and only in stdin and state.get('fails_with', 'gh: HTTP 500'))
            # The token lies on this machine: gh asks nobody for it.
            if down and 'rate_limit' not in argv and argv[:2] != ['auth', 'token']:
                said = re.match(r'gh: (.*) \(HTTP (\d+)\)', down)
                if said and argv[0] == 'api':
                    print(json.dumps({'message': said[1], 'status': said[2]}))
                fail(down)
            part = state.get('fails_on')
            if 'graphql' in argv and part and part in json.loads(stdin)['query']:
                # One query of several that GitHub does not answer in time.
                fail('gh: HTTP 504')
            if 'graphql' in argv and state.get('gives_up'):
                state['gives_up'] -= 1
                fail('gh: HTTP 502')
            command(state, graph, now, argv, stdin)
        except Missing as e:
            fail(f'demo-gh: {e}')
        finally:
            file.seek(0)
            file.truncate()
            json.dump(state, file, ensure_ascii=False)


if __name__ == '__main__':
    main()
