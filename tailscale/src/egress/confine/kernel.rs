//! The kernel's half of a confinement: Landlock, which a program without any rights can take on,
//! and which it, and whatever it starts, keeps for good.

#[cfg(target_os = "linux")]
pub use linux::{Rules, Witness};
#[cfg(not(target_os = "linux"))]
pub use other::{Rules, Witness};

/// What a look at a confinement finds.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub enum Look {
    /// The daemon can look up no name from this machine.
    Holds,
    /// It can, for this reason.
    Gone(String),
    /// It could not be told, for this reason, which may have nothing to do with the confinement.
    Unsure(String),
}

/// Why a confined route's daemon is not started.
const NEEDS: &str = "a confined route needs Linux 6.7 or newer with Landlock switched on";

#[cfg(target_os = "linux")]
mod linux {
    use std::io;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, UdpSocket};
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    use std::path::{Path, PathBuf};
    use std::sync::mpsc::{RecvTimeoutError, Sender, SyncSender, channel, sync_channel};
    use std::time::Duration;

    use tokio::process::Command;

    use super::{Look, NEEDS};

    /// The first version of Landlock that knows TCP ports.
    const TCP_SINCE: libc::c_long = 4;
    /// `LANDLOCK_CREATE_RULESET_VERSION`
    const ASK_VERSION: libc::c_uint = 1;
    /// `LANDLOCK_ACCESS_FS_READ_FILE`
    const READ_FILE: u64 = 1 << 2;
    /// `LANDLOCK_ACCESS_NET_CONNECT_TCP`
    const CONNECT_TCP: u64 = 1 << 1;
    /// `LANDLOCK_RULE_PATH_BENEATH`
    const BENEATH: libc::c_uint = 1;
    /// `LANDLOCK_RULE_NET_PORT`
    const PORT: libc::c_uint = 2;

    /// Where a program finds this machine's name servers. Often a link to what a resolver writes.
    const NAME_SERVERS: &str = "/etc/resolv.conf";
    /// Where those resolvers write it, each in a folder of its own, while the machine runs.
    const WRITTEN: &str = "/run";

    /// How long the witness may take for a look.
    const PATIENCE: Duration = Duration::from_secs(1);

    /// `struct landlock_ruleset_attr`, as far as this uses it.
    #[repr(C)]
    struct Handled {
        files: u64,
        net: u64,
    }

    /// `struct landlock_path_beneath_attr`
    #[repr(C, packed)]
    struct Beneath {
        allowed: u64,
        parent: RawFd,
    }

    /// `struct landlock_net_port_attr`
    #[repr(C)]
    struct Port {
        allowed: u64,
        port: u64,
    }

    /// What a daemon may still do, ready for it to take on.
    pub struct Rules(OwnedFd);

    /// A thread of this process under a daemon's own rules. What the daemon can read depends on every
    /// file's history: a rule goes with a file wherever it is moved, so a backup put back in place of
    /// the list can be read where the list could not. Nobody has to work that out: the thread tries.
    pub struct Witness(Sender<SyncSender<Look>>);

    impl Witness {
        /// Under `rules`, asked whether `list` can be read and whether a name server answers a program
        /// that finds no list.
        fn start(rules: &Rules, list: PathBuf) -> io::Result<Self> {
            let rules = rules.0.try_clone()?;
            let (ask, asked) = channel::<SyncSender<Look>>();
            let (ready, started) = sync_channel(1);
            std::thread::Builder::new()
                .name("egress-confine".to_string())
                .spawn(move || {
                    // SAFETY: two system calls on a descriptor this thread owns. Both change this
                    // thread alone.
                    let done = unsafe { take_on(&rules) };
                    let failed = done.is_err();
                    let _ = ready.send(done);
                    if failed {
                        return;
                    }
                    // Ends when the confinement is dropped.
                    while let Ok(first) = asked.recv() {
                        // Whoever asked meanwhile is answered by this look too, which starts now.
                        let all: Vec<_> = std::iter::once(first).chain(asked.try_iter()).collect();
                        let found = look(&list);
                        for answer in all {
                            let _ = answer.send(found.clone());
                        }
                    }
                })?;
            started.recv().map_err(io::Error::other)??;
            Ok(Self(ask))
        }

        /// How things are now: quick enough to be asked for every request.
        pub fn look(&self) -> Look {
            let (answer, answered) = sync_channel(1);
            // Sending fails, and drops the answer's other end, once the thread is gone.
            let _ = self.0.send(answer);
            match answered.recv_timeout(PATIENCE) {
                Ok(look) => look,
                Err(RecvTimeoutError::Timeout) => {
                    Look::Unsure("the confinement's own thread does not answer".to_string())
                }
                Err(RecvTimeoutError::Disconnected) => {
                    Look::Gone("the confinement's own thread has ended".to_string())
                }
            }
        }

        /// The same, and what no table shows: a firewall that sends the question to a name server
        /// elsewhere. It can wait for an answer, so only a pass asks. What it finds closes the route
        /// for everybody, so being unsure once is not enough.
        pub fn look_closely(&self) -> Look {
            let closely = || match self.look() {
                Look::Holds => redirected(),
                other => other,
            };
            let unsure = |look: &Look| matches!(look, Look::Unsure(_));
            let mut found = closely();
            for _ in 0..2 {
                if unsure(&found) {
                    std::thread::sleep(Duration::from_millis(50));
                    found = closely();
                }
            }
            found
        }
    }

    fn look(list: &Path) -> Look {
        match name_server_on_loopback() {
            Ok(None) => {}
            Ok(Some(address)) => {
                return Look::Gone(format!(
                    "a name server listens on this machine, on {address}"
                ));
            }
            Err(error) => {
                return Look::Unsure(format!(
                    "it cannot be told whether a name server listens on this machine: {error}"
                ));
            }
        }
        match std::fs::File::open(list) {
            Ok(_) => Look::Gone(format!(
                "the route's daemon could read {}, this machine's list of name servers",
                list.display()
            )),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::PermissionDenied | io::ErrorKind::NotFound
                ) =>
            {
                Look::Holds
            }
            Err(error) => Look::Unsure(format!(
                "it cannot be told whether the route's daemon can read {}: {error}",
                list.display()
            )),
        }
    }

    /// Asks a question for `localhost`, without recursion so that it goes no further, where a Go
    /// program that finds no list asks. Only an answer says that a name server is there. A closed port
    /// refuses, and a machine without IPv6, or with a firewall on its own loopback, has other ways to
    /// say that nobody is.
    fn redirected() -> Look {
        const QUESTION: &[u8] = b"\x4c\x6b\0\0\0\x01\0\0\0\0\0\0\x09localhost\0\0\x01\0\x01";
        let addresses: [IpAddr; 2] = [Ipv4Addr::LOCALHOST.into(), Ipv6Addr::LOCALHOST.into()];
        for address in addresses {
            let ask = || {
                let socket = UdpSocket::bind((address, 0))?;
                socket.connect((address, 53))?;
                socket.set_read_timeout(Some(Duration::from_millis(200)))?;
                socket.send(QUESTION)?;
                socket.recv(&mut [0; 512])
            };
            match ask() {
                Ok(_) => {
                    return Look::Gone(format!(
                        "port 53 of {address} leads to a name server on this machine"
                    ));
                }
                Err(error) if short_of_something(&error) => {
                    return Look::Unsure(format!(
                        "it cannot be told whether port 53 of {address} leads to a name server: {error}"
                    ));
                }
                Err(_) => {}
            }
        }
        Look::Holds
    }

    /// Whether a question failed for want of something in this process or machine, or was cut short,
    /// which says nothing about who would have answered it.
    fn short_of_something(error: &io::Error) -> bool {
        let shortages = [
            libc::EMFILE,
            libc::ENFILE,
            libc::ENOBUFS,
            libc::ENOMEM,
            libc::EINTR,
        ];
        error
            .raw_os_error()
            .is_some_and(|code| shortages.contains(&code))
    }

    /// Puts the calling thread under `rules`, for good, and whatever it runs or starts.
    ///
    /// # Safety
    ///
    /// Between fork and exec too: it makes two system calls, reads errno, allocates nothing and
    /// takes no lock.
    unsafe fn take_on(rules: &OwnedFd) -> io::Result<()> {
        // Without rights of its own a program may only take rules on when nothing it starts can
        // gain any.
        // SAFETY: prctl(2) with constants, and landlock_restrict_self(2) on an open descriptor.
        let done = unsafe {
            libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0
                && libc::syscall(libc::SYS_landlock_restrict_self, rules.as_raw_fd(), 0) == 0
        };
        if done {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    impl Rules {
        /// TCP connections to `port` only, on any address, and every file but this machine's list
        /// of name servers, wherever it is now and wherever it is usually written. `own` is the
        /// daemon's folder. With them comes the witness that they hold.
        pub fn new(port: u16, own: &Path) -> Result<(Self, Witness), String> {
            if version() < TCP_SINCE {
                return Err(NEEDS.to_string());
            }
            let made = || {
                let rules = Self::build(port, own)?;
                let witness = Witness::start(&rules, NAME_SERVERS.into())?;
                Ok::<_, io::Error>((rules, witness))
            };
            made().map_err(|error| format!("the route's confinement: {error}"))
        }

        /// Nothing may be read and no TCP connection opened, but for what is added.
        fn empty() -> io::Result<Self> {
            let handled = Handled {
                files: READ_FILE,
                net: CONNECT_TCP,
            };
            // SAFETY: landlock_create_ruleset(2) reads `handled`, which outlives the call, by its
            // size, and answers with a new descriptor or -1.
            let rules = unsafe {
                libc::syscall(
                    libc::SYS_landlock_create_ruleset,
                    &raw const handled,
                    size_of::<Handled>(),
                    0,
                )
            };
            if rules < 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: a descriptor this call has just made, which nothing else owns.
            Ok(Self(unsafe { OwnedFd::from_raw_fd(rules as RawFd) }))
        }

        fn build(port: u16, own: &Path) -> io::Result<Self> {
            let rules = Self::empty()?;
            let port = Port {
                allowed: CONNECT_TCP,
                port: port.into(),
            };
            rules.add(PORT, &port)?;
            let list = std::fs::canonicalize(NAME_SERVERS).ok();
            let hidden: Vec<&Path> = [NAME_SERVERS.as_ref(), WRITTEN.as_ref()]
                .into_iter()
                .chain(list.as_deref())
                .collect();
            rules.allow_but(PathBuf::from("/"), &hidden)?;
            rules.allow(own)?;
            Ok(rules)
        }

        fn add<T>(&self, kind: libc::c_uint, rule: &T) -> io::Result<()> {
            // SAFETY: landlock_add_rule(2) reads `rule`, of the type `kind` names, which outlives
            // the call.
            let done = unsafe {
                libc::syscall(
                    libc::SYS_landlock_add_rule,
                    self.0.as_raw_fd(),
                    kind,
                    std::ptr::from_ref(rule),
                    0,
                )
            };
            if done == 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        }

        /// Lets everything below `path` be read but what is `hidden`. A folder above something hidden
        /// is gone through entry by entry, so what is put right in it later cannot be read either:
        /// a new list in place of a link, for one.
        fn allow_but(&self, path: PathBuf, hidden: &[&Path]) -> io::Result<()> {
            if hidden.iter().any(|hidden| path == *hidden) {
                return Ok(());
            }
            if !hidden.iter().any(|hidden| hidden.starts_with(&path)) {
                return self.allow(&path);
            }
            let itself = |file: &std::fs::Metadata| {
                hidden.iter().any(|hidden| {
                    std::fs::metadata(hidden).is_ok_and(|hidden| {
                        (hidden.dev(), hidden.ino()) == (file.dev(), file.ino())
                    })
                })
            };
            for entry in std::fs::read_dir(&path)? {
                let entry = entry?;
                // Of the entry itself, without following it. One that is gone meanwhile stays unread.
                let Ok(file) = entry.metadata() else {
                    continue;
                };
                // A link gives nothing of its own: what it leads to has its own rule. Another name for
                // something hidden would let it be read under every name, since a rule is the file's.
                if !file.is_symlink() && !itself(&file) {
                    self.allow_but(entry.path(), hidden)?;
                }
            }
            Ok(())
        }

        fn allow(&self, path: &Path) -> io::Result<()> {
            let name = std::ffi::CString::new(path.as_os_str().as_bytes())?;
            // SAFETY: open(2) reads the string, which outlives the call. O_PATH opens nothing for
            // reading and waits for nothing.
            let file = unsafe {
                libc::open(
                    name.as_ptr(),
                    libc::O_PATH | libc::O_CLOEXEC | libc::O_NOFOLLOW,
                )
            };
            if file < 0 {
                // Gone meanwhile, or not this user's to look at: it stays unread.
                return Ok(());
            }
            // SAFETY: a descriptor open(2) has just made, which nothing else owns.
            let file = unsafe { OwnedFd::from_raw_fd(file) };
            let rule = Beneath {
                allowed: READ_FILE,
                parent: file.as_raw_fd(),
            };
            match self.add(BENEATH, &rule) {
                // Not a place in a file system.
                Err(error) if error.raw_os_error() == Some(libc::EBADFD) => Ok(()),
                done => done,
            }
        }

        /// Has the program `command` starts take these on between fork and exec.
        pub fn apply(self, command: &mut Command) {
            // SAFETY: the hook runs in the forked child before exec and does only what `take_on` says.
            unsafe {
                command.pre_exec(move || take_on(&self.0));
            }
        }
    }

    /// The running kernel's version of Landlock; negative where it has none or it is off.
    fn version() -> libc::c_long {
        // SAFETY: with this flag landlock_create_ruleset(2) takes no attributes and only answers.
        unsafe {
            libc::syscall(
                libc::SYS_landlock_create_ruleset,
                std::ptr::null::<Handled>(),
                0,
                ASK_VERSION,
            )
        }
    }

    /// The address on which a name server answers a program that knows of none.
    fn name_server_on_loopback() -> io::Result<Option<&'static str>> {
        if asks_at(
            &std::fs::read_to_string("/proc/self/net/udp")?,
            &["0100007F", "00000000"],
        ) {
            return Ok(Some("127.0.0.1:53"));
        }
        let six = match std::fs::read_to_string("/proc/self/net/udp6") {
            // No IPv6 on this machine.
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            table => table?,
        };
        let addresses = [
            "00000000000000000000000001000000",
            "00000000000000000000000000000000",
            // 127.0.0.1 and any address, as a socket for both kinds has them.
            "0000000000000000FFFF00000100007F",
            "0000000000000000FFFF000000000000",
        ];
        Ok(asks_at(&six, &addresses).then_some("port 53 of [::1] or 127.0.0.1"))
    }

    /// Whether a line of the kernel's `table` of UDP sockets has one of `addresses` at port 53.
    fn asks_at(table: &str, addresses: &[&str]) -> bool {
        table
            .lines()
            .skip(1)
            .filter_map(|line| line.split_whitespace().nth(1)?.split_once(':'))
            .any(|(address, port)| port == "0035" && addresses.contains(&address))
    }

    #[cfg(test)]
    mod tests {
        use std::net::TcpListener;

        use super::*;

        /// Whether this kernel has what the tests are about; says so where it has not.
        fn supported() -> bool {
            let supported = version() >= TCP_SINCE;
            if !supported {
                eprintln!("skipped: {NEEDS}");
            }
            supported
        }

        /// How a shell under the rules for `port` ends with `script`.
        async fn under(port: u16, script: &str) -> bool {
            let mut command = Command::new("bash");
            command.args(["-c", script]);
            Rules::build(port, &std::env::temp_dir())
                .unwrap()
                .apply(&mut command);
            command.status().await.unwrap().success()
        }

        fn dial(listener: &TcpListener) -> String {
            let port = listener.local_addr().unwrap().port();
            format!("exec 3<>/dev/tcp/127.0.0.1/{port}")
        }

        #[tokio::test]
        async fn a_program_and_what_it_starts_connect_to_the_one_port_only() {
            if !supported() {
                return;
            }
            let [allowed, other] = [(); 2].map(|()| TcpListener::bind("127.0.0.1:0").unwrap());
            let port = allowed.local_addr().unwrap().port();
            assert!(under(port, &dial(&allowed)).await);
            assert!(!under(port, &dial(&other)).await);
            assert!(!under(port, &format!("bash -c '{}'", dial(&other))).await);
            // The same, without the rules: the shell can do it.
            let free = Command::new("bash").args(["-c", &dial(&other)]).status();
            assert!(free.await.unwrap().success());
        }

        #[tokio::test]
        async fn a_program_reads_every_file_but_the_list_of_name_servers() {
            if !supported() {
                return;
            }
            assert!(under(1, "exec 3</etc/passwd && exec 3</proc/self/stat").await);
            let list = Path::new(NAME_SERVERS);
            if std::fs::read(list).is_ok() {
                assert!(!under(1, &format!("exec 3<{}", list.display())).await);
            }
        }

        /// A folder that stands in for "/", where the list is a link into `run`, as on many machines.
        struct Machine {
            root: PathBuf,
            list: PathBuf,
            target: PathBuf,
        }

        impl Machine {
            fn new(name: &str) -> Self {
                let root = std::env::temp_dir().join(format!("ts-{name}-{}", std::process::id()));
                let (list, target) = (root.join("etc/list"), root.join("run/resolver/list"));
                for file in [&list, &target, &root.join("usr/other")] {
                    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                }
                std::fs::write(&target, "nameserver 192.0.2.53").unwrap();
                std::fs::write(root.join("usr/other"), "nameserver 192.0.2.53").unwrap();
                std::os::unix::fs::symlink(&target, &list).unwrap();
                Self { root, list, target }
            }

            /// A witness under rules made for it as it is now.
            fn witness(&self) -> Witness {
                let rules = Rules::empty().unwrap();
                let hidden = [self.list.as_path(), &self.root.join("run")];
                rules.allow_but(self.root.clone(), &hidden).unwrap();
                rules.allow(Path::new("/proc")).unwrap();
                Witness::start(&rules, self.list.clone()).unwrap()
            }

            fn put(&self, file: &str) {
                let next = self.root.join("etc/next");
                std::fs::write(&next, file).unwrap();
                std::fs::rename(next, &self.list).unwrap();
            }
        }

        impl Drop for Machine {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.root);
            }
        }

        /// Whether the machine the tests run on has a name server the witness would find anyway.
        fn alone() -> bool {
            let alone = matches!(name_server_on_loopback(), Ok(None));
            if !alone {
                eprintln!("skipped: a name server listens on this machine");
            }
            alone
        }

        #[test]
        fn a_list_written_anew_or_gone_for_a_moment_changes_nothing() {
            if !supported() || !alone() {
                return;
            }
            let machine = Machine::new("anew");
            let witness = machine.witness();
            assert_eq!(witness.look(), Look::Holds);
            // The same content, in a new file and in the old one; another; a file in place of the link.
            let text = std::fs::read_to_string(&machine.target).unwrap();
            let next = machine.target.with_extension("next");
            std::fs::write(&next, &text).unwrap();
            std::fs::rename(next, &machine.target).unwrap();
            assert_eq!(witness.look(), Look::Holds);
            std::fs::write(&machine.target, &text).unwrap();
            assert_eq!(witness.look(), Look::Holds);
            std::fs::remove_file(&machine.target).unwrap();
            assert_eq!(witness.look(), Look::Holds);
            machine.put("nameserver 192.0.2.54");
            assert_eq!(witness.look(), Look::Holds);
        }

        #[test]
        fn a_list_the_daemon_could_read_is_found() {
            if !supported() || !alone() {
                return;
            }
            let gone = |witness: &Witness| matches!(witness.look(), Look::Gone(_));
            // A file from before the rules, moved into its place: its own rule goes with it.
            let machine = Machine::new("backup");
            let backup = machine.root.join("etc/list.backup");
            std::fs::write(&backup, "nameserver 192.0.2.53").unwrap();
            let witness = machine.witness();
            assert_eq!(witness.look(), Look::Holds);
            std::fs::rename(&backup, &machine.list).unwrap();
            assert!(gone(&witness));
            // Rules made after that hide it again, also under a second name.
            assert_eq!(machine.witness().look(), Look::Holds);
            std::fs::hard_link(&machine.list, machine.root.join("etc/list.same")).unwrap();
            assert_eq!(machine.witness().look(), Look::Holds);
            // A link to somewhere else.
            let machine = Machine::new("link");
            let witness = machine.witness();
            std::fs::remove_file(&machine.list).unwrap();
            std::os::unix::fs::symlink(machine.root.join("usr/other"), &machine.list).unwrap();
            assert!(gone(&witness));
        }

        #[test]
        fn a_witness_that_is_gone_or_asked_by_many_answers_for_itself() {
            if !supported() || !alone() {
                return;
            }
            let machine = Machine::new("many");
            let witness = machine.witness();
            std::thread::scope(|scope| {
                for _ in 0..64 {
                    scope.spawn(|| assert_eq!(witness.look(), Look::Holds));
                }
            });
            // Its rules are its own: this thread, and one started since, read on.
            std::fs::read(&machine.target).unwrap();
            let target = machine.target.clone();
            let other = std::thread::spawn(move || std::fs::read(target).is_ok());
            assert!(other.join().unwrap());
            let (ask, asked) = channel();
            drop(asked);
            assert!(matches!(Witness(ask).look(), Look::Gone(_)));
        }

        #[test]
        fn only_a_shortage_leaves_the_question_open() {
            let code = |code| short_of_something(&io::Error::from_raw_os_error(code));
            assert!(code(libc::EMFILE) && code(libc::ENOBUFS));
            // A closed port, no IPv6 at all or none on loopback, a firewall that rejects or drops.
            for nobody in [
                libc::ECONNREFUSED,
                libc::EAFNOSUPPORT,
                libc::EADDRNOTAVAIL,
                libc::EPERM,
                libc::EACCES,
                libc::EAGAIN,
            ] {
                assert!(!code(nobody), "{nobody}");
            }
        }

        #[test]
        fn a_name_server_is_seen_at_port_53_of_this_machine_only() {
            let table = |local: &str| {
                format!(
                    "  sl  local_address rem_address   st\n  12: {local} 00000000:0000 07 0 0\n"
                )
            };
            let here = ["0100007F", "00000000"];
            assert!(asks_at(&table("0100007F:0035"), &here));
            assert!(asks_at(&table("00000000:0035"), &here));
            assert!(!asks_at(&table("3500007F:0035"), &here));
            assert!(!asks_at(&table("0100007F:0036"), &here));
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod other {
    use std::path::Path;

    use tokio::process::Command;

    /// There are none off Linux.
    pub enum Rules {}
    pub enum Witness {}

    impl Rules {
        pub fn new(_port: u16, _own: &Path) -> Result<(Self, Witness), String> {
            Err(super::NEEDS.to_string())
        }

        pub fn apply(self, _command: &mut Command) {
            match self {}
        }
    }

    impl Witness {
        pub fn look(&self) -> super::Look {
            match *self {}
        }

        pub fn look_closely(&self) -> super::Look {
            match *self {}
        }
    }
}
