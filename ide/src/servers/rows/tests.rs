//! Whose a server is and what may be stopped, on machines made up here: what
//! each platform lets one read, and who runs under whom.

use iii_processes::AddressFamily;

use super::*;

/// This worker in every machine here, started by a shell.
const WORKER: u32 = 50;

#[derive(Default)]
struct Made {
    procs: Vec<ProcInfo>,
    env: HashMap<u32, Env>,
    group: HashMap<u32, u32>,
    /// Where it isn't the group.
    session: HashMap<u32, u32>,
    /// Listed, and ended by now.
    ended: HashSet<u32>,
    /// The system doesn't say when they started, as macOS of another user's.
    without_start: HashSet<u32>,
    terminals: HashSet<u32>,
    others: HashSet<u32>,
    listeners: Vec<SocketListener>,
    foreign: Vec<ForeignPort>,
    roots: Roots,
}

impl Machine for Made {
    fn env(&self, pid: u32) -> Option<Env> {
        self.env.get(&pid).cloned()
    }
    fn group(&self, pid: u32) -> Option<u32> {
        self.group.get(&pid).copied()
    }
    fn group_key(&self, group: u32) -> Option<String> {
        let first = self.procs.iter().any(|proc| proc.pid == group);
        first.then(|| format!("{group}-1"))
    }
    fn session(&self, pid: u32) -> Option<u32> {
        self.session.get(&pid).copied().or_else(|| self.group(pid))
    }
    fn is_running(&self, pid: u32) -> bool {
        !self.ended.contains(&pid)
    }
    fn leads_terminal(&self, pid: u32) -> bool {
        self.terminals.contains(&pid)
    }
    fn start_token(&self, pid: u32) -> Option<u64> {
        let there = self.procs.iter().any(|proc| proc.pid == pid);
        let there = there && !self.without_start.contains(&pid);
        there.then(|| u64::from(pid) * 10)
    }
    fn started_at_ms(&self, _: u32) -> Option<u64> {
        Some(1_000)
    }
    fn same_user(&self, pid: u32) -> bool {
        !self.others.contains(&pid)
    }
    fn is_file(&self, path: &Path) -> bool {
        path.starts_with("/work") && path.extension().is_some()
    }
}

fn started_from(session: &str) -> Env {
    Env {
        started_from: Some(session.to_string()),
        ..Env::default()
    }
}

fn agent_session(session: &str) -> Env {
    Env {
        agent_session: Some(session.to_string()),
        ..Env::default()
    }
}

fn worker() -> Env {
    Env {
        worker: true,
        ..Env::default()
    }
}

impl Made {
    fn new() -> Self {
        let mut made = Self {
            roots: Roots {
                worker: WORKER,
                ..Roots::default()
            },
            ..Self::default()
        };
        made.runs(40, 1, 40, "zsh", Some(Env::default()));
        made.runs(WORKER, 40, WORKER, "ide", Some(worker()));
        made
    }

    /// `env` is `None` where it can't be read.
    fn runs(&mut self, pid: u32, ppid: u32, group: u32, name: &str, env: Option<Env>) {
        self.procs.push(ProcInfo {
            pid,
            ppid: Some(ppid),
            name: name.to_string(),
            argv: vec![name.to_string()],
            cwd: Some("/work/app".to_string()),
        });
        self.group.insert(pid, group);
        if let Some(env) = env {
            self.env.insert(pid, env);
        }
    }

    fn listens(&mut self, pid: u32, address: &str, port: u16) {
        self.listeners.push(SocketListener {
            port,
            address: address.to_string(),
            family: if address.contains(':') {
                AddressFamily::Ipv6
            } else {
                AddressFamily::Ipv4
            },
            pid,
        });
    }

    fn servers(&self) -> Vec<Server> {
        let table = ProcTable::from_procs(self.procs.clone());
        found(&table, &self.listeners, &self.foreign, &self.roots, self)
            .into_iter()
            .map(|found| found.server)
            .collect()
    }

    fn server(&self, port: u16) -> Option<Server> {
        self.servers().into_iter().find(|it| it.port == port)
    }
}

