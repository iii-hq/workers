"""Offline only: every systemd-run -p of the platform controller is a transient form that systemd 255 accepts.

The runners are Ubuntu 24.04 (systemd 255). systemd-run parses each -p in
src/shared/bus-unit-util.c and PID 1 applies it in the transient setters of
src/core/dbus-{execute,service,cgroup,kill}.c. A form that either side refuses
fails the unit start ("Failed to set unit properties: Invalid argument"), and
only a live runner would show it. The table below is vendored from the v255
sources (line numbers are v255); a property or a form outside it fails here.

Scope: the input is the reviewed static -p values of our own scripts, not
untrusted text. The check covers property names and value forms, plus the
bounds we have needed; it does not re-implement every v255 parser (for example
base-0 integers or 64-bit overflow). A value outside this scope still fails
closed at unit start, with the property named in the error.
"""
import ipaddress
import re
import shlex
import time
import unittest
from pathlib import Path

INFRA = Path(__file__).resolve().parents[2] / 'platform-ci'
SOURCES = ('grant.sh', 'qualify.sh')

BOOLEAN = {'1', 'yes', 'y', 'true', 't', 'on', '0', 'no', 'n', 'false', 'f', 'off'}  # parse-util.c:22
# seccomp-util.c syscall_filter_sets[].name. The setter parses with
# SECCOMP_PARSE_PERMISSIVE: an unknown group is only logged and the bound is lost.
SYSCALL_GROUPS = {'@default', '@aio', '@basic-io', '@chown', '@clock', '@cpu-emulation', '@debug',
                  '@file-system', '@io-event', '@ipc', '@keyring', '@memlock', '@module', '@mount',
                  '@network-io', '@obsolete', '@pkey', '@privileged', '@process', '@raw-io', '@reboot',
                  '@resources', '@sandbox', '@setuid', '@signal', '@swap', '@sync', '@system-service',
                  '@timer', '@known'}
ARCHES = {'native', 'x86', 'x86-64', 'x32', 'arm', 'arm64', 'loongarch64', 'mips', 'mips64', 'mips64-n32',
          'mips-le', 'mips64-le', 'mips64-le-n32', 'parisc', 'parisc64', 'ppc', 'ppc64', 'ppc64-le',
          'riscv64', 's390', 's390x'}  # seccomp-util.c:174
NAMESPACES = {'cgroup', 'ipc', 'net', 'mnt', 'pid', 'user', 'uts'}
CONTROLLERS = {'cpu', 'cpuacct', 'cpuset', 'io', 'blkio', 'memory', 'devices', 'pids', 'bpf-firewall',
               'bpf-devices', 'bpf-foreign', 'bpf-socket-bind', 'bpf-restrict-network-interfaces'}
OUTPUTS = {'inherit', 'null', 'tty', 'kmsg', 'kmsg+console', 'journal', 'journal+console', 'socket'}
# time-util.c parse_sec() units.
TIME_UNITS = {'', 'usec', 'us', 'msec', 'ms', 'seconds', 'second', 'sec', 's', 'minutes', 'minute', 'min', 'm',
              'hours', 'hour', 'hr', 'h', 'days', 'day', 'd', 'weeks', 'week', 'w', 'months', 'month', 'M',
              'years', 'year', 'y'}
