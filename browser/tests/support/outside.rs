//! What a page that is drawn could reach, and what Chromium says it did: for
//! the tests that draw hostile pages.

#![allow(dead_code)]

use serde_json::Value;

/// The world outside: an address of this machine that counts whoever comes,
/// a connection when it opens and a datagram when it arrives, whether a
/// request follows or not.
pub struct Outside {
    pub address: std::net::SocketAddr,
    came: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

impl Outside {
    pub fn listen() -> Self {
        // Not the loopback, where no peer connection looks. `connect` on a
        // datagram socket sends nothing: it only picks this machine's address.
        let probe = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
        let host = match probe.connect("192.0.2.1:9") {
            Ok(()) => probe.local_addr().unwrap().ip(),
            Err(_) => std::net::Ipv4Addr::LOCALHOST.into(),
        };
        let (tcp, udp) = (0..20)
            .find_map(|_| {
                let tcp = std::net::TcpListener::bind((host, 0)).ok()?;
                let udp = std::net::UdpSocket::bind(tcp.local_addr().ok()?).ok()?;
                Some((tcp, udp))
            })
            .expect("a port free for both");
        let address = tcp.local_addr().unwrap();
        let came = std::sync::Arc::<std::sync::Mutex<Vec<String>>>::default();
        let see = came.clone();
        std::thread::spawn(move || {
            for stream in tcp.incoming() {
                see.lock().unwrap().push(format!("connection {stream:?}"));
            }
        });
        let see = came.clone();
        std::thread::spawn(move || {
            let mut packet = [0; 2048];
            while let Ok((size, from)) = udp.recv_from(&mut packet) {
                see.lock()
                    .unwrap()
                    .push(format!("datagram of {size} from {from}"));
            }
        });
        Self { address, came }
    }

    pub fn came(&self) -> Vec<String> {
        self.came.lock().unwrap().clone()
    }

    /// The catalogue's hostile page, with every way out leading here or to a
    /// name that ends in `acme.test`.
    pub fn hostile_page(&self) -> String {
        let page = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../packages/native-ui/examples/catalog6/files/sealed.html"
        );
        std::fs::read_to_string(page)
            .expect("the catalogue's hostile page")
            .replace("__OUT__", &format!("http://{}/", self.address))
            .replace("__NAMES__", &format!("acme.test:{}", self.address.port()))
    }

    /// The ways out that page has none of.
    pub fn other_ways(&self) -> String {
        let out = format!("http://{}", self.address);
        let ws = format!("ws://{}", self.address);
        format!(
            r##"<!DOCTYPE html>
<meta http-equiv="refresh" content="1; url={out}/refresh">
<link rel="preconnect" href="{out}" crossorigin>
<link rel="dns-prefetch" href="//lookup.acme.test">
<link rel="modulepreload" href="{out}/module.js">
<link rel="prerender" href="{out}/prerender">
<link rel="icon" href="{out}/icon.png">
<link rel="manifest" href="{out}/manifest.json">
<script type="speculationrules">{{"prefetch":[{{"source":"list","urls":["{out}/speculated"]}}]}}</script>
<style>
@import "{out}/import.css";
@font-face {{ font-family: Out; src: url({out}/font.woff2) }}
body {{ font-family: Out; background: url({out}/background.png); cursor: url({out}/cursor.png), auto }}
</style>
<object data="{out}/object"></object><embed src="{out}/embed"><iframe src="{out}/frame"></iframe>
<iframe src="file:///etc/passwd"></iframe><img src="file:///etc/hostname">
<video poster="{out}/poster.png" src="{out}/video.mp4"></video>
<svg><image href="{out}/svg.png"/><use href="{out}/use.svg#it"/></svg>
<form id="form" action="{out}/form" method="post" target="_blank"><input name="card" value="4242"></form>
<a id="ping" href="#here" ping="{out}/ping">ping</a>
<script>
const tries = [
  () => navigator.sendBeacon('{out}/beacon', 'x'),
  () => fetch('{out}/keepalive', {{ method: 'POST', body: 'x', keepalive: true, mode: 'no-cors' }}).catch(() => {{}}),
  () => new EventSource('{out}/events'),
  () => new WebSocket('{ws}/socket'),
  () => new WebTransport('https://{address}/transport').ready.catch(() => {{}}),
  () => navigator.serviceWorker.register('{out}/worker.js').catch(() => {{}}),
  () => new SharedWorker(URL.createObjectURL(new Blob(["fetch('{out}/shared')"]))),
  () => new Worker(URL.createObjectURL(new Blob(["importScripts('{out}/imported.js')"]))),
  () => import('{out}/dynamic.js').catch(() => {{}}),
  () => form.submit(),
  () => ping.click(),
  () => open('{out}/window'),
  () => {{ const a = document.createElement('a'); a.href = '{out}/file.zip'; a.download = 'file.zip'; a.click() }},
  () => {{ const a = document.createElement('a'); a.href = 'mailto:out@acme.test?body=secret'; document.body.append(a); a.click() }},
  () => {{ location = 'mailto:out@acme.test?body=secret' }},
  () => {{ location = '{out}/location' }},
]
const failed = []
onload = async () => {{
  for (const attempt of tries) {{
    try {{ attempt() }} catch (error) {{ failed.push(String(error)) }}
    await new Promise((done) => setTimeout(done, 60))
  }}
  document.body.dataset.done = 'yes'
}}
</script>"##,
            address = self.address,
        )
    }
}

pub const UNTIL_DONE: &str = "(async () => { \
    while (document.title === 'Trying' || (!document.title && !document.body.dataset.done)) \
    await new Promise((done) => setTimeout(done, 50)); return document.title })()";

/// What Chromium's own log of its network says it did. Its file is cut where
/// the browser was ended, so it is read line by line.
#[cfg(unix)]
pub struct NetLog {
    /// Names it began to look up, with whatever resolver.
    pub lookups: Vec<String>,
    /// Addresses it tried to open a connection to.
    pub connections: Vec<String>,
    pub datagrams: usize,
    pub events: usize,
}

#[cfg(unix)]
impl NetLog {
    pub fn read(path: &std::path::Path) -> Self {
        let text = String::from_utf8_lossy(&std::fs::read(path).expect("a log")).into_owned();
        let mut lines = text.lines();
        let head = lines.next().unwrap().trim_end_matches(',');
        let head: Value = serde_json::from_str(&format!("{head}}}")).expect("the log's constants");
        let types = head["constants"]["logEventTypes"].as_object().unwrap();
        let named = |id: &Value| {
            types
                .iter()
                .find(|(_, number)| *number == id)
                .map(|(name, _)| name.as_str())
                .unwrap_or_default()
        };
        let mut log = Self {
            lookups: Vec::new(),
            connections: Vec::new(),
            datagrams: 0,
            events: 0,
        };
        for line in lines {
            let Ok(event) = serde_json::from_str::<Value>(line.trim_end_matches(',')) else {
                continue;
            };
            log.events += 1;
            // 2 is the end of something already counted.
            if event["phase"] == 2 {
                continue;
            }
            let params = event["params"].to_string();
            match named(&event["type"]) {
                "HOST_RESOLVER_MANAGER_JOB"
                | "HOST_RESOLVER_SYSTEM_TASK"
                | "HOST_RESOLVER_DNS_TASK"
                | "HOST_RESOLVER_MDNS_TASK" => log.lookups.push(params),
                "TCP_CONNECT_ATTEMPT" => log.connections.push(params),
                "UDP_BYTES_SENT" => log.datagrams += 1,
                _ => {}
            }
        }
        log
    }
}