/// `node` 300 under what an agent runs a command with.
fn under(shell: Option<Env>, agent: impl FnOnce(&mut Made)) -> Made {
    let mut made = Made::new();
    agent(&mut made);
    made.runs(200, 100, 200, "zsh", shell);
    made.runs(300, 200, 200, "node", Some(agent_session("chat")));
    made.listens(300, "127.0.0.1", 5173);
    made
}

#[test]
fn a_command_of_this_worker_belongs_to_its_chat() {
    let mut made = Made::new();
    made.runs(300, 1, 200, "node", Some(started_from("chat")));
    made.listens(300, "127.0.0.1", 5173);
    let server = made.server(5173).unwrap();
    assert_eq!(server.session_id.as_deref(), Some("chat"));
    assert_eq!(server.from, Some(StartedBy::Agent));
    assert!(server.can_stop && !server.ask_first);
    assert_eq!(server.url, "http://localhost:5173");
    assert_eq!(server.folder.as_deref(), Some("/work/app"));
}

/// An ACP agent has the variable itself, Claude Code only its shells. macOS
/// doesn't say what `/bin/zsh` was started with.
#[test]
fn a_server_of_either_kind_of_agent_is_its_chats() {
    for shell in [Some(agent_session("chat")), None] {
        let acp = under(shell.clone(), |made| {
            made.runs(90, 40, 90, "acp-client", Some(worker()));
            made.runs(100, 90, 100, "codex", Some(agent_session("chat")));
        });
        let claude = under(shell, |made| {
            made.runs(90, 1, 90, "claude", Some(agent_session("another chat")));
            made.runs(100, 90, 100, "claude", Some(Env::default()));
        });
        for made in [acp, claude] {
            let server = made.server(5173).expect("a server of the chat");
            assert_eq!(server.session_id.as_deref(), Some("chat"));
            assert_eq!(server.from, Some(StartedBy::Agent));
            assert!(server.can_stop);
        }
    }
}

/// Claude Code's own list of commands knows the group, not the server.
#[test]
fn a_server_names_the_group_of_the_command_that_started_it() {
    let made = under(Some(agent_session("chat")), |made| {
        made.runs(100, 1, 100, "claude", Some(Env::default()));
    });
    assert_eq!(made.server(5173).unwrap().group.as_deref(), Some("200-1"));
    // Left behind: the number alone could be somebody else's by now.
    let mut made = Made::new();
    made.runs(300, 1, 200, "node", Some(agent_session("chat")));
    made.listens(300, "127.0.0.1", 5173);
    assert_eq!(made.server(5173).unwrap().group, None);
}

/// The command that started it has ended (`nohup … &`): the first process, or
/// what takes its place, is its parent now. It is not an agent by itself.
#[test]
fn a_server_left_behind_is_not_taken_for_the_agent() {
    for reaper in [None, Some("systemd"), Some("iii:c:default"), Some("tini")] {
        let mut made = Made::new();
        let parent = match reaper {
            None => 1,
            Some(name) => {
                made.runs(100, 1, 100, name, Some(Env::default()));
                100
            }
        };
        made.runs(300, parent, 200, "node", Some(agent_session("chat")));
        made.listens(300, "127.0.0.1", 5173);
        let server = made.server(5173).expect("still the chat's");
        assert_eq!(server.session_id.as_deref(), Some("chat"), "{reaper:?}");
        assert!(server.can_stop, "{reaper:?}");
    }
}

#[test]
fn an_agent_and_its_helper_programs_are_no_servers() {
    // The agent has the variable itself.
    let mut made = Made::new();
    made.runs(90, 40, 90, "acp-client", Some(worker()));
    made.runs(100, 90, 100, "codex", Some(agent_session("chat")));
    made.listens(100, "127.0.0.1", 1001);
    // In a group of its own, but started by the agent directly.
    made.runs(101, 100, 101, "node", Some(agent_session("chat")));
    made.listens(101, "127.0.0.1", 1002);
    // Further down, in the agent's group.
    made.runs(102, 101, 100, "node", Some(agent_session("chat")));
    made.listens(102, "127.0.0.1", 1003);
    assert!(made.servers().is_empty(), "{:?}", made.servers());

    // Only what it starts has it.
    let mut made = Made::new();
    made.runs(100, 1, 100, "claude", Some(Env::default()));
    made.runs(101, 100, 100, "node", Some(agent_session("chat")));
    made.listens(101, "127.0.0.1", 1002);
    assert!(made.servers().is_empty(), "{:?}", made.servers());
}

