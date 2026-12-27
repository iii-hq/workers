#!/usr/bin/env python3
"""A gh that calls the host it is given, as gh 2.107 does.

A repository may name its host, HOST/OWNER/REPO or a whole address, and so may
the path of `gh api`. GH_TOKEN is not a token here: it is the file this keeps
its calls in, a line each. Without a host nothing is called: that would be
github.com, or GH_HOST.
"""
import json
import os
import socket
import sys
from urllib.parse import urlsplit

args = sys.argv[1:]
with open(os.environ['GH_TOKEN'], 'a') as calls:
    calls.write(json.dumps(args) + '\n')


def host_of(repo):
    if '://' in repo:
        return urlsplit(repo).netloc.rpartition('@')[2]
    if repo.startswith('git@'):
        return repo[len('git@'):].split(':')[0]
    parts = repo.split('/')
    return parts[0] if len(parts) == 3 else ''


named = [args[i + 1] for i, a in enumerate(args[:-1]) if a in ('-R', '--repo')]
named += [a.split('=', 1)[1] for a in args if a.startswith('--repo=')]
if args[:2] == ['repo', 'view'] or (args[:1] == ['api'] and '://' in args[1]):
    named.append(args[2] if args[0] == 'repo' else args[1])
hosts = [host_of(repo) for repo in named]
for i, a in enumerate(args[:-1]):
    if a == '--hostname':
        if ':' in args[i + 1]:
            sys.exit('error parsing `--hostname`: invalid hostname')
        hosts.append(args[i + 1])
for host in filter(None, hosts):
    name, _, port = host.partition(':')
    with socket.create_connection((name, int(port or 443)), timeout=5) as out:
        out.sendall(json.dumps(args).encode())
if args[:2] == ['auth', 'token']:
    # As the real one with a GH_TOKEN, which the worker then runs it with.
    print(os.environ['GH_TOKEN'])
elif args[:2] == ['api', 'graphql'] and 'viewer { login' in sys.stdin.read():
    print('{"data": {"viewer": {"login": "mira", "url": "https://github.com/mira"}}}')
else:
    print('{}')
