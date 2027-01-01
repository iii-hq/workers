#!/usr/bin/env python3
"""Offline stand-in for the `gh api` reads of github::on-notification.

GH_TOKEN names a private state file, not a token:
  threads   what GitHub lists, each as the REST API has it
  refuse    {"status", "message", "headers"} instead of an answer
  interval  X-Poll-Interval, in seconds (60)
  login     who is signed in
  ahead     seconds its clock is ahead of this computer's (0)
  timelines what was done in each issue, by its number: {"event", "at", "who"},
            as the worker's --jq filters make it
  comments  the same for the comments in review threads, as `updated_at` has it
  opened    the same for who opened it, a list of one; without it, long ago
  gone      parts of paths that GitHub does not find
  left      how many of the login's 5,000 hourly requests are left; each request
            here takes one, also one that GitHub gives for free
`gh auth token` answers GH_TOKEN and asks GitHub nothing.
Each request is appended to `calls`. It answers as GitHub did in December 2026:
`since` leaves out what changed in that very second, and only `If-None-Match`
brings a 304, also when `since` moved and leaves out nothing that was listed.
No network.
"""
import fcntl
import hashlib
import json
import os
import sys
from datetime import datetime, timedelta, timezone
from email.utils import format_datetime
from urllib.parse import parse_qs, urlsplit

PER_PAGE = 50

if sys.argv[1:3] == ['auth', 'token']:
    print(os.environ['GH_TOKEN'])
    sys.exit(0)


def answer(status, headers, body):
    """As gh prints it: its own first line, then what the server sent."""
    headers = {'X-Ratelimit-Limit': 5000, 'X-Ratelimit-Remaining': state['left'], **headers}
    head = ''.join(f'{name}: {value}\r\n' for name, value in headers.items())
    sys.stdout.buffer.write(f'HTTP/2.0 {status}\n{head}\r\n{body}'.encode())
    sys.stdout.flush()


with open(os.environ['GH_TOKEN'], 'r+', encoding='utf-8') as stream:
    fcntl.flock(stream, fcntl.LOCK_EX)
    state = json.load(stream)
    state.setdefault('calls', []).append(sys.argv[1:])
    state['left'] = state.get('left', 5000) - 1
    stream.seek(0)
    json.dump(state, stream, ensure_ascii=False)
    stream.truncate()

if sys.argv[1:] == ['api', 'user', '--jq', '.login']:
    print(state.get('login', 'mona'))
    sys.exit(0)
if sys.argv[1:5] != ['api', '--method', 'GET', '--include']:
    print(f'unsupported: {sys.argv[1:]}', file=sys.stderr)
    sys.exit(2)

refuse = state.get('refuse')
if refuse:
    answer(refuse['status'], refuse.get('headers', {}), json.dumps({'message': refuse['message']}))
    print(f"gh: {refuse['message']} (HTTP {refuse['status'][:3]})", file=sys.stderr)
    sys.exit(1)

url = urlsplit(sys.argv[5])
query = {name: values[0] for name, values in parse_qs(url.query).items()}
page = int(query.get('page', '1'))
if any(part in url.path for part in state.get('gone', [])):
    answer('404 Not Found', {}, json.dumps({'message': 'Not Found'}))
    print('gh: Not Found (HTTP 404)', file=sys.stderr)
    sys.exit(1)
parts = url.path.split('/')
filtered = '--jq' in sys.argv
if filtered and parts[3:4] == ['pulls'] and parts[5:] == ['comments']:
    comments = state.get('comments', {}).get(parts[4], [])
    comments = [c for c in comments if c['at'] >= query['since']]
    comments = [{'id': f"{n}:{c['at']}", **c} for n, c in enumerate(comments)]
    answer('200 OK', {}, json.dumps(comments[:int(query['per_page'])]))
    sys.exit(0)
if filtered and parts[3:4] == ['issues'] and len(parts) == 5:
    before = [{'event': 'opened', 'at': '2020-01-01T00:00:00Z', 'who': 'hubot'}]
    answer('200 OK', {}, json.dumps(state.get('opened', {}).get(parts[4], before)))
    sys.exit(0)
if filtered and parts[-1] == 'timeline':
    acts = state.get('timelines', {}).get(parts[-2], [])
    size = int(query['per_page'])
    last = -(-len(acts) // size)
    links = {'Link': f'<https://api.github.com/x?per_page={size}&page={last}>; rel="last"'}
    answer('200 OK', links if page < last else {}, json.dumps(acts[(page - 1) * size:page * size]))
    sys.exit(0)
if url.path != 'notifications' or query.get('participating') != 'true' or query.get('all') != 'true':
    print(f'unexpected: {sys.argv[5]}', file=sys.stderr)
    sys.exit(2)
listed = [t for t in state['threads'] if t['updated_at'] > query.get('since', '')]
listed.sort(key=lambda t: t['updated_at'], reverse=True)
body = json.dumps(listed[(page - 1) * PER_PAGE:page * PER_PAGE])
etag = f'W/"{hashlib.sha256(body.encode()).hexdigest()}"'
headers = {
    'Date': format_datetime(datetime.now(timezone.utc) + timedelta(seconds=state.get('ahead', 0)), usegmt=True),
    'Etag': etag,
    'X-Poll-Interval': str(state.get('interval', 60)),
}
if f'If-None-Match: {etag}' in sys.argv:
    answer('304 Not Modified', headers, '')
    print('gh: HTTP 304', file=sys.stderr)
    sys.exit(1)
answer('200 OK', headers, body)
