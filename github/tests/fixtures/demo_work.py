"""What demo-gh.py answers when somebody works on one pull request or issue:
the REST writes and the GraphQL nodes and mutations behind them."""
import base64
import hashlib
import json
import re
from urllib.parse import parse_qs


class Refused(Exception):
    """A GraphQL error: its type and its words."""


class Refusal(Exception):
    """A REST one: the status, the message, and the errors."""


def iso(t):
    return t.strftime('%Y-%m-%dT%H:%M:%SZ')


def oid(sha):
    return sha + '0' * (40 - len(sha))


def url_of(item):
    kind = 'pull' if item['kind'] == 'pr' else 'issues'
    return f"https://github.com/acme/{item['repo']}/{kind}/{item['number']}"


# ---- GraphQL ----

def thread_id(item, thread):
    return f"PRRT_{item['repo']}_{item['number']}_{thread['comments'][0]['fullDatabaseId']}"


def threads(graph, node_id=None):
    for item in graph.s['items']:
        for thread in item.get('threads', []):
            if thread_id(item, thread) == node_id:
                yield item, thread


def node(graph, node_id):
    """What an id is of, or nothing."""
    for item, thread in threads(graph, node_id):
        return {**thread, '__typename': 'PullRequestReviewThread', 'id': node_id, 'pullRequest': graph.item(item)}
    for its_id, item, _, row in comments(graph):
        if its_id == node_id:
            kind = row.get('__typename', 'PullRequestReviewComment')
            return {'body': row['body'], 'repository': graph.repo(item['repo']), **of_comment(graph, item, row, kind)}
    for item in graph.s['items']:
        found = graph.item(item)
        if found['id'] == node_id:
            return {**found, 'reactionGroups': reacted(graph, node_id)}
    return None


def comments(graph):
    """Each comment and review with its id and the item it is in, the list that has it, and what it is."""
    for item in graph.s['items']:
        for row in item['talk']:
            if 'fullDatabaseId' in row:
                review = row['__typename'] == 'PullRequestReview'
                yield ('PRR_' if review else 'IC_') + row['fullDatabaseId'], item, item['talk'], row
        for thread in item.get('threads', []):
            for row in thread['comments']:
                yield 'PRRC_' + row['fullDatabaseId'], item, thread['comments'], row


REACTIONS = ('THUMBS_UP', 'THUMBS_DOWN', 'LAUGH', 'HOORAY', 'CONFUSED', 'HEART', 'ROCKET', 'EYES')


def reacted(graph, node_id):
    given = graph.s.get('reactions', {}).get(node_id, {})
    return [{'content': c, 'viewerHasReacted': graph.s['login'] in given.get(c, []), 'reactors': {'totalCount': len(given.get(c, []))}} for c in REACTIONS]


def of_comment(graph, item, row, kind):
    """What GitHub says of a comment besides its words."""
    prefix, place = {'IssueComment': ('IC_', 'issuecomment-'), 'PullRequestReview': ('PRR_', 'issuecomment-'),
                     'PullRequestReviewComment': ('PRRC_', 'discussion_r')}[kind]
    node_id, author = prefix + row['fullDatabaseId'], row['author']
    mine = (author if isinstance(author, str) else author['login']) == graph.s['login']
    return {'__typename': kind, 'id': node_id, 'url': f"{url_of(item)}#{place}{row['fullDatabaseId']}", 'viewerDidAuthor': mine,
            # Who can write in a repository may change what others said there.
            'viewerCanUpdate': True, 'viewerCanDelete': kind != 'PullRequestReview', 'reactionGroups': reacted(graph, node_id)}


def edit_comment(key):
    def write(graph, now, given):
        for node_id, item, _, row in comments(graph):
            if node_id == given[key]:
                if not given['body'].strip():
                    raise Refused('UNPROCESSABLE', 'Body cannot be blank')
                row['body'] = given['body']
        return {'clientMutationId': None}
    return write


