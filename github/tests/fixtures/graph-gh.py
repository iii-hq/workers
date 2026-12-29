#!/usr/bin/env python3
"""Offline stand-in for `gh api graphql`, as github::pr::watch asks without webhooks.

GH_TOKEN names a private state file, not a token:
  nodes  {"owner/repo#1": <the PullRequest or Issue as GraphQL answers it>}
  pages  {"<cursor>": <a later page of statusCheckRollup.contexts>}
  heavy  one of the nodes, which GitHub gives up on, with all asked for beside it
  rules  {"owner/repo#1": <the baseRef with the checks it requires, or what gh prints
         on stderr instead, or {"failed": <why GitHub could not say it>}>}; without
         one GitHub refuses
  kept   {"owner/repo#1": <why GitHub keeps a part of it back>}
  fail   what gh prints on stderr instead of answering
  login  who is signed in
  rate   {"limit", "remaining", "cost", "resetAt"}: what it says of the hour's points;
         "formula" as the cost is what GitHub would charge
  pause  whether gh says that it was asked (<state>.asked) and waits for <state>.answer;
         "rules": only when it is asked for the required checks
  as     whose token gh has, when somebody else signs in
Each request to GitHub is appended to `calls`: whether it reads all or only takes
a glance, and for what. No network.
"""
import fcntl
import importlib.util
import json
import os
import sys
import time
from pathlib import Path


def demo():
    """demo-gh.py, which can read a query and has GitHub's formula for its cost."""
    sys.dont_write_bytecode = True
    spec = importlib.util.spec_from_file_location('demo_gh', Path(__file__).with_name('demo-gh.py'))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


if sys.argv[1:3] == ['auth', 'token']:
    # Each state is a GitHub of its own, with other accounts than the next one.
    who = json.loads(Path(os.environ['GH_TOKEN']).read_text(encoding='utf-8')).get('as', 'gho_me')
    print(f"{who}-{os.environ['GH_TOKEN']}")
    sys.exit(0)
with open(os.environ['GH_TOKEN'], 'r+', encoding='utf-8') as stream:
    fcntl.flock(stream, fcntl.LOCK_EX)
    state = json.load(stream)
    if sys.argv[1:3] == ['api', 'graphql']:
        body = json.load(sys.stdin)
        # An issue is always read as a whole when it is no glance.
        whole = any(part in body['query'] for part in ('...Remarks', '...WatchedIssue'))
        call = {'whole': whole, 'glance': '...Glanced' in body['query'], 'variables': body['variables']}
    else:
        body, call = None, {'args': sys.argv[1:]}
    state.setdefault('calls', []).append(call)
    stream.seek(0)
    json.dump(state, stream, ensure_ascii=False)
    stream.truncate()

if state.get('pause') is True or (state.get('pause') == 'rules' and body and 'number' in body['variables']):
    here = Path(os.environ['GH_TOKEN'])
    here.with_suffix('.asked').touch()
    deadline = time.monotonic() + 4
    while not here.with_suffix('.answer').exists() and time.monotonic() < deadline:
        time.sleep(0.005)
if state.get('fail'):
    print(state['fail'], file=sys.stderr)
    sys.exit(1)
if body is None:
    if sys.argv[1:5] != ['api', '--method', 'GET', 'user']:
        print(f'unsupported: {sys.argv[1:]}', file=sys.stderr)
        sys.exit(1)
    print('HTTP/2.0 200 OK\n')
    print(json.dumps({'login': state.get('login', 'me')}))
    sys.exit(0)



def read(node, call):
    """What this request reads of it, with how many checks are in each state."""
    node = json.loads(json.dumps(node))
    if not call['whole']:
        for key in ('comments', 'reviews', 'acts'):
            node.pop(key, None)
    for row in node.get('commits', {}).get('nodes', []):
        commit = row['commit']
        if not commit.get('statusCheckRollup'):
            continue
        contexts = commit['statusCheckRollup']['contexts']
        checks = [check for check in contexts['nodes'] if check]
        for key, kind in (('checkRunCountsByState', 'CheckRun'), ('statusContextCountsByState', 'StatusContext')):
            states = [c.get('conclusion') or c.get('status') or c.get('state') for c in checks if c['__typename'] == kind]
            contexts[key] = [{'state': state, 'count': states.count(state)} for state in dict.fromkeys(states)]
        contexts['totalCount'] = len(contexts['nodes'])
    return node