#[test]
fn iiis_own_parts_and_a_driven_browser_are_never_shown() {
    let mut made = Made::new();
    made.listens(WORKER, "127.0.0.1", 1001);
    for (pid, name) in [(60, "iii"), (61, "iii:e:default"), (62, "iii:c:default")] {
        made.runs(pid, 1, pid, name, Some(Env::default()));
        made.listens(pid, "0.0.0.0", 1000 + pid as u16);
    }
    // Also a worker that a chat's command started.
    let env = Env {
        worker: true,
        ..started_from("chat")
    };
    made.runs(63, 1, 63, "http", Some(env));
    made.listens(63, "0.0.0.0", 3111);
    made.runs(64, 1, 64, "chrome", Some(started_from("chat")));
    made.procs.last_mut().unwrap().argv =
        vec!["chrome".into(), "--remote-debugging-port=9222".into()];
    made.listens(64, "127.0.0.1", 9222);
    assert!(made.servers().is_empty(), "{:?}", made.servers());
}

#[test]
fn one_started_outside_iii_is_asked_about_first() {
    let mut made = Made::new();
    made.runs(300, 1, 300, "node", Some(Env::default()));
    made.listens(300, "127.0.0.1", 5173);
    let server = made.server(5173).unwrap();
    assert_eq!((server.session_id, server.from), (None, None));
    assert!(server.can_stop && server.ask_first);
}

/// `/usr/bin/python3` on macOS says nothing about itself. What this worker
/// started it knows all the same.
#[test]
fn what_cant_be_read_is_known_by_what_is_above_it() {
    let mut made = Made::new();
    made.runs(200, WORKER, 200, "sh", None);
    made.runs(300, 200, 200, "python3", None);
    made.listens(300, "127.0.0.1", 8000);
    made.runs(210, WORKER, 210, "sh", None);
    made.runs(310, 210, 310, "python3", None);
    made.listens(310, "127.0.0.1", 8001);
    made.roots.jobs = vec![JobRoot {
        pid: 200,
        start: Some(2000),
        id: "script-1".into(),
        session: Some("chat".into()),
        for_a_person: true,
    }];
    made.roots.terminals = vec![TerminalRoot {
        pid: 210,
        session: Some("chat".into()),
    }];
    let script = made.server(8000).unwrap();
    assert_eq!(script.session_id.as_deref(), Some("chat"));
    assert_eq!(script.from, Some(StartedBy::Script));
    assert_eq!(script.job_id.as_deref(), Some("script-1"));
    assert!(script.can_stop);
    let terminal = made.server(8001).unwrap();
    assert_eq!(terminal.session_id.as_deref(), Some("chat"));
    assert_eq!(terminal.from, Some(StartedBy::Terminal));
    assert!(terminal.can_stop, "a shell gives a job its own group");
}

/// The jobs are read first, then the processes. In between a job's command can end
/// and its number go to somebody else.
#[test]
fn a_number_that_changed_hands_names_no_job() {
    // What is at 200 now started at 2000. Below it is one more, and one is only in
    // its group. The first two can't be read, so a job would name their chat.
    let mut made = Made::new();
    made.runs(200, 1, 200, "python3", None);
    made.listens(200, "127.0.0.1", 8000);
    made.runs(300, 200, 300, "python3", None);
    made.listens(300, "127.0.0.1", 8001);
    made.runs(400, 1, 200, "node", Some(Env::default()));
    made.listens(400, "127.0.0.1", 8002);
    let of_jobs = |made: &mut Made, start| {
        made.roots.jobs = vec![JobRoot {
            pid: 200,
            start,
            id: "job".into(),
            session: Some("chat".into()),
            for_a_person: false,
        }];
        let servers = made.servers().into_iter();
        servers.map(|it| it.job_id.is_some()).collect::<Vec<_>>()
    };
    assert_eq!(of_jobs(&mut made, Some(1999)), [false; 3]);
    assert_eq!(made.server(8001).unwrap().session_id, None);
    // The job's own process, or one whose start couldn't be read.
    assert_eq!(of_jobs(&mut made, Some(2000)), [true; 3]);
    let below = made.server(8001).unwrap();
    assert_eq!(below.session_id.as_deref(), Some("chat"));
    assert_eq!(of_jobs(&mut made, None), [true; 3]);
    // Its command has ended, and what it left in the group runs on.
    let mut made = Made::new();
    made.runs(400, 1, 200, "node", Some(Env::default()));
    made.listens(400, "127.0.0.1", 8002);
    assert_eq!(of_jobs(&mut made, Some(1999)), [true]);
}

