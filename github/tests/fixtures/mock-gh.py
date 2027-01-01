#!/usr/bin/env python3
"""Offline gh api fixture. GH_TOKEN points to a private test-state file, not a token.

A --jq program is run with `jq`, which must be on PATH for the tests that pass one
(the github::gist::* tests); without it the call fails and says so."""
import json
import os
import subprocess
import sys
import time
from pathlib import Path
from urllib.parse import parse_qs, urlsplit


def gist_route(s, method, path, query, body):
    """GitHub's gist endpoints, in the shapes GitHub answers with. Returns
    (answer, error); error is gh's stderr for a failed call. A --jq program is
    applied to the answer below, as gh applies it."""
    gists = s.setdefault('gists', {})
    history = s.setdefault('gist_history', {})
    comments = s.setdefault('gist_comments', {})
    # A user as GitHub embeds one, profile URLs included.
    api = 'https://api.github.com/users/octocat'
    owner = {'login': 'octocat', 'id': 1, 'node_id': 'MDQ6VXNlcjE=', 'avatar_url': 'https://avatars.example.com/u/1',
             'gravatar_id': '', 'url': api, 'html_url': 'https://github.com/octocat', 'type': 'User', 'site_admin': False,
             **{f'{k}_url': f'{api}/{k}' for k in ('followers', 'following', 'gists', 'starred', 'subscriptions',
                                                   'organizations', 'repos', 'events', 'received_events')}}
    s['clock'] = s.get('clock', 0) + 1
    now = f"2026-01-01T00:{s['clock'] // 60 % 60:02d}:{s['clock'] % 60:02d}Z"

    def page(rows):
        assert set(query) <= {'per_page', 'page', 'since'}, query
        per, number = int(query['per_page'][0]), int(query['page'][0])
        assert 1 <= per <= 100, per
        # A slow GitHub, for the tests of the timeout a list's pages share.
        time.sleep(s.get('page_delay_s', 0))
        return rows[(number - 1) * per:number * per]

    def listed(g):
        files = {n: {k: v for k, v in f.items() if k not in ('content', 'truncated', 'encoding')}
                 for n, f in g['files'].items()}
        return {**g, 'files': files}

    def set_file(g, name, content):
        g['files'][name] = {
            'filename': name, 'type': 'text/plain', 'language': 'Markdown' if name.endswith('.md') else None,
            'raw_url': f"https://gist.githubusercontent.com/octocat/{g['id']}/raw/{name}",
            'size': len(content.encode()), 'truncated': False, 'encoding': 'utf-8', 'content': content,
        }

    def commit(g, lines):
        history.setdefault(g['id'], []).insert(0, {
            'version': f"{len(history.get(g['id'], [])) + 1:040x}", 'committed_at': now, 'user': owner,
            'change_status': {'total': lines, 'additions': lines, 'deletions': 0},
        })

    def full(g):
        # A single gist as GitHub sends it: with its history, forks and git URL.
        return {**g, 'git_pull_url': f"https://gist.github.com/{g['id']}.git",
                'history': history.get(g['id'], []), 'forks': []}

    parts = path.split('/')
    if path == 'gists' and method == 'GET':
        rows = sorted(gists.values(), key=lambda g: g['updated_at'], reverse=True)
        since = query.get('since', [None])[0]
        return [listed(g) for g in page([g for g in rows if not since or g['updated_at'] > since])], None
    if path == 'gists' and method == 'POST':
        assert body is not None, 'gist content must come on stdin'
        if not body.get('files') or not all(f.get('content') for f in body['files'].values()):
            return None, 'HTTP 422: Validation Failed (files)'
        s['next_gist'] = s.get('next_gist', 0) + 1
        gid = f"{s['next_gist']:020x}"
        g = {'id': gid, 'description': body.get('description'), 'public': body['public'],
             'html_url': f'https://gist.github.com/{gid}', 'created_at': now, 'updated_at': now,
             'comments': 0, 'owner': owner, 'truncated': False, 'files': {}}
        for name, f in body['files'].items():
            set_file(g, name, f['content'])
        gists[gid] = g
        commit(g, len(body['files']))
        return full(g), None
    if len(parts) < 2 or parts[1] not in gists:
        return None, 'HTTP 404: Not Found'
    g = gists[parts[1]]
    if len(parts) == 2 and method == 'GET':
        # A slow GitHub, for the timeout a view and its fallback share.
        time.sleep(s.get('view_delay_s', 0))
        return full(g), None
    if len(parts) == 2 and method == 'PATCH':
        assert body is not None, 'gist edits must come on stdin'
        if 'description' in body:
            g['description'] = body['description']
        for name, edit in (body.get('files') or {}).items():
            if edit is None:
                if g['files'].pop(name, None) is None:
                    return None, f'HTTP 422: no file {name}'
                continue
            content = edit.get('content', g['files'].get(name, {}).get('content'))
            if content is None:
                return None, f'HTTP 422: no file {name}'
            g['files'].pop(name, None)
            set_file(g, edit.get('filename', name), content)
        g['updated_at'] = now
        commit(g, len(body.get('files') or {}))
        return full(g), None
    if len(parts) == 2 and method == 'DELETE':
        del gists[g['id']]
        return None, None
    if parts[2:] == ['commits'] and method == 'GET':
        return page(history.get(g['id'], [])), None
    rows = comments.setdefault(g['id'], [])
    if parts[2:] == ['comments'] and method == 'GET':
        return page(rows), None
    if parts[2:] == ['comments'] and method == 'POST':
        assert body is not None, 'comment bodies must come on stdin'
        s['next_comment'] = s.get('next_comment', 0) + 1
        c = {'id': s['next_comment'], 'body': body['body'], 'user': owner, 'created_at': now,
             'updated_at': now, 'author_association': 'OWNER',
             'url': f"https://api.github.com/gists/{g['id']}/comments/{s['next_comment']}"}
        rows.append(c)
        g['comments'] = len(rows)
        return c, None
    if len(parts) == 4 and parts[2] == 'comments':
        c = next((c for c in rows if str(c['id']) == parts[3]), None)
        if c is None:
            return None, 'HTTP 404: Not Found'
        if method == 'PATCH':
            assert body is not None, 'comment bodies must come on stdin'
            c.update(body=body['body'], updated_at=now)
            return c, None
        if method == 'DELETE':
            rows.remove(c)
            g['comments'] = len(rows)
            return None, None
    return None, f'unsupported: {method} {path}'