TIME_PART = re.compile(r'\s*(\d+(?:\.\d+)?)\s*([A-Za-z]*)\s*')
# af-list.h, from generate-af-list.sh: the AF_ names of <sys/socket.h>
# except AF_UNSPEC and AF_MAX (glibc 2.39, Ubuntu 24.04).
ADDRESS_FAMILIES = {
    'AF_ALG', 'AF_APPLETALK', 'AF_ASH', 'AF_ATMPVC', 'AF_ATMSVC', 'AF_AX25', 'AF_BLUETOOTH', 'AF_BRIDGE',
    'AF_CAIF', 'AF_CAN', 'AF_DECnet', 'AF_ECONET', 'AF_FILE', 'AF_IB', 'AF_IEEE802154', 'AF_INET', 'AF_INET6',
    'AF_IPX', 'AF_IRDA', 'AF_ISDN', 'AF_IUCV', 'AF_KCM', 'AF_KEY', 'AF_LLC', 'AF_LOCAL', 'AF_MCTP', 'AF_MPLS',
    'AF_NETBEUI', 'AF_NETLINK', 'AF_NETROM', 'AF_NFC', 'AF_PACKET', 'AF_PHONET', 'AF_PPPOX', 'AF_QIPCRTR',
    'AF_RDS', 'AF_ROSE', 'AF_ROUTE', 'AF_RXRPC', 'AF_SECURITY', 'AF_SMC', 'AF_SNA', 'AF_TIPC', 'AF_UNIX',
    'AF_VSOCK', 'AF_WANPIPE', 'AF_X25', 'AF_XDP'}
# errno-list.h, from generate-errno-list.sh: the E names of <errno.h>
# except ECANCELLED and EREFUSED (Linux 6.8 headers, Ubuntu 24.04).
ERRNO_NAMES = {
    'E2BIG', 'EACCES', 'EADDRINUSE', 'EADDRNOTAVAIL', 'EADV', 'EAFNOSUPPORT', 'EAGAIN', 'EALREADY', 'EBADE',
    'EBADF', 'EBADFD', 'EBADMSG', 'EBADR', 'EBADRQC', 'EBADSLT', 'EBFONT', 'EBUSY', 'ECANCELED', 'ECHILD',
    'ECHRNG', 'ECOMM', 'ECONNABORTED', 'ECONNREFUSED', 'ECONNRESET', 'EDEADLK', 'EDEADLOCK', 'EDESTADDRREQ',
    'EDOM', 'EDOTDOT', 'EDQUOT', 'EEXIST', 'EFAULT', 'EFBIG', 'EHOSTDOWN', 'EHOSTUNREACH', 'EHWPOISON', 'EIDRM',
    'EILSEQ', 'EINPROGRESS', 'EINTR', 'EINVAL', 'EIO', 'EISCONN', 'EISDIR', 'EISNAM', 'EKEYEXPIRED',
    'EKEYREJECTED', 'EKEYREVOKED', 'EL2HLT', 'EL2NSYNC', 'EL3HLT', 'EL3RST', 'ELIBACC', 'ELIBBAD', 'ELIBEXEC',
    'ELIBMAX', 'ELIBSCN', 'ELNRNG', 'ELOOP', 'EMEDIUMTYPE', 'EMFILE', 'EMLINK', 'EMSGSIZE', 'EMULTIHOP',
    'ENAMETOOLONG', 'ENAVAIL', 'ENETDOWN', 'ENETRESET', 'ENETUNREACH', 'ENFILE', 'ENOANO', 'ENOBUFS', 'ENOCSI',
    'ENODATA', 'ENODEV', 'ENOENT', 'ENOEXEC', 'ENOKEY', 'ENOLCK', 'ENOLINK', 'ENOMEDIUM', 'ENOMEM', 'ENOMSG',
    'ENONET', 'ENOPKG', 'ENOPROTOOPT', 'ENOSPC', 'ENOSR', 'ENOSTR', 'ENOSYS', 'ENOTBLK', 'ENOTCONN', 'ENOTDIR',
    'ENOTEMPTY', 'ENOTNAM', 'ENOTRECOVERABLE', 'ENOTSOCK', 'ENOTSUP', 'ENOTTY', 'ENOTUNIQ', 'ENXIO',
    'EOPNOTSUPP', 'EOVERFLOW', 'EOWNERDEAD', 'EPERM', 'EPFNOSUPPORT', 'EPIPE', 'EPROTO', 'EPROTONOSUPPORT',
    'EPROTOTYPE', 'ERANGE', 'EREMCHG', 'EREMOTE', 'EREMOTEIO', 'ERESTART', 'ERFKILL', 'EROFS', 'ESHUTDOWN',
    'ESOCKTNOSUPPORT', 'ESPIPE', 'ESRCH', 'ESRMNT', 'ESTALE', 'ESTRPIPE', 'ETIME', 'ETIMEDOUT', 'ETOOMANYREFS',
    'ETXTBSY', 'EUCLEAN', 'EUNATCH', 'EUSERS', 'EWOULDBLOCK', 'EXDEV', 'EXFULL'}