#[test]
fn one_that_shares_its_group_with_what_must_stay_cant_be_stopped() {
    let why = |made: &Made| {
        let server = made.server(5173).unwrap();
        assert!(!server.can_stop && !server.ask_first);
        server.why_not.unwrap()
    };
    let with = |group: u32| {
        let mut made = Made::new();
        made.runs(300, 1, group, "node", Some(started_from("chat")));
        made.listens(300, "127.0.0.1", 5173);
        made
    };
    // This worker, the shell above it, another worker, the engine.
    assert_eq!(why(&with(WORKER)), WITH_III);
    assert_eq!(why(&with(40)), WITH_III);
    let mut made = with(70);
    made.runs(70, 1, 70, "http", Some(worker()));
    assert_eq!(why(&made), WITH_III);
    // An agent, of another chat.
    let mut made = with(100);
    made.runs(90, 40, 90, "acp-client", Some(worker()));
    made.runs(100, 90, 100, "codex", Some(agent_session("another chat")));
    assert_eq!(why(&made), WITH_AGENT);
    // One started by hand by something of the chat: nothing tells it from the
    // chat's other programs but its name. It listens itself, has a helper that
    // does, or left one behind.
    for (pid, ppid) in [(100, 1), (300, 100), (300, 1)] {
        let mut made = Made::new();
        made.runs(100, 1, 100, "claude", Some(started_from("chat")));
        if pid != 100 {
            made.runs(pid, ppid, 100, "node", Some(started_from("chat")));
        }
        made.listens(pid, "127.0.0.1", 5173);
        assert_eq!(why(&made), WITH_AGENT, "{pid} under {ppid}");
    }
    // Beside it: a script that starts both has one group for them.
    let mut made = Made::new();
    made.runs(200, 1, 200, "sh", Some(started_from("chat")));
    made.runs(300, 200, 200, "node", Some(started_from("chat")));
    made.runs(301, 200, 200, "claude", Some(started_from("chat")));
    made.listens(300, "127.0.0.1", 5173);
    assert_eq!(why(&made), WITH_AGENT);
    // A terminal's program: this worker's, and anybody's.
    let mut made = with(80);
    made.runs(80, WORKER, 80, "zsh", None);
    made.roots.terminals = vec![TerminalRoot {
        pid: 80,
        session: None,
    }];
    assert_eq!(why(&made), WITH_TERMINAL);
    let mut made = with(80);
    made.runs(80, 1, 80, "zsh", None);
    made.terminals.insert(80);
    assert_eq!(why(&made), WITH_TERMINAL);
    // Nothing to signal.
    let mut made = with(200);
    made.group.remove(&300);
    assert_eq!(why(&made), NO_GROUP);
}

/// What an agent started by hand runs as a command has a group of its own, and
/// a server may use an agent itself.
#[test]
fn a_server_beside_an_agent_started_by_hand_can_be_stopped() {
    let mut made = Made::new();
    made.runs(100, 1, 100, "claude", Some(started_from("chat")));
    made.runs(300, 100, 300, "node", Some(started_from("chat")));
    made.listens(300, "127.0.0.1", 5173);
    made.runs(301, 300, 300, "codex", Some(started_from("chat")));
    assert!(made.server(5173).unwrap().can_stop);
}