def named(node, selections, fragments):
    """Only the fields that the query names, by the names it gives them."""
    if not isinstance(node, dict):
        return [named(one, selections, fragments) for one in node] if isinstance(node, list) else node
    found = {}
    for selection in selections:
        if selection[0] == 'field':
            _, alias, name, _, inside = selection
            # The nodes here are written as they are answered, under the alias.
            value = node.get(alias, node.get(name))
            found[alias] = named(value, inside, fragments) if inside else value
        else:
            inside = selection[2] if selection[0] == 'on' else fragments[selection[1]][1]
            found.update(named(node, inside, fragments))
    return found


asked = body['variables']
if 'after' in asked:
    contexts = state['pages'][asked['after']]
    print(json.dumps({'data': {'repository': {'object': {'statusCheckRollup': {'contexts': contexts}}}}}))
    sys.exit(0)
if 'number' in asked:
    refused = 'gh: Resource not accessible by personal access token (HTTP 403)'
    base = state.get('rules', {}).get(f"{asked['owner']}/{asked['name']}#{asked['number']}", refused)
    if isinstance(base, str):
        print(base, file=sys.stderr)
        sys.exit(1)
    if 'failed' in base:
        error = {'message': base['failed'], 'path': ['repository', 'pullRequest', 'baseRef', 'rules']}
        print(json.dumps({'data': {'repository': {'pullRequest': {'baseRef': None}}}, 'errors': [error]}))
        print(f"gh: {base['failed']}", file=sys.stderr)
        sys.exit(1)
    print(json.dumps({'data': {'repository': {'pullRequest': {'baseRef': base}}}}))
    sys.exit(0)
data = {'viewer': {'login': state.get('login', 'me')}, 'rateLimit': state.get('rate', {'limit': 5000, 'remaining': 4990, 'cost': 1, 'resetAt': '2099-01-01T00:00:00Z'})}
if data['rateLimit'].get('cost') == 'formula':
    data['rateLimit']['cost'] = demo().points(body['query'], asked)
errors = []
# A glance gets nothing that it does not name: a field it lacks is noticed.
(_, root), fragments = demo().parse(body['query']) if call['glance'] else ((None, []), {})
wanted = {field[1]: field[4] for field in root}
for i in range(len(asked) // 3):
    node = state['nodes'].get(f"{asked[f'o{i}']}/{asked[f'n{i}']}#{asked[f'p{i}']}")
    if state.get('heavy') == f"{asked[f'o{i}']}/{asked[f'n{i}']}#{asked[f'p{i}']}":
        print('gh: Something went wrong while executing your query', file=sys.stderr)
        sys.exit(1)
    if node is None:
        errors.append({'type': 'NOT_FOUND', 'path': [f'r{i}', 'pullRequest'], 'message': 'Could not resolve to a PullRequest'})
    else:
        node = read(node, call)
        if call['glance']:
            node = named(node, wanted[f'r{i}'][0][4], fragments)
    # An issue is told from a pull request by what was asked for.
    data[f'r{i}'] = {'issue' if f'issue(number: $p{i})' in body['query'] else 'pullRequest': node}
for i in range(len(asked) // 3):
    why = state.get('kept', {}).get(f"{asked[f'o{i}']}/{asked[f'n{i}']}#{asked[f'p{i}']}")
    if why:
        errors.append({'type': 'FORBIDDEN', 'path': [f'r{i}', *data[f'r{i}'], 'nodes', 0], 'message': why})
answer = {'data': data}
if errors:
    answer['errors'] = errors
print(json.dumps(answer, ensure_ascii=False))
sys.exit(1 if errors else 0)
