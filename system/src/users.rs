//! Who uses the most memory or CPU now, for `system::on-trouble`: chats, iii
//! workers, and what is neither, so that a build outside iii is not blamed
//! on a worker.
//!
//! - A process is a chat's when its environment names one: the agents iii
//!   starts, and all they start, have `III_SESSION_ID`. Linux only, and only
//!   processes of this worker's own user can be read.
//! - Else it belongs to the nearest iii worker above it, as in
//!   `system::on-workers`.
//! - Else it is reported by its name, processes of one name together.
//!
//! It says what uses the most, not what the cause is.

use std::collections::HashMap;

use crate::model::{TroubleKind, User, UserKind};
use crate::procs::Table;
use crate::roster::Member;

/// How many are named.
const TOP: usize = 3;
/// Less than this is no part of a shortage.
const LEAST_CPU: f64 = 25.0;
const LEAST_MEM: u64 = 256_000_000;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Owner {
    Chat(String),
    /// Its name, and whether it is the engine. Workers of one name, in two
    /// namespaces, count together.
    Worker(String, bool),
    Process(String),
}

/// What every owner in the latest scan uses. `chats`: the chat a process
/// names, by pid; `name`: a process's name, by its index in the scan.
pub fn users(
    table: &Table,
    members: &[Member],
    chats: &HashMap<u32, String>,
    mut name: impl FnMut(usize) -> String,
) -> Vec<User> {
    let index: HashMap<u32, usize> = table
        .procs
        .iter()
        .enumerate()
        .map(|(i, p)| (p.pid, i))
        .collect();
    let mut workers: HashMap<u32, (Vec<&str>, bool)> = HashMap::new();
    for m in members {
        let Some(&i) = index.get(&m.pid) else {
            continue;
        };
        if m.since_ms > 0 && table.procs[i].start_ms > m.since_ms + 2_000 {
            continue;
        }
        let (names, engine) = workers.entry(m.pid).or_default();
        if !names.contains(&m.name.as_str()) {
            names.push(&m.name);
        }
        *engine |= m.engine;
    }
    let worker_above = |mut i: usize| {
        // A pid reused during the scan could close a circle.
        for _ in 0..table.procs.len() {
            let p = &table.procs[i];
            if workers.contains_key(&p.pid) {
                return Some(p.pid);
            }
            i = *index.get(&p.ppid)?;
        }
        None
    };

    let mut found: HashMap<Owner, User> = HashMap::new();
    for (i, p) in table.procs.iter().enumerate() {
        if p.rss == 0 {
            continue; // The kernel's own.
        }
        let worker = worker_above(i);
        // A worker started from a chat's shell has that chat's id, and so has
        // all it starts: that is the worker's, not the chat's.
        let chat = chats
            .get(&p.pid)
            .filter(|chat| worker.and_then(|w| chats.get(&w)) != Some(*chat));
        let owner = match (chat, worker) {
            (Some(chat), _) => Owner::Chat(chat.clone()),
            (None, Some(pid)) => {
                let (names, engine) = &workers[&pid];
                Owner::Worker(names.join(", "), *engine)
            }
            (None, None) => Owner::Process(name(i)),
        };
        let user = found.entry(owner).or_insert_with_key(|owner| {
            let (kind, name, session_id) = match owner {
                Owner::Chat(id) => (UserKind::Chat, String::new(), Some(id.clone())),
                Owner::Worker(name, engine) => {
                    let kind = if *engine {
                        UserKind::Engine
                    } else {
                        UserKind::Worker
                    };
                    (kind, name.clone(), None)
                }
                Owner::Process(name) => (UserKind::Process, name.clone(), None),
            };
            User {
                kind,
                name,
                session_id,
                processes: 0,
                cpu: 0.0,
                mem: 0,
            }
        });
        user.processes += 1;
        user.cpu += f64::from(table.share(i));
        user.mem = user.mem.saturating_add(p.rss);
    }
    found.into_values().collect()
}