#[test]
fn a_program_on_one_port_is_one_server_and_two_are_two() {
    let mut made = Made::new();
    made.runs(300, 1, 300, "node", Some(started_from("a")));
    made.listens(300, "127.0.0.1", 5173);
    made.listens(300, "::", 5173);
    made.listens(300, "127.0.0.1", 24678);
    made.runs(301, 1, 301, "node", Some(started_from("b")));
    made.listens(301, "::1", 5173);
    let servers = made.servers();
    let rows: Vec<_> = servers
        .iter()
        .map(|it| (it.port, it.host.as_str(), it.session_id.as_deref()))
        .collect();
    assert_eq!(
        rows,
        [
            (5173, "::", Some("a")),
            (5173, "::1", Some("b")),
            (24678, "127.0.0.1", Some("a"))
        ]
    );
    assert_ne!(servers[0].id, servers[1].id);
}

/// gunicorn's workers and node's cluster all listen on the port their parent
/// opened, and macOS names every one of them. A stop reaches those in its group.
#[test]
fn a_server_and_its_helpers_on_its_port_are_one() {
    let mut made = Made::new();
    made.runs(300, 1, 300, "gunicorn", Some(started_from("chat")));
    made.listens(300, "127.0.0.1", 8000);
    // The second one's own parent has no port. The third left the group, so it
    // is a server of its own.
    for (pid, ppid, group) in [(301, 300, 300), (302, 299, 300), (303, 300, 303)] {
        made.runs(pid, ppid, group, "gunicorn", Some(started_from("chat")));
        made.listens(pid, "127.0.0.1", 8000);
    }
    made.runs(299, 300, 300, "sh", Some(started_from("chat")));
    made.listens(301, "0.0.0.0", 8000);
    made.listens(301, "127.0.0.1", 9000);
    let servers = made.servers();
    let rows: Vec<_> = servers
        .iter()
        .map(|it| (it.id.as_str(), it.host.as_str(), it.also_ends.as_slice()))
        .collect();
    assert_eq!(
        rows,
        [
            ("300-3000-8000", "0.0.0.0", [9000].as_slice()),
            ("303-3030-8000", "127.0.0.1", [].as_slice()),
            ("301-3010-9000", "127.0.0.1", [8000].as_slice()),
        ]
    );
}

/// Of some the program can be read, of others only that the port is taken.
#[test]
fn another_users_server_is_shown_and_cant_be_stopped() {
    let mut made = Made::new();
    made.runs(65, 1, 65, "postgres", Some(Env::default()));
    made.others.insert(65);
    made.listens(65, "127.0.0.1", 5432);
    for (port, address) in [(8080, "127.0.0.1"), (22, "0.0.0.0"), (8080, "::")] {
        let address = address.to_string();
        made.foreign.push(ForeignPort { port, address });
    }
    let servers = made.servers();
    let rows: Vec<_> = servers
        .iter()
        .map(|it| (it.port, it.host.as_str(), it.name.as_deref()))
        .collect();
    assert_eq!(
        rows,
        [
            (22, "0.0.0.0", None),
            (5432, "127.0.0.1", Some("postgres")),
            (8080, "::", None)
        ]
    );
    for server in &servers {
        assert!(!server.can_stop && !server.ask_first);
        let why_not = match server.name {
            Some(_) => OF_ANOTHER_USER,
            None => NOT_READABLE,
        };
        assert_eq!(server.why_not.as_deref(), Some(why_not));
    }
}