ERRNO_MAX = 4095  # errno-list.h:9


def absolute(path):
    return path.startswith('/') and '\0' not in path


def one_of(values, name='value'):
    return lambda v: None if v in values else f'{name} {v!r} not in {sorted(values)}'


def boolean(v):
    return None if v.lower() in BOOLEAN else f'{v!r} is not a boolean'


def words(check):
    """A space-separated list (EXTRACT_UNQUOTE); each word must pass `check`."""
    def run(v):
        bad = [w for w in shlex.split(v) if check(w)]
        return f'invalid entries {bad}' if bad else None
    return run


def inverted_list(check, empty_ok=True):
    """`[~]word...`, the (bas) filter form of bus-unit-util.c:1533; `check(word, allow_list)`."""
    def run(v):
        allow_list = not v.startswith('~')
        rest = v if allow_list else v[1:]
        if not rest.split():
            return None if empty_ok else 'empty list'
        bad = [w for w in rest.split() if check(w, allow_list)]
        return f'invalid entries {bad}' if bad else None
    return run


def address_family(w, _allow_list):
    # dbus-execute.c:2509-2511 af_from_name(); a word that is not in the af-list
    # table returns a bare -EINVAL. `none` is such a word: the client
    # (bus-unit-util.c:1533-1597) never turns it into the empty allow-list.
    return None if w in ADDRESS_FAMILIES else f'{w!r} is not an address family'


def errno_or_action(v, zero_ok=False):
    """seccomp_parse_errno_or_action(): `kill`, an errno name, or a number.

    parse_errno() (parse-util.c:334-352) takes 0..ERRNO_MAX; the
    SystemCallErrorNumber= setter then needs 1..ERRNO_MAX or kill
    (seccomp_errno_or_action_is_valid, seccomp-util.h:166)."""
    low = 0 if zero_ok else 1
    if v == 'kill' or v in ERRNO_NAMES or (re.fullmatch(r'\d+', v) and low <= int(v) <= ERRNO_MAX):
        return None
    return f'{v!r} is not kill, an errno name or {low}..{ERRNO_MAX}'


def syscall(w, allow_list):
    # parse_syscall_and_errno() (seccomp-util.c:2370-2400): name[:errno].
    name, colon, errno = w.partition(':')
    if colon:
        if allow_list:  # dbus-execute.c:2346-2347: bare -EINVAL
            return f'{w!r}: no errno in an allow-list'
        if why := errno_or_action(errno, zero_ok=True):
            return why
    if name.startswith('@'):
        return None if name in SYSCALL_GROUPS else f'unknown group {name!r}'
    return None if re.fullmatch(r'[a-z0-9_]+', name) else f'{name!r} is not a system call name'


def restrict_namespaces(v):
    if v.lower() in BOOLEAN:  # bus-unit-util.c:1605
        return None
    return inverted_list(lambda w, _: one_of(NAMESPACES, 'namespace')(w), empty_ok=False)(v)


def capabilities(v):
    rest = v[1:] if v.startswith('~') else v  # bus-unit-util.c:1452
    bad = [w for w in rest.split() if not re.fullmatch(r'(CAP_)?[A-Za-z_]+|\d+', w)]
    return f'invalid capabilities {bad}' if bad else None


def path_list(w):
    # dbus-execute.c:3142-3144: at most one '-', then at most one '+', then an absolute path.
    rest = w.removeprefix('-').removeprefix('+')
    return None if absolute(rest) else f'{w!r} is not [-][+]/path'