p = Path(os.environ['GH_TOKEN'])
s = json.loads(p.read_text())
method, endpoint = sys.argv[3:5]
body = json.load(sys.stdin) if '--input' in sys.argv else None
s.setdefault('calls', []).append({'method': method, 'endpoint': endpoint, 'body': body})
path = endpoint.split('?')[0]
query = parse_qs(urlsplit(endpoint).query)
answer = None
failed = False
link = None
error = None
if path == 'gists' or path.startswith('gists/'):
    answer, error = gist_route(s, method, path, query, body)
    failed = error is not None
elif method == 'POST' and path.endswith('/hooks'):
    failed = bool(s.get('fail_create'))
    if not failed or s.get('create_applied'):
        s['hook'] = {'id': 42, **body}
    answer = s.get('hook')
elif method == 'GET' and path.endswith('/hooks'):
    page = int(query.get('page', ['1'])[0])
    failed = bool(s.get('fail_list')) or page == s.get('fail_hook_page')
    pages = s.get('hook_pages', [[s['hook']] if s.get('hook') else []])
    answer = [s['hook'] if row == 'managed' else row for row in pages[page - 1]]
    if page < len(pages):
        link = f'https://api.github.com/{path}?per_page=100&page={page + 1}'
    link = s.get('hook_next_override', link)
elif method == 'GET' and path.endswith('/deliveries'):
    page = int(query.get('cursor', ['1'])[0])
    pages = s.get('delivery_pages', [[]])
    answer = pages[page - 1]
    if page < len(pages):
        # GitHub canonicalizes delivery links to the numeric repository route.
        link = f'https://api.github.com/repositories/123/hooks/42/deliveries?per_page=100&cursor={page + 1}'
    if page == s.get('pause_delivery_page'):
        p.with_suffix('.waiting').touch()
        deadline = time.monotonic() + 4
        while not p.with_suffix('.continue').exists() and time.monotonic() < deadline:
            time.sleep(0.005)
        failed = not p.with_suffix('.continue').exists()
elif method == 'POST' and path.endswith('/attempts'):
    failed = bool(s.get('fail_redeliver'))
elif '/hooks/42' in path and method == 'GET':
    failed = bool(s.get('fail_get_hook'))
    answer = s['hook']
elif '/hooks/42' in path and method == 'PATCH':
    failed = bool(s.get('fail_patch'))
    if not failed or s.get('patch_applied'):
        s['hook'].update(body)
    answer = s['hook']
elif '/hooks/42' in path and method == 'DELETE':
    failed = s.get('fail_delete', False)
    if not failed:
        s['hook'] = None
elif method == 'DELETE' and '/hooks/' in path:
    failed = s.get('fail_delete', False)
elif '/pulls/' in path:
    failed = s.get('fail_pr', 0) > 0
    s['fail_pr'] = max(s.get('fail_pr', 0) - 1, 0)
    answer = s['pr']
elif '/check-runs?' in endpoint:
    answer = {'total_count': len(s.get('checks', [])), 'check_runs': s.get('checks', [])}
elif '/status?' in endpoint:
    answer = {'total_count': len(s.get('statuses', [])), 'statuses': s.get('statuses', [])}
else:
    failed = True
p.write_text(json.dumps(s))
if failed:
    if '--include' in sys.argv and s.get('fail_status'):
        print(f"HTTP/2.0 {s['fail_status']} Error\r\n\r\n")
        print(json.dumps({'message': 'Resource not accessible by integration'}))
    if error:
        print(error, file=sys.stderr)
    sys.exit(1)
if '--include' in sys.argv:
    print('HTTP/2.0 200 OK')
    if link:
        print(f'Link: <{link}>; rel="next"')
    print()
if answer is not None or not path.startswith('gists'):
    # A gist 204 prints nothing, as gh does.
    out = json.dumps(answer)
    if '--jq' in sys.argv:
        # gh runs the program with gojq; jq takes the same programs here.
        program = sys.argv[sys.argv.index('--jq') + 1]
        try:
            out = subprocess.run(['jq', '-c', program], input=out, capture_output=True, text=True, check=True).stdout
        except FileNotFoundError:
            sys.exit('mock-gh.py: --jq needs jq on PATH; install jq to run the github::gist tests')
    print(out.strip())