def delete_comment(graph, now, given):
    for node_id, item, rows, row in list(comments(graph)):
        if node_id == given['id']:
            rows.remove(row)
            # A thread goes with its last comment.
            item['threads'] = [t for t in item.get('threads', []) if t['comments']]
    return {'clientMutationId': None}


def react(on):
    def write(graph, now, given):
        who = graph.s.setdefault('reactions', {}).setdefault(given['subjectId'], {}).setdefault(given['content'], [])
        if on:
            who.append(graph.s['login'])
        else:
            who.remove(graph.s['login'])
        return {'clientMutationId': None}
    return write


def turn_thread(resolved):
    def write(graph, now, given):
        for _, thread in threads(graph, given['threadId']):
            thread['isResolved'] = resolved
        return {'clientMutationId': None}
    return write


def dequeue(graph, now, given):
    for item in graph.s['items']:
        if graph.item(item)['id'] == given['id']:
            item['queue'] = None
    return {'clientMutationId': None}


WRITES = {
    'resolveReviewThread': turn_thread(True),
    'unresolveReviewThread': turn_thread(False),
    'dequeuePullRequest': dequeue,
    'updateIssueComment': edit_comment('id'),
    'updatePullRequestReview': edit_comment('pullRequestReviewId'),
    'updatePullRequestReviewComment': edit_comment('pullRequestReviewCommentId'),
    'deleteIssueComment': delete_comment,
    'deletePullRequestReviewComment': delete_comment,
    'addReaction': react(True),
    'removeReaction': react(False),
}


# Where every branch left main. What the files were then is `left` of the state, as `code` is what they are.
LEFT = 'ba5e' + '0' * 36
# main right before something was merged, as `1111…` is main now.
BEFORE_MERGE = '2' * 40


def file_at(graph, repo, path, at='code'):
    """What lies at a path: `code` of the state has it by repository."""
    return graph.s.get(at, {}).get(repo, {}).get(path)


# Where GitHub's GraphQL ends a text.
CUT = 512_000


def raw(given):
    """The bytes of a file: a text, `{'text': …, 'mode': …}` with maybe an `encoding`, or `{'bytes': n}` for what is no text."""
    if isinstance(given, str):
        return given.encode()
    return given['text'].encode(given.get('encoding', 'utf-8')) if 'text' in given else b'\0' * given.get('bytes', 0)


def blob(given):
    """What GraphQL says of one: in UTF-8 whatever it is written in, and with an end. `unsure`: it can't tell what it is."""
    all_of_it, more = raw(given), {} if isinstance(given, str) else given
    text = given if isinstance(given, str) else None if 'unsure' in more else more.get('text')
    return {'__typename': 'Blob', 'oid': hashlib.sha1(all_of_it).hexdigest(), 'byteSize': len(all_of_it),
            'isBinary': None if 'unsure' in more else text is None,
            'text': text and text[:CUT], 'isTruncated': text is not None and len(text.encode()) > CUT}


def entry_at(graph, repo, path, at='code'):
    """What a commit has at a path: here every commit but LEFT has the same files."""
    found = file_at(graph, repo, path, at)
    entry = {'__typename': 'TreeEntry', 'type': 'blob', 'mode': 0o100644, 'submodule': None, 'object': None}
    if found is None:
        return {**entry, 'type': 'tree', 'mode': 0o040000, 'object': {'__typename': 'Tree'}} if folder(graph, repo, path) else None
    if 'submodule' in found and not isinstance(found, str):
        return {**entry, 'type': 'commit', 'mode': 0o160000, 'submodule': found['submodule']}
    return {**entry, 'mode': 0o100644 if isinstance(found, str) else found.get('mode', 0o100644), 'object': blob(found)}


def folder(graph, repo, path):
    """`HEAD:path`, one level of it."""
    files = {p[len(path) + 1:]: f for p, f in graph.s.get('code', {}).get(repo, {}).items() if p.startswith(path + '/')}
    if not files:
        return None
    return {'__typename': 'Tree', 'entries': [{'name': n, 'object': blob(f)} for n, f in files.items()]}