/// Who else is in a server's group, as far as that can be read.
#[test]
fn a_group_has_strangers_only_when_it_is_known() {
    let ours = || Some(started_from("chat"));
    let agents = || Some(agent_session("chat"));
    for (server, env, of_another_chat, of_no_chat, unknown) in [
        (ours(), ours(), false, false, false),
        (ours(), agents(), false, false, false),
        // In the session of the chat's command, so started by it.
        (ours(), None, false, false, false),
        (ours(), Some(started_from("other")), true, false, false),
        (ours(), Some(Env::default()), false, true, false),
        // An agent's own mark says nothing about who else is in there.
        (agents(), agents(), false, false, false),
        (agents(), None, false, false, true),
        (agents(), ours(), false, false, false),
    ] {
        let mut made = Made::new();
        made.runs(300, 1, 300, "node", server);
        made.listens(300, "127.0.0.1", 5173);
        made.runs(301, 1, 300, "sleep", env.clone());
        made.runs(302, 1, 302, "sleep", Some(started_from("elsewhere")));
        let table = ProcTable::from_procs(made.procs.clone());
        let found = found(&table, &made.listeners, &[], &made.roots, &made);
        let strangers = Strangers {
            of_another_chat,
            of_no_chat,
            unknown,
        };
        assert_eq!(found[0].strangers, strangers, "{env:?}");
        assert_eq!(found[0].server.ask_first, of_another_chat, "{env:?}");
    }
}

/// With no environment to read at all, a job of this worker says whose its session
/// is, as long as the job's number still stands for it.
#[test]
fn a_job_speaks_for_all_in_its_session() {
    for (session, start, unknown) in [("chat", 3000, false), ("chat", 1, true)] {
        let mut made = Made::new();
        made.runs(299, WORKER, 299, "sh", Some(agent_session("chat")));
        made.runs(300, WORKER, 300, "sh", None);
        made.runs(301, 299, 300, "node", None);
        made.listens(301, "127.0.0.1", 5173);
        made.roots.jobs.push(JobRoot {
            id: "job".to_string(),
            pid: 300,
            start: Some(start),
            session: Some(session.to_string()),
            for_a_person: false,
        });
        let table = ProcTable::from_procs(made.procs.clone());
        let found = found(&table, &made.listeners, &[], &made.roots, &made);
        assert_eq!(found[0].server.session_id.as_deref(), Some("chat"));
        assert_eq!(found[0].strangers.unknown, unknown, "{start}");
    }
}

/// One that can't be read counts while it runs, also without a start, and not once
/// it has ended, though its parent hasn't asked for it yet.
#[test]
fn an_unread_program_counts_for_as_long_as_it_runs() {
    for (ended, unknown) in [(false, true), (true, false)] {
        let mut made = Made::new();
        made.runs(300, 1, 300, "node", Some(agent_session("chat")));
        made.listens(300, "127.0.0.1", 5173);
        made.runs(301, 300, 300, "helper", None);
        made.without_start.extend((!ended).then_some(301));
        made.ended.extend(ended.then_some(301));
        let table = ProcTable::from_procs(made.procs.clone());
        let found = found(&table, &made.listeners, &[], &made.roots, &made);
        assert_eq!(found[0].strangers.unknown, unknown, "ended: {ended}");
    }
}

/// A shell with job control gives each of its programs a group of its own, in the
/// session of the command.
#[test]
fn the_command_that_began_the_session_speaks_for_its_groups() {
    for (chat, unknown) in [("chat", false), ("other", true)] {
        let mut made = Made::new();
        made.runs(300, WORKER, 300, "sh", Some(started_from(chat)));
        made.runs(301, 1, 301, "nginx", Some(agent_session("chat")));
        made.runs(302, 301, 301, "nginx", None);
        made.session.extend([(301, 300), (302, 300)]);
        made.listens(301, "127.0.0.1", 8080);
        let table = ProcTable::from_procs(made.procs.clone());
        let found = found(&table, &made.listeners, &[], &made.roots, &made);
        assert_eq!(found[0].server.session_id.as_deref(), Some("chat"));
        assert_eq!(found[0].strangers.unknown, unknown, "{chat}");
    }
}

/// Any program can write the mark for itself: that says nothing about the others.
#[test]
fn a_mark_that_a_program_gave_itself_speaks_for_nobody_else() {
    let mut made = Made::new();
    made.runs(300, 1, 300, "sh", Some(Env::default()));
    made.runs(301, 300, 301, "node", Some(started_from("chat")));
    made.runs(302, 300, 301, "helper", None);
    made.session.extend([(301, 300), (302, 300)]);
    made.listens(301, "127.0.0.1", 5173);
    let table = ProcTable::from_procs(made.procs.clone());
    let found = found(&table, &made.listeners, &[], &made.roots, &made);
    assert_eq!(found[0].server.session_id.as_deref(), Some("chat"));
    assert!(found[0].strangers.unknown);
}