/// The few of `users` that use the most of what `kind` is short of, the
/// largest first. Nobody for a disk: who filled it cannot be seen.
pub fn heaviest(users: &[User], kind: TroubleKind) -> Vec<User> {
    let mut list: Vec<User> = users
        .iter()
        .filter(|u| match kind {
            TroubleKind::Memory => u.mem >= LEAST_MEM,
            TroubleKind::Cpu => u.cpu >= LEAST_CPU,
            TroubleKind::Disk => false,
        })
        .cloned()
        .collect();
    list.sort_by(|a, b| {
        let by_use = match kind {
            TroubleKind::Cpu => b.cpu.total_cmp(&a.cpu),
            _ => b.mem.cmp(&a.mem),
        };
        by_use.then_with(|| (&a.name, &a.session_id).cmp(&(&b.name, &b.session_id)))
    });
    list.truncate(TOP);
    for user in &mut list {
        user.cpu = (user.cpu * 10.0).round() / 10.0;
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::procs::{Name, Proc};
    use std::time::{Duration, Instant};

    const GB: u64 = 1_000_000_000;

    /// `(pid, parent, share of CPU, memory, name)`.
    fn table(rows: &[(u32, u32, u64, u64, &str)]) -> Table {
        let scan = |ran: bool| {
            rows.iter()
                .map(|&(pid, ppid, cpu, rss, name)| Proc {
                    pid,
                    ppid,
                    start_ms: 1_000,
                    cpu_ns: if ran { cpu * 10_000_000 } else { 0 },
                    rss,
                    name: Name::new(name.as_bytes()),
                })
                .collect()
        };
        let mut t = Table::default();
        t.procs = scan(false);
        let start = Instant::now();
        t.measure(start);
        t.procs = scan(true);
        t.measure(start + Duration::from_secs(1));
        t
    }

    fn member(name: &str, pid: u32, engine: bool) -> Member {
        Member {
            name: name.into(),
            pid,
            engine,
            since_ms: 5_000,
        }
    }

    fn list(
        t: &Table,
        members: &[Member],
        chats: &[(u32, &str)],
        kind: TroubleKind,
    ) -> Vec<(UserKind, String, u32)> {
        let chats = chats.iter().map(|(p, c)| (*p, c.to_string())).collect();
        let users = users(t, members, &chats, |i| t.procs[i].name.to_text());
        heaviest(&users, kind)
            .into_iter()
            .map(|u| (u.kind, u.session_id.unwrap_or(u.name), u.processes))
            .collect()
    }

    #[test]
    fn a_chat_s_processes_are_the_chat_s_and_not_its_worker_s() {
        let t = table(&[
            (1, 0, 0, GB, "init"),
            (10, 1, 10, GB, "acp-client"),
            (11, 10, 100, 2 * GB, "agent"),
            (12, 11, 300, 3 * GB, "node"),
            (13, 10, 50, 2 * GB, "agent"),
        ]);
        let members = [member("acp-client", 10, false)];
        let chats = [(11, "s_a"), (12, "s_a"), (13, "s_b")];
        assert_eq!(
            list(&t, &members, &chats, TroubleKind::Memory),
            [
                (UserKind::Chat, "s_a".into(), 2),
                (UserKind::Chat, "s_b".into(), 1),
                (UserKind::Worker, "acp-client".into(), 1),
            ]
        );
        assert_eq!(
            list(&t, &members, &chats, TroubleKind::Cpu),
            [
                (UserKind::Chat, "s_a".into(), 2),
                (UserKind::Chat, "s_b".into(), 1),
            ]
        );
    }

    #[test]
    fn a_worker_started_from_a_chat_s_shell_is_a_worker() {
        let t = table(&[(20, 1, 0, GB, "database"), (21, 20, 0, GB, "helper")]);
        assert_eq!(
            list(
                &t,
                &[member("database", 20, false)],
                &[(20, "s_a"), (21, "s_a")],
                TroubleKind::Memory
            ),
            [(UserKind::Worker, "database".into(), 2)]
        );
    }

    #[test]
    fn what_is_not_iii_s_is_named_by_its_program() {
        let t = table(&[
            (30, 1, 100, 2 * GB, "rustc"),
            (31, 1, 100, 2 * GB, "rustc"),
            (32, 1, 90, GB, "engine"),
            (33, 1, 5, 1_000, "sshd"),
            (34, 2, 900, 0, "kworker"),
        ]);
        assert_eq!(
            list(&t, &[member("engine", 32, true)], &[], TroubleKind::Cpu),
            [
                (UserKind::Process, "rustc".into(), 2),
                (UserKind::Engine, "engine".into(), 1),
            ]
        );
        assert!(list(&t, &[], &[], TroubleKind::Disk).is_empty());
    }

    #[test]
    fn workers_of_one_name_count_together() {
        let t = table(&[(50, 1, 0, GB, "db"), (51, 1, 0, GB, "db")]);
        let members = [member("database", 50, false), member("database", 51, false)];
        assert_eq!(
            list(&t, &members, &[], TroubleKind::Memory),
            [(UserKind::Worker, "database".into(), 2)]
        );
    }

    #[test]
    fn a_circle_of_parents_ends() {
        let t = table(&[(40, 41, 0, GB, "a"), (41, 40, 0, GB, "b")]);
        assert_eq!(list(&t, &[], &[], TroubleKind::Memory).len(), 2);
    }
}