def wants(graph, repo):
    """What a repository asks of a new issue or pull request."""
    pull = file_at(graph, repo, '.github/pull_request_template.md')
    return {'isBlankIssuesEnabled': graph.s['repos'][repo].get('blank', True), 'contactLinks': graph.s['repos'][repo].get('links'),
            'pullRequestTemplates': [{'filename': 'pull_request_template.md', 'body': pull}] if pull else []}


# ---- REST ----

def asked(graph, item):
    """Those a pull request waits for, as REST names them."""
    return {'requested_reviewers': [{'login': r['requestedReviewer']['login']} for r in graph.item(item)['reviewRequests']],
            'requested_teams': [{'slug': t} for t in item.get('teams', [])]}


def reviewers(graph, now, item, method, given):
    people, teams = given['reviewers'], given.get('team_reviewers', [])
    if method == 'DELETE' and item.get('stuck'):
        raise Refusal(422, 'Could not remove requested reviewers.')
    if method == 'DELETE':
        item['asked'] = [a for a in item['asked'] if a[1] not in people]
        item['teams'] = [t for t in item.get('teams', []) if t not in teams]
    elif item['author'] in people:
        raise Refusal(422, 'Review cannot be requested from pull request author.')
    elif any(p not in ('ana', 'leo', 'mira') for p in people) or any(t != 'web' for t in teams):
        raise Refusal(422, 'Reviews may only be requested from collaborators. One or more of the users or teams you specified is not a collaborator of the acme/shop repository.')
    else:
        # Asked again, what they said before no longer counts as an answer.
        item['talk'] = [t for t in item['talk'] if t['__typename'] != 'PullRequestReview' or t['author'] not in people]
        # Somebody can be passed over, as when a team has its members asked in its place.
        item['asked'] += [[graph.s['login'], p, iso(now)] for p in people if p not in item.get('passes', [])]
        item['teams'] = item.get('teams', []) + teams
    return {'html_url': url_of(item), **asked(graph, item)}


def assignees(item, method, names):
    # Whom somebody else assigned since it was read.
    item['assignees'] += item.pop('meanwhile', [])
    if method == 'POST':
        # Whom GitHub can't assign it passes over without a word.
        item['assignees'] += [n for n in names if n in ('ana', 'leo', 'mira') and n not in item['assignees']]
    else:
        # And whom it does not take off.
        item['assignees'] = [a for a in item['assignees'] if a not in names or a in item.get('stays', [])]
    return {'html_url': url_of(item), 'assignees': [{'login': a} for a in item['assignees']]}


def turn(item, now, state):
    if state == 'open' and item.get('gone'):
        raise Refusal(422, 'Validation Failed', {'resource': 'PullRequest', 'code': 'custom', 'field': 'state',
                                                 'message': f"state cannot be changed. The {item['head']} branch was deleted."})
    item.update(state=state.upper(), closedAt=iso(now) if state == 'closed' else None)
    return {'html_url': url_of(item)}


def update(item, now, given):
    # A push that comes after the worker looked.
    item['sha'] = item.pop('pushed', item['sha'])
    if given['expected_head_sha'] != oid(item['sha']):
        raise Refusal(422, 'expected head sha didn’t match current head ref.')
    if item['conflicts']:
        raise Refusal(422, 'merge conflict between base and head')
    if not item.get('behind'):
        raise Refusal(422, 'There are no new commits on the base branch.')
    item.update(behind=False, sha='abcdef1')
    who = {'name': 'ana', 'user': 'ana'}
    item['talk'].append({'__typename': 'PullRequestCommit', 'createdAt': iso(now), 'commit': {
        'oid': oid('abcdef1'), 'abbreviatedOid': 'abcdef1', 'messageHeadline': "Merge branch 'main'", 'committedDate': iso(now), 'author': who}})
    return {'message': 'Updating pull request branch.', 'url': url_of(item)}