def bind(w):
    # bus-unit-util.c:1635-1668: [-]source[:destination[:rbind|norbind]], both absolute; one '-'.
    parts = w.removeprefix('-').split(':')
    if len(parts) > 3 or not all(absolute(p) for p in parts[:2]):
        return f'{w!r} is not [-]/src[:/dst[:opts]]'
    if len(parts) == 3 and parts[2] not in ('', 'rbind', 'norbind'):
        return f'{w!r} has bad options'
    return None


def output(v):
    # bus-unit-util.c:1358: fd:NAME, file:/p, append:/p, truncate:/p, or a table name.
    kind, _, rest = v.partition(':')
    if kind in ('file', 'append', 'truncate'):
        return None if absolute(rest) else f'{v!r} needs an absolute path'
    if kind == 'fd':
        return None if rest else f'{v!r} needs a name'
    return one_of(OUTPUTS, 'output')(v)


def timespan(v):
    """parse_sec(): `infinity` or number[unit] parts. One linear scan, no nested repetition."""
    if v == 'infinity':
        return None
    at = 0
    while at < len(v):
        m = TIME_PART.match(v, at)
        if not m or m.group(2) not in TIME_UNITS:
            return f'{v!r} is not a time span'
        at = m.end()
    return None if at else f'{v!r} is not a time span'


def permyriad(v):
    """parse_permyriad() (percent-util.c:57-157): N%, N.N% or N.NN% up to 100%, in 1/10000.
    None for any other word: the client then tries the absolute form, which refuses '%'."""
    m = re.fullmatch(r'(\d+)(?:\.(\d{1,2}))?%', v)
    if not m:
        return None
    scaled = int(m.group(1)) * 100 + int((m.group(2) or '0').ljust(2, '0'))
    return scaled if scaled <= 10000 else None


def size(v):
    """MemoryMax= (bus-unit-util.c:622-673): infinity, a percentage, or parse_size().
    PID 1 needs at least one byte (dbus-cgroup.c:955-985, BUS_DEFINE_SET_CGROUP_LIMIT minimum 1)."""
    if v == 'infinity':
        return None
    scaled = permyriad(v)
    if scaled is not None:
        return None if scaled > 0 else f'{v!r} is not in (0%, 100%]'
    m = re.fullmatch(r'(\d+)[KMGTPE]?', v)
    return None if m and int(m.group(1)) >= 1 else f'{v!r} is not a size of at least one byte'


def tasks_max(v):
    """TasksMax= (bus-unit-util.c:622-673): infinity, a percentage, or an integer.
    PID 1 needs TasksMax >= 1 (dbus-cgroup.c:1048-1050) and a scale in
    [1, UINT32_MAX), so 100% is refused too (dbus-cgroup.c:1084)."""
    if v == 'infinity':
        return None
    scaled = permyriad(v)
    if scaled is not None:
        return None if 0 < scaled < 10000 else f'{v!r} is not in (0%, 100%)'
    return None if re.fullmatch(r'\d+', v) and int(v) >= 1 else f'{v!r} is not an integer >= 1'


def rlimit(v):
    return None if re.fullmatch(r'(\d+[KMGTPE]?|infinity)(:(\d+[KMGTPE]?|infinity))?', v) else f'{v!r}'


def ip_entry(w):
    if w in ('any', 'localhost', 'link-local', 'multicast'):  # bus-unit-util.c:854-894
        return None
    try:
        ipaddress.ip_network(w, strict=False)
    except ValueError:
        return f'{w!r} is not an address prefix'
    return None


def delegate(v):
    if v.lower() in BOOLEAN:  # bus-unit-util.c:610; else DelegateControllers
        return None
    bad = [w for w in v.split() if w not in CONTROLLERS]
    return f'unknown controllers {bad}' if bad else None


def identity(v):
    return None if re.fullmatch(r'[A-Za-z_][A-Za-z0-9_-]*|\d+', v) else f'{v!r} is not a user or group'