#[test]
fn servers_of_one_group_say_that_they_end_together() {
    let mut made = Made::new();
    for (pid, group, env) in [
        (300, 300, started_from("chat")),
        (301, 300, started_from("chat")),
        (302, 302, started_from("chat")),
        (303, 303, started_from("chat")),
        (304, 303, Env::default()),
        // Another user's: root would end it with the others.
        (305, 302, started_from("chat")),
    ] {
        made.runs(pid, 1, group, "node", Some(env));
        made.listens(pid, "127.0.0.1", pid as u16);
    }
    made.others.insert(305);
    // One program on two ports, and on one of them twice.
    made.listens(301, "127.0.0.1", 24678);
    made.listens(300, "::1", 24678);
    let rows: Vec<_> = made
        .servers()
        .into_iter()
        .map(|it| (it.port, it.also_ends, it.ask_first))
        .collect();
    assert_eq!(
        rows,
        [
            (300, vec![301, 24678], false),
            (301, vec![300, 24678], false),
            (302, vec![305], false),
            // A stop would end one that iii didn't start.
            (303, vec![304], true),
            (304, vec![303], true),
            (305, vec![], false),
            (24678, vec![300, 301], false),
            (24678, vec![300, 301], false),
        ]
    );
    // Nothing ends with one that can't be stopped.
    made.terminals.insert(300);
    let server = made.server(301).unwrap();
    assert!(!server.can_stop && server.also_ends.is_empty());
}

#[test]
fn the_widest_address_is_shown() {
    assert_eq!(widest(&["127.0.0.1", "0.0.0.0"]), "0.0.0.0");
    assert_eq!(widest(&["::1", "192.168.1.4"]), "192.168.1.4");
    assert_eq!(widest(&["::1", "127.0.0.1"]), "127.0.0.1");
}

#[test]
fn a_name_is_the_program_or_its_script_and_never_an_argument() {
    let made = Made::new();
    let name_of = |name: &str, argv: &[&str]| {
        let proc = ProcInfo {
            pid: 300,
            ppid: Some(1),
            name: name.to_string(),
            argv: argv.iter().map(|arg| arg.to_string()).collect(),
            cwd: Some("/work/app".to_string()),
        };
        super::name(&proc, &made)
    };
    assert_eq!(name_of("node", &["node", "/work/bin/vite.js"]), "vite");
    assert_eq!(name_of("MainThread", &["node", "server.js"]), "server");
    assert_eq!(
        name_of("postgres", &["postgres", "-D", "/data"]),
        "postgres"
    );
    assert_eq!(
        name_of("python3.12", &["python3.12", "manage.py", "--key=hunter2"]),
        "manage.py"
    );
    // The first argument is code, a flag, or no file.
    for argv in [
        ["node", "-e", "listen('hunter2')"],
        ["node", "--token=hunter2", "server.js"],
        ["node", "hunter2", "server.js"],
    ] {
        assert_eq!(name_of("node", &argv), "node");
    }
    // A title the program wrote itself.
    assert_eq!(
        name_of("next-server (v1", &["next-server (v15.1.0)"]),
        "next-server"
    );
    assert_eq!(name_of("app -p hunter2", &["app -p hunter2"]), "app");
    assert_eq!(name_of("app TOKEN=hunte", &["app"]), "app TOKEN");
    assert_eq!(name_of("(sd)", &["(sd)"]), "unknown program");
    // Linux keeps 15 letters. The path has the rest, unless it's such a title.
    let path = "/opt/bin/harness-integration";
    assert_eq!(
        name_of("harness-integra", &[path, "wait-for"]),
        "harness-integration"
    );
    for title in [
        "app-with-a-long-name hunter2",
        "app-with-a-long\thunter2",
        "app-with-a-long:hunter2",
        "another-program",
    ] {
        assert_eq!(name_of("app-with-a-long", &[title]), "app-with-a-long");
    }
    assert_eq!(name_of(&"x".repeat(90), &["x"]).len(), MAX_NAME_CHARS);
}