def commit(graph, sha, query):
    """One of `diffs` in the state: its files, with who wrote it and when."""
    given = graph.s.get('diffs', {}).get(sha)
    if given is None:
        raise Refusal(422, f'No commit found for SHA: {sha}')
    size, page = int(query['per_page'][0]), int(query['page'][0])
    return {'sha': sha, 'commit': {'message': given['message'], 'author': {'name': 'Ana'}, 'committer': {'date': '2026-12-18T17:26:00Z'}},
            'author': {'login': 'ana'}, 'parents': [{'sha': '1' * 40}], 'stats': {'additions': len(given['files']), 'deletions': 0},
            'files': given['files'][(page - 1) * size:page * size]}


def rest(graph, now, comment, path, method, stdin):
    """The answer, or nothing when it is not one of these."""
    path, _, query = path.partition('?')
    parts = path.split('/')
    if parts[:2] == ['repos', 'acme'] and parts[3:4] == ['commits'] and len(parts) == 5:
        return commit(graph, parts[4], parse_qs(query))
    if parts[:2] == ['repos', 'acme'] and parts[3:4] == ['compare']:
        # Only the first page has the files, and with `short` in the state only that one the merge base.
        page = int(parse_qs(query).get('page', ['1'])[0])
        base, head = parts[4].split('...')
        merged = base != BEFORE_MERGE and any(i['state'] == 'MERGED' and oid(i['sha']) == head for i in graph.s['items'] if i['kind'] == 'pr')
        began = {'merge_base_commit': {'sha': head if merged else LEFT}}
        return {'commits': [], **({} if page > 1 and graph.s.get('short') else began), **({'files': []} if page == 1 else {})}
    if parts[:2] == ['repos', 'acme'] and parts[3:5] == ['git', 'blobs']:
        for given in [f for at in ('code', 'left') for f in graph.s.get(at, {}).get(parts[2], {}).values()]:
            if blob(given)['oid'] == parts[5]:
                all_of_it = raw(given)
                return {'sha': parts[5], 'size': len(all_of_it), 'encoding': 'base64', 'content': base64.encodebytes(all_of_it).decode()}
        raise Refusal(404, 'Not Found')
    if parts[:2] != ['repos', 'acme'] or len(parts) < 5 or not parts[4].isdigit():
        return None
    item, what = graph.find(parts[2], int(parts[4])), '/'.join(parts[5:])
    if item is None:
        return None
    given = json.loads(stdin or '{}')
    if parts[3] == 'issues' and (method, what) == ('POST', 'comments'):
        if item.get('locked'):
            raise Refusal(403, 'Unable to create comment because issue is locked.')
        return {'html_url': comment(graph.s, item, given['body'], now)}
    if parts[3] == 'issues' and what == 'assignees':
        return assignees(item, method, given['assignees'])
    if parts[3] != 'pulls' or item['kind'] != 'pr':
        return None
    if (method, what) == ('PATCH', ''):
        return turn(item, now, given['state'])
    if what == 'requested_reviewers':
        return reviewers(graph, now, item, method, given)
    if (method, what) == ('PUT', 'update-branch'):
        return update(item, now, given)
    return None


# ---- gh ----

def as_gh_writes(text):
    """gh 2.108 rewrites what controls a terminal in every JSON answer, also what a file only spells out."""
    def caret(m):
        before, code = m[1], int(m[2], 16)
        if code in (9, 10, 11, 13) or 0x20 <= code < 0x80 or code > 0x9f:
            return m[0]
        # After an odd number of them the caret would make no JSON.
        return before + '\\' * (len(before) % 2) + '^' + chr(code % 0x80 + 64)
    return re.sub(r'(\\*)\\u00([0-9a-fA-F]{2})', caret, text)


class Rewritten:
    """The stdout of `gh api`."""

    def __init__(self, out):
        self.out = out

    def write(self, text):
        return self.out.write(as_gh_writes(text))

    def flush(self):
        self.out.flush()