# name -> (form check, v255 client parser line, v255 PID 1 setter).
PROPERTIES = {
    'BindPaths': (words(bind), 'bus-unit-util.c:1635', 'dbus-execute.c:3295'),
    'BindReadOnlyPaths': (words(bind), 'bus-unit-util.c:1636', 'dbus-execute.c:3295'),
    'CapabilityBoundingSet': (capabilities, 'bus-unit-util.c:1452', 'dbus-execute.c:1855'),
    'Delegate': (delegate, 'bus-unit-util.c:610', 'dbus-cgroup.c:533'),
    'Group': (identity, 'bus-unit-util.c:1029', 'dbus-execute.c:1496'),
    'InaccessiblePaths': (words(path_list), 'bus-unit-util.c:1091', 'dbus-execute.c:3129'),
    'IPAddressDeny': (words(ip_entry), 'bus-unit-util.c:825', 'dbus-cgroup.c:1891'),
    'KeyringMode': (one_of({'inherit', 'private', 'shared'}), 'bus-unit-util.c:1044', 'dbus-execute.c:1819'),
    'KillMode': (one_of({'control-group', 'process', 'mixed', 'none'}), 'bus-unit-util.c:2195',
                 'dbus-kill.c:59'),
    'LimitCORE': (rlimit, 'bus-unit-util.c:1410', 'dbus-execute.c:3400'),
    'LimitNOFILE': (rlimit, 'bus-unit-util.c:1410', 'dbus-execute.c:3400'),  # every Limit* form
    'LockPersonality': (boolean, 'bus-unit-util.c:1078', 'dbus-execute.c:1792'),
    'MemoryMax': (size, 'bus-unit-util.c:627', 'dbus-cgroup.c:1226'),
    'MountAPIVFS': (boolean, 'bus-unit-util.c:1076', 'dbus-execute.c:2708'),
    'NoNewPrivileges': (boolean, 'bus-unit-util.c:1065', 'dbus-execute.c:1750'),
    'PrivateDevices': (boolean, 'bus-unit-util.c:1060', 'dbus-execute.c:1735'),
    'PrivateIPC': (boolean, 'bus-unit-util.c:1064', 'dbus-execute.c:1744'),
    'PrivateNetwork': (boolean, 'bus-unit-util.c:1061', 'dbus-execute.c:1741'),
    'PrivateTmp': (boolean, 'bus-unit-util.c:1059', 'dbus-execute.c:1732'),
    'ProtectClock': (boolean, 'bus-unit-util.c:1074', 'dbus-execute.c:1780'),
    # Boolean only in v255 (`strict`/`private` came later).
    'ProtectControlGroups': (boolean, 'bus-unit-util.c:1075', 'dbus-execute.c:1783'),
    'ProtectHome': (one_of(BOOLEAN | {'read-only', 'tmpfs'}), 'bus-unit-util.c:1038', 'dbus-execute.c:1816'),
    'ProtectHostname': (boolean, 'bus-unit-util.c:1079', 'dbus-execute.c:1795'),
    'ProtectKernelLogs': (boolean, 'bus-unit-util.c:1073', 'dbus-execute.c:1777'),
    'ProtectKernelModules': (boolean, 'bus-unit-util.c:1072', 'dbus-execute.c:1774'),
    'ProtectKernelTunables': (boolean, 'bus-unit-util.c:1071', 'dbus-execute.c:1771'),
    'ProtectProc': (one_of({'default', 'noaccess', 'invisible', 'ptraceable'}), 'bus-unit-util.c:1045',
                    'dbus-execute.c:1822'),
    'ProtectSystem': (one_of(BOOLEAN | {'full', 'strict'}), 'bus-unit-util.c:1037', 'dbus-execute.c:1813'),
    'ReadWritePaths': (words(path_list), 'bus-unit-util.c:1089', 'dbus-execute.c:3129'),
    'RestrictAddressFamilies': (inverted_list(address_family), 'bus-unit-util.c:1533', 'dbus-execute.c:2466'),
    'RestrictNamespaces': (restrict_namespaces, 'bus-unit-util.c:1605', 'dbus-execute.c:1861'),
    'RestrictRealtime': (boolean, 'bus-unit-util.c:1068', 'dbus-execute.c:1759'),
    'RestrictSUIDSGID': (boolean, 'bus-unit-util.c:1081', 'dbus-execute.c:1762'),
    'RootDirectory': (lambda v: None if absolute(v) else f'{v!r}', 'bus-unit-util.c:1035',
                      'dbus-execute.c:1629'),
    'RuntimeMaxSec': (timespan, 'bus-unit-util.c:2269', 'dbus-service.c:593'),
    'StandardError': (output, 'bus-unit-util.c:1359', 'dbus-execute.c:1711'),
    'StandardOutput': (output, 'bus-unit-util.c:1358', 'dbus-execute.c:1708'),
    'SystemCallArchitectures': (words(lambda w: None if w in ARCHES else w), 'bus-unit-util.c:1098',
                                'dbus-execute.c:2432'),
    'SystemCallErrorNumber': (errno_or_action, 'bus-unit-util.c:1124', 'dbus-execute.c:2283'),
    'SystemCallFilter': (inverted_list(syscall), 'bus-unit-util.c:1535', 'dbus-execute.c:2286'),
    'TasksMax': (tasks_max, 'bus-unit-util.c:631', 'dbus-cgroup.c:1093'),
    'TimeoutStopSec': (timespan, 'bus-unit-util.c:2275', 'dbus-service.c:577'),
    'UMask': (lambda v: None if re.fullmatch(r'0?[0-7]{1,3}', v) else f'{v!r}', 'bus-unit-util.c:1138',
              'dbus-execute.c:1831'),
    'User': (identity, 'bus-unit-util.c:1028', 'dbus-execute.c:1493'),
}


def refusal(assignment):
    """None when systemd 255 accepts `Name=value` as a transient property, else why not."""
    name, eq, value = assignment.partition('=')
    if not eq:
        return f'{assignment!r} is not an assignment'
    if name not in PROPERTIES:
        return f'{name} is not in the vendored systemd 255 transient list'
    check, client, server = PROPERTIES[name]
    why = check(value)
    return f'{assignment!r}: {why} ({client}, {server})' if why else None


WORD = r"""'[^']*'|"(?:[^"\\]|\\.)*"|[^\s;|&)]+"""


def controller_properties():
    """Every `-p` word of the controller scripts, with shell variables as absolute paths."""
    found = []
    for name in SOURCES:
        text = (INFRA / name).read_text().replace('\\\n', ' ')
        for m in re.finditer(r'(?<![\w-])-p\s+(' + WORD + ')', text):
            if text[:m.start()].rstrip().endswith('mkdir'):
                continue
            word = re.sub(r'\$\{?([A-Za-z_][A-Za-z0-9_]*)\}?', r'/pt/\1', m.group(1))
            [value] = shlex.split(word)
            found.append((name, value))
    return found


class TransientProperties(unittest.TestCase):
    def test_every_controller_property_is_a_systemd_255_transient_form(self):
        found = controller_properties()
        refused = [f'{name}: {why}' for name, value in found if (why := refusal(value))]
        self.assertEqual(refused, [])
        # The root step, control, acceptance, build and probe units are all in the scan.
        values = {value for _, value in found}
        for expected in ('CapabilityBoundingSet=CAP_MAC_ADMIN', 'MemoryMax=6G', 'User=ptaccept', 'User=ptbuild',
                         'ProtectProc=default', 'StandardError=truncate:/pt/err', 'SystemCallErrorNumber=EPERM'):
            self.assertIn(expected, values)
        self.assertGreater(len(found), 80)

    def test_the_forms_that_systemd_255_refuses_fail_here(self):
        for assignment in (
            # Run 49577669670: the root step of 90df1eea and 273d25e1.
            'RestrictAddressFamilies=none',
            'RestrictAddressFamilies=~none',
            'ProtectControlGroups=strict',   # v257+
            'ProtectHostname=private',       # v258+
            'SystemCallFilter=~@nonexistent',
            'SystemCallArchitectures=amd64',
            'InaccessiblePaths=run/dbus',
            'BindReadOnlyPaths=/a:b',
            'StandardError=truncate:err',
            'PrivateUsers=yes',              # not vendored: add it with its v255 lines first
            'UMask=0999',
        ):
            self.assertIsNotNone(refusal(assignment), assignment)
        self.assertIn('af_from_name', Path(__file__).read_text())

    def test_value_bounds_follow_the_v255_parsers(self):
        refused = (
            'RuntimeMaxSec=5x', 'RuntimeMaxSec=1.5.3s', 'RuntimeMaxSec=',
            'RestrictAddressFamilies=AF_UNSPEC', 'RestrictAddressFamilies=AF_MAX', 'RestrictAddressFamilies=AF_BOGUS',
            'SystemCallErrorNumber=999999', 'SystemCallErrorNumber=4096', 'SystemCallErrorNumber=0',
            'SystemCallErrorNumber=EBOGUS', 'SystemCallFilter=~kill:999999', 'SystemCallFilter=~kill:EBOGUS',
            'InaccessiblePaths=--/tmp', 'InaccessiblePaths=-++/tmp', 'InaccessiblePaths=+-/tmp',
            'ReadWritePaths=--/tmp', 'BindPaths=--/tmp', 'BindReadOnlyPaths=--/a:/b',
            'MemoryMax=101%', 'MemoryMax=0%', 'MemoryMax=0', 'MemoryMax=1.234%',
            'TasksMax=101%', 'TasksMax=100%', 'TasksMax=0%',
            'SystemCallFilter=kill:EPERM', 'SystemCallFilter=@sync:kill',
            'TasksMax=0',
        )
        for assignment in refused:
            self.assertIsNotNone(refusal(assignment), assignment)
        accepted = (
            'RuntimeMaxSec=5min 30s', 'RuntimeMaxSec=1h30m', 'RuntimeMaxSec=2.5s', 'RuntimeMaxSec=180',
            'RestrictAddressFamilies=~AF_PACKET AF_NETLINK',
            'SystemCallErrorNumber=kill', 'SystemCallErrorNumber=4095', 'SystemCallErrorNumber=EAFNOSUPPORT',
            'SystemCallFilter=~kill:EPERM', 'SystemCallFilter=~kill:0', 'SystemCallFilter=~@sync:kill',
            'SystemCallFilter=kill tkill',
            'InaccessiblePaths=-+/tmp', 'InaccessiblePaths=+/tmp', 'BindPaths=-/a:/b:rbind',
            'MemoryMax=100%', 'MemoryMax=0.01%', 'MemoryMax=1',
            'TasksMax=99.99%', 'TasksMax=1', 'TasksMax=infinity',
        )
        for assignment in accepted:
            self.assertIsNone(refusal(assignment), assignment)

    def test_a_long_malformed_duration_fails_fast(self):
        started = time.monotonic()
        self.assertIsNotNone(refusal('RuntimeMaxSec=' + '1' * 10_000 + 'x'))
        self.assertLess(time.monotonic() - started, 1.0)

    def test_the_empty_allow_list_is_accepted_and_scanned(self):
        # (true, []) reaches dbus-execute.c:2489: allow-list, no family; at
        # exec seccomp-util.c:1621 makes every socket() return EAFNOSUPPORT.
        self.assertIsNone(refusal('RestrictAddressFamilies='))
        self.assertIsNone(refusal('RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX'))
        root_step = (INFRA / 'grant.sh').read_text()
        root_step = root_step[root_step.index('pt_root_step() {'):]
        self.assertIn('-p RestrictAddressFamilies= \\\n', root_step[:root_step.index('unit_gone')])


if __name__ == '__main__':
    unittest.main()
