//! Simulators from a made-up Expo, which answers over GraphQL as T3 Code reads
//! the real one, and runs what stands beside each simulator, too. Nobody here
//! reaches the real one.

mod support;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use devices::allowed::{Allowed, What};
use devices::commands::Do;
use devices::config::WorkerConfig;
use devices::expo::ledger::now_ms;
use devices::expo::{Expo, Near, Pace};
use devices::leases::{Leases, Owner, Stage, Who};
use devices::places::Places;
use devices::secrets::{Read, Secret};
use devices::service::{Devices, Pay};
use devices::source::{Failure, Progress, Token};
use devices::sums::Whose;
use serde_json::{Value, json};
use support::{Asked, StandIn};
use url::Url;

const TOKEN: &str = "expo-access-secret";
const SCREEN_TOKEN: &str = "preview-secret";
const IPHONE: &str = "iPhone (Expo Simulator)";
const ANDROID: &str = "Android (Expo Simulator)";
const PROJECT: &str = "d763fcb8-d37c-41ea-a773-b54a0ab4a454";
const LOOK: &str = "3b9d2a8c-3b4e-4f7a-9c2d-8e5b1a7f3c90";

struct Session {
    id: String,
    name: String,
    status: &'static str,
}

#[derive(Default)]
struct Pretend {
    url: String,
    sessions: Vec<Session>,
    /// What a create does.
    create: Create,
    stop_fails: bool,
    /// It doesn't list what it has.
    hides: bool,
    /// It has no address for the screen.
    no_screen: bool,
    refuses_token: bool,
    /// What stands beside the simulators doesn't answer.
    screen_down: bool,
}

impl Pretend {
    fn session(&mut self, id: &Value) -> &mut Session {
        let id = id.as_str().unwrap();
        self.sessions.iter_mut().find(|s| s.id == id).unwrap()
    }
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Create {
    #[default]
    Works,
    /// It makes one, and the answer never gets here.
    AnswerLost,
    /// Nothing is made, and nobody says so.
    Lost,
    Refused,
}

type Shared = Arc<Mutex<Pretend>>;

fn graphql(now: &mut Pretend, asked: &Asked) -> (u16, String) {
    if now.refuses_token
        || !asked
            .headers
            .contains(&format!("authorization: bearer {TOKEN}"))
    {
        return (401, format!("no such token {TOKEN}"));
    }
    let query = asked.body["query"].as_str().unwrap();
    let variables = &asked.body["variables"];
    let data = if query.contains("IiiExpoViewer") {
        let project = json!({ "node": { "id": PROJECT, "fullName": "@me/app" } });
        json!({ "meActor": { "__typename": "User", "username": "me", "accounts": [
            { "name": "me", "appsPaginated": { "edges": [project] } }
        ] } })
    } else if query.contains("IiiCreateSimulatorSession") {
        if now.create == Create::Refused {
            let error = json!({ "message": format!("You need a paid plan, {TOKEN}"),
                "extensions": { "errorType": "USER" } });
            return (200, json!({ "errors": [error], "data": null }).to_string());
        }
        if now.create != Create::Lost {
            let id = format!("session-{}", now.sessions.len());
            let name = variables["input"]["name"].as_str().unwrap().to_string();
            let status = "IN_PROGRESS";
            now.sessions.push(Session { id, name, status });
        }
        if now.create != Create::Works {
            return (502, "Bad Gateway".into());
        }
        let id = &now.sessions.last().unwrap().id;
        json!({ "deviceRunSession": { "createDeviceRunSession": { "id": id } } })
    } else if query.contains("IiiSimulatorSession") {
        let screen = json!({
            "__typename": "AgentDeviceRunSessionRemoteConfig",
            "webPreviewToken": SCREEN_TOKEN,
            "previewApiUrl": format!("{}?token={SCREEN_TOKEN}", now.url)
        });
        let config = if now.no_screen {
            json!({ "__typename": "Other" })
        } else {
            screen
        };
        let session = now.session(&variables["id"]);
        json!({ "deviceRunSessions": { "byId": {
            "id": session.id, "status": session.status, "remoteConfig": config
        } } })
    } else if query.contains("IiiActiveSimulatorSessions") {
        if variables["appId"] != PROJECT {
            let error = json!({ "message": "no such app", "extensions": { "errorType": "USER" } });
            return (200, json!({ "errors": [error], "data": null }).to_string());
        }
        let runs = now
            .sessions
            .iter()
            .filter(|s| s.status != "STOPPED" && !now.hides);
        let edges = runs.map(|s| json!({ "node": { "id": s.id, "name": s.name } }));
        let edges: Vec<Value> = edges.collect();
        json!({ "app": { "byId": { "deviceRunSessionsPaginated": { "edges": edges } } } })
    } else if query.contains("IiiStopSimulatorSession") {
        if now.stop_fails {
            return (502, "Bad Gateway".into());
        }
        let session = now.session(&variables["id"]);
        session.status = "STOPPED";
        let stopped = json!({ "id": session.id, "status": "STOPPED" });
        json!({ "deviceRunSession": { "ensureDeviceRunSessionStopped": stopped } })
    } else {
        panic!("nobody asks for {query}");
    };
    (200, json!({ "data": data }).to_string())
}

fn answer(pretend: &Shared, asked: &Asked) -> (u16, String) {
    let mut now = pretend.lock().unwrap();
    if asked.line == "POST /graphql" {
        return graphql(&mut now, asked);
    }
    if now.screen_down {
        return (502, "Bad Gateway".into());
    }
    let bearer = format!("authorization: bearer {SCREEN_TOKEN}");
    assert!(asked.headers.contains(&bearer), "{}", asked.line);
    let settings = json!({
        "transport": "webrtc", "iceTransportPolicy": "relay",
        "iceServers": [{ "urls": ["turn:turn.test:3478"], "username": "u", "credential": "c" }]
    });
    let body = match asked.line.as_str() {
        "GET /api" => {
            json!({ "device": "UDID-1", "execToken": SCREEN_TOKEN, "streamSettings": settings })
        }
        "GET /vendor/serve-emu/api" => json!({ "serial": "emulator-5554", "stream": settings }),
        "POST /helper/UDID-1/webrtc/offer"
        | "POST /vendor/serve-emu/webrtc/offer?device=emulator-5554" => {
            assert_eq!(asked.body["sessionId"], LOOK);
            json!({ "type": "answer", "sdp": "v=0 answer" })
        }
        "POST /helper/UDID-1/webrtc/close" => return (204, String::new()),
        "POST /vendor/serve-emu/api/apps/launch" => json!({ "ok": true }),
        "WS /exec-ws" => match asked.body["action"].as_str() {
            None => json!({ "ready": true }),
            Some("app.launch") => json!({ "id": 1, "stdout": "", "stderr": "", "exitCode": 0 }),
            Some(_) => json!({ "id": 1, "stderr": "/Users/expo/x", "exitCode": 1 }),
        },
        other => panic!("nobody asks for {other}"),
    };
    (200, body.to_string())
}

struct Server {
    pretend: Shared,
    devices: Arc<Devices>,
    stand_in: StandIn,
    folder: PathBuf,
}

impl Server {
    async fn new(name: &str) -> Self {
        let pretend = Shared::default();
        let shared = pretend.clone();
        let stand_in = StandIn::new(move |asked| answer(&shared, asked)).await;
        pretend.lock().unwrap().url = stand_in.url.clone();
        let folder = format!("devices-expo-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(folder);
        Self {
            devices: started(&stand_in, &folder, config()),
            pretend,
            stand_in,
            folder,
        }
    }

    /// The worker starts again, and looks after what it had.
    async fn restarted(&self) -> Arc<Devices> {
        let devices = started(&self.stand_in, &self.folder, config());
        devices.look_after().await;
        devices
    }

    fn set(&self, change: impl FnOnce(&mut Pretend)) {
        change(&mut self.pretend.lock().unwrap());
    }

    async fn open(&self, model: &str) -> Result<String, String> {
        let open = self
            .devices
            .open_paying(Some("expo"), model, None, Pay::Yes);
        open.await
    }

    async fn there(&self, model: &str) -> String {
        let id = self.open(model).await.unwrap();
        until("the device", || is_there(&self.devices, &id)).await;
        id
    }

    async fn close(&self, id: &str) -> Result<bool, String> {
        self.devices
            .leases
            .close_any(id, IPHONE, "a person", None)
            .await
    }

    /// How often Expo was asked for this operation.
    fn times(&self, operation: &str) -> usize {
        let named = |asked: &&Asked| {
            let query = asked.body["query"].as_str();
            query.is_some_and(|query| query.contains(operation))
        };
        self.stand_in.asked().iter().filter(named).count()
    }

    fn created(&self) -> usize {
        self.times("IiiCreateSimulatorSession")
    }

    fn status(&self, at: usize) -> &'static str {
        self.pretend.lock().unwrap().sessions[at].status
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn config() -> WorkerConfig {
    let expo = json!({
        "id": "expo", "name": "Cloud", "token": "secret://EXPO", "project": PROJECT,
        "max_devices": 1
    });
    WorkerConfig::from_json(&json!({ "expo": [expo] })).unwrap()
}

fn near(stand_in: &StandIn, folder: &std::path::Path) -> Near {
    let address = Url::parse(&format!("{}/graphql", stand_in.url)).unwrap();
    let quick = Duration::from_millis(10);
    let pace = Pace {
        starting: quick,
        stopping: quick,
    };
    Near::at(folder, address, pace)
}

fn started(stand_in: &StandIn, folder: &std::path::Path, config: WorkerConfig) -> Arc<Devices> {
    let token: Read = Arc::new(|_| {
        Box::pin(async {
            Ok(Secret {
                token: Token::new(TOKEN.into()),
                stored: None,
            })
        })
    });
    Devices::with(
        config.into_shared(),
        Leases::new(folder.join("leases.json"), Box::new(|_| {})),
        token,
        Places::new(folder.join("places.json")),
        near(stand_in, folder),
    )
}

fn is_there(devices: &Devices, id: &str) -> bool {
    devices.leases.held().iter().any(|(held, _)| held == id)
}

async fn until(what: &str, good: impl Fn() -> bool) {
    for _ in 0..500 {
        if good() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("waited in vain for {what}");
}

/// Why the one that was asked for didn't come.
async fn why(devices: &Devices) -> String {
    let failed = || {
        let mut stages = devices.leases.coming().into_iter().map(|(_, c)| c.stage);
        stages.find_map(|stage| match stage {
            Stage::Failed(why) => Some(why),
            _ => None,
        })
    };
    until("the reason", || failed().is_some()).await;
    failed().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_but_a_persons_word_for_a_named_source_starts_one() {
    let server = Server::new("pay").await;
    let devices = &server.devices;
    let owner = || {
        Some(Owner {
            id: "1".into(),
            name: None,
        })
    };

    devices.settle_in().await;
    devices.look_after().await;
    let models = devices.models(None, false).await.remove(0).1.unwrap();
    assert_eq!(models.len(), 2);
    let viewer = devices.sources.account("expo").await.unwrap();
    assert_eq!(
        (viewer.name.as_str(), viewer.accounts[0].projects.len()),
        ("me", 1)
    );

    let unnamed = devices.open_paying(None, IPHONE, None, Pay::Yes).await;
    assert!(unnamed.unwrap_err().contains("no source has such a model"));
    let unsaid = devices.open(Some("expo"), IPHONE, None).await.unwrap_err();
    assert!(unsaid.contains("costs money"), "{unsaid}");
    for (owner, pay) in [
        (owner(), Pay::Agent),
        (None, Pay::Agent),
        (None, Pay::Chat),
        (owner(), Pay::Yes),
    ] {
        let refused = devices.open_paying(Some("expo"), IPHONE, owner, pay).await;
        assert!(refused.unwrap_err().contains("ask the person to open it"));
    }
    server.restarted().await;
    assert_eq!(server.created(), 0);

    server.there(IPHONE).await;
    assert_eq!(server.created(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_starts_one_that_was_allowed_or_that_its_chat_may_still_spend() {
    let server = Server::new("spend").await;
    let chat = || {
        Some(Owner {
            id: "1".into(),
            name: Some("Login".into()),
        })
    };
    let paid = server.devices.sources.paid("expo").unwrap();
    assert_eq!(
        paid.cost(),
        "about $0.10 per minute, at most $3.00 (30 minutes), charged to the Expo account behind \
         “Cloud” (project d763fcb8-d37c-41ea-a773-b54a0ab4a454). This has to be answered in \
         iii's console: a yes in the iii app starts nothing"
    );
    let open = |devices: Arc<Devices>, pay| async move {
        devices.open_paying(Some("expo"), IPHONE, chat(), pay).await
    };
    let refused = open(server.devices.clone(), Pay::Chat).await.unwrap_err();
    assert!(refused.contains("devices::open-paid"), "{refused}");
    // A yes to one is for that one, and what is in its way is told before.
    let agreed = |paid: devices::config::ExpoConfig, minutes, yes: Result<String, String>| {
        let devices = server.devices.clone();
        async move {
            let yes = async { yes };
            devices
                .open_agreed(&paid, IPHONE, chat().unwrap(), minutes, yes)
                .await
        }
    };
    let said_no = agreed(paid.clone(), None, Err("no yes".into())).await;
    assert_eq!(said_no, Err("no yes".into()));
    let mut dearer = paid.clone();
    dearer.max_minutes = 20;
    let changed = agreed(dearer, None, Ok("browser:0a1b2c3d".into())).await;
    assert!(changed.unwrap_err().contains("changed"));
    assert_eq!(server.created(), 0);
    let yes = || Ok("browser:0a1b2c3d".to_string());
    let (id, by) = agreed(paid.clone(), None, yes()).await.unwrap();
    assert_eq!(by, "browser:0a1b2c3d");
    until("the first", || is_there(&server.devices, &id)).await;
    let full = agreed(paid.clone(), None, Ok("never asked".into())).await;
    assert!(full.unwrap_err().contains("as many as it may"));
    let closed = async |devices: &Devices, id: &str| {
        let leases = &devices.leases;
        leases.close_any(id, IPHONE, "Login", None).await.unwrap()
    };
    assert!(closed(&server.devices, &id).await);
    assert!(open(server.devices.clone(), Pay::Chat).await.is_err());

    // For a sum, one after another starts until it is gone.
    let few = agreed(paid.clone(), Some(29), yes()).await;
    assert!(few.unwrap_err().contains("30 or more"));
    let much = agreed(paid.clone(), Some(61), yes()).await;
    assert!(much.unwrap_err().contains("60 or less"));
    let (id, _) = agreed(paid.clone(), Some(59), yes()).await.unwrap();
    until("the second", || is_there(&server.devices, &id)).await;
    assert!(closed(&server.devices, &id).await);
    // It ran for a moment: enough is left for another, also after a restart.
    let again = server.restarted().await;
    let id = open(again.clone(), Pay::Chat).await.unwrap();
    until("the third", || is_there(&again, &id)).await;
    assert!(closed(&again, &id).await);
    let terms = paid.terms();
    let whose = Whose {
        chat: "1",
        source: "expo",
        terms: &terms,
    };
    again.sources.sums().allow(whose, 29).unwrap();
    assert!(open(again, Pay::Chat).await.is_err());
    assert_eq!(server.created(), 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_day_has_its_limit_for_the_person_too_and_after_a_restart() {
    let server = Server::new("day").await;
    let config = |cents: u32| {
        let mut config = config();
        config.expo[0].max_devices = 5;
        config.expo[0].max_cents_per_day = cents;
        Arc::new(config)
    };
    server.devices.config.store(config(600));
    let first = server.there(IPHONE).await;
    server.there(ANDROID).await;
    let full = server.open(IPHONE).await.unwrap_err();
    assert!(full.contains("may cost $6.00 in 24 hours"), "{full}");
    // As much for a new worker with the same notes.
    let again = started(&server.stand_in, &server.folder, (*config(600)).clone());
    again.look_after().await;
    let full = again
        .open_paying(Some("expo"), IPHONE, None, Pay::Yes)
        .await;
    assert!(full.unwrap_err().contains("may cost"));
    assert_eq!(server.created(), 2);
    // One that ran for a moment gives back the rest.
    assert_eq!(
        again
            .leases
            .close_any(&first, IPHONE, "a person", None)
            .await,
        Ok(true)
    );
    let third = again
        .open_paying(Some("expo"), IPHONE, None, Pay::Yes)
        .await;
    let third = third.unwrap();
    until("the third", || is_there(&again, &third)).await;

    // Without its count nothing starts, until a person starts it again.
    std::fs::remove_file(server.folder.join("expo/expo_spent.json")).unwrap();
    again.config.store(config(100_000));
    assert!(again.sources.count_is_lost("expo"));
    let blind = again
        .open_paying(Some("expo"), IPHONE, None, Pay::Yes)
        .await;
    assert!(blind.unwrap_err().contains("can't be told any more"));
    assert_eq!(server.created(), 3);
    let paid = again.sources.paid("expo").unwrap();
    again.sources.count_again(&paid).unwrap();
    assert!(!again.sources.count_is_lost("expo"));
    // The three that were started count in full.
    again.config.store(config(1_199));
    let full = again
        .open_paying(Some("expo"), IPHONE, None, Pay::Yes)
        .await;
    assert!(full.unwrap_err().contains("$9.00 of it"));
}

/// The settings can be changed by a program that connects by itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lower_price_or_another_source_gets_no_more_minutes() {
    let server = Server::new("beyond").await;
    let mut config = config();
    config.expo[0].cents_per_minute = 1;
    config.expo[0].max_cents_per_day = 100_000;
    config.expo[0].max_devices = 5;
    let mut other = config.expo[0].clone();
    (other.id, other.name) = ("other".into(), "Other".into());
    other.project = "99999999-1111-4222-8333-444444444444".into();
    config.expo.push(other);
    let devices = started(&server.stand_in, &server.folder, config);
    let open = async |source: &str| {
        devices
            .open_paying(Some(source), IPHONE, None, Pay::Yes)
            .await
    };
    for source in ["expo", "other"] {
        let id = open(source).await.unwrap();
        until("it", || is_there(&devices, &id)).await;
    }
    for source in ["expo", "other"] {
        let full = open(source).await.unwrap_err();
        assert!(full.contains("allows 60 minutes"), "{full}");
        assert!(full.contains("60 of them are used"), "{full}");
    }
    assert_eq!(server.created(), 2);
    // A source that is in the settings no more still counts.
    let mut fewer = (*devices.config.load_full()).clone();
    fewer.expo.remove(1);
    devices.config.store(Arc::new(fewer));
    assert!(open("expo").await.unwrap_err().contains("60 of them"));

    // At the computer more is allowed, without a restart.
    let allowed = Allowed::new(&server.folder);
    allowed
        .run(Some(What::ExpoMinutes { minutes: 90 }))
        .unwrap();
    // Two at the same moment, with room for one: the other is refused before Expo
    // is asked, at once or when it would start.
    let third = open("expo").await.unwrap();
    match open("expo").await {
        Ok(fourth) => {
            let both = || [&third, &fourth].map(|id| is_there(&devices, id));
            until("one of the two", || both().contains(&true)).await;
            let full = why(&devices).await;
            assert!(full.contains("90 of them are used"), "{full}");
            assert_ne!(both()[0], both()[1], "only one of them");
        }
        Err(full) => {
            assert!(full.contains("90 of them are used"), "{full}");
            until("the third", || is_there(&devices, &third)).await;
        }
    }
    let full = open("expo").await.unwrap_err();
    assert!(full.contains("90 of them are used"), "{full}");
    assert_eq!(server.created(), 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_is_started_with_its_limits_used_by_agents_and_stopped() {
    let server = Server::new("life").await;
    let id = server.there(IPHONE).await;
    let asked = server.stand_in.asked();
    let created = asked
        .iter()
        .find(|a| a.body["variables"]["input"].is_object());
    let input = &created.unwrap().body["variables"]["input"];
    let lease = id.strip_prefix("expo/").unwrap();
    assert_eq!(input["name"], format!("iii · Cloud · {lease}"));
    assert_eq!(
        (&input["appId"], &input["platform"]),
        (&json!(PROJECT), &json!("IOS"))
    );
    assert_eq!(
        (&input["maxRunTimeMinutes"], &input["maxIdleTimeMinutes"]),
        (&json!(30), &json!(10))
    );
    assert!(!server.devices.may_still_cost("expo"), "it is in the list");

    let agent = Who::Chat {
        id: "1".into(),
        session: "1".into(),
    };
    assert!(server.devices.begin(&id, &agent).await.is_ok());
    let refused = server.devices.leases.close_own(&id, &agent).await;
    assert!(refused.unwrap_err().contains("close-any"));
    assert!(
        server
            .open(IPHONE)
            .await
            .unwrap_err()
            .contains("as many as it may")
    );

    assert_eq!(server.close(&id).await, Ok(true));
    assert_eq!(server.status(0), "STOPPED");
    assert!(!server.devices.may_still_cost("expo"));
    server.there(IPHONE).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_whose_answer_was_lost_is_found_by_its_name_and_not_started_twice() {
    let server = Server::new("lost").await;
    server.set(|p| p.create = Create::AnswerLost);
    server.there(IPHONE).await;
    assert_eq!(server.created(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_that_nobody_knows_of_takes_a_place_until_expo_would_list_it() {
    let server = Server::new("uncertain").await;
    let (expo, model) = alone(&server).await;
    server.set(|p| p.create = Create::Lost);
    for _ in 0..3 {
        let unsure = expo.ask(&model, "a", true).await;
        assert!(matches!(unsure, Err(Failure::Unreachable(_))), "{unsure:?}");
    }
    let full = expo.ask(&model, "b", true).await.unwrap_err();
    assert!(full.to_string().contains("may be running"), "{full}");
    assert_eq!(server.created(), 1);
    assert_eq!(expo.release("a").await, Err(Failure::Unknown));

    // Six minutes later it is not there.
    age(&server, 6);
    let never = expo.ask(&model, "a", true).await;
    assert!(matches!(never, Err(Failure::Other(_))), "{never:?}");
    server.set(|p| p.create = Create::Works);
    expo.ask(&model, "b", true).await.unwrap();
    // And three hours later it is forgotten.
    age(&server, 181);
    assert_eq!(expo.release("a").await, Err(Failure::LeaseEnded));
}

/// The source by itself, without the leases around it.
async fn alone(server: &Server) -> (Expo, devices::models::Model) {
    let near = near(&server.stand_in, &server.folder);
    let expo = near
        .source(&config().expo[0], Token::new(TOKEN.into()))
        .unwrap();
    let model = expo.models().await.unwrap().remove(0);
    (expo, model)
}

/// As if every simulator had been asked for so many minutes ago.
fn age(server: &Server, minutes: u64) {
    let file = server.folder.join("expo/expo.json");
    let mut entries: Vec<Value> = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    for entry in &mut entries {
        entry["asked_ms"] = (now_ms() - minutes * 60_000).into();
    }
    std::fs::write(file, json!(entries).to_string()).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_that_can_not_be_stopped_may_still_cost_and_is_tried_again() {
    let server = Server::new("stop").await;
    let id = server.there(IPHONE).await;
    server.set(|p| p.stop_fails = true);
    let told = server.close(&id).await.unwrap_err();
    assert!(
        told.contains("may still be running and cost money"),
        "{told}"
    );
    assert!(server.devices.leases.held().is_empty());
    assert!(server.devices.may_still_cost("expo"));
    server.open(IPHONE).await.unwrap();
    assert!(why(&server.devices).await.contains("may be running"));
    assert_eq!(server.created(), 1);

    // A restart forgets neither.
    let again = server.restarted().await;
    assert!(again.may_still_cost("expo"));
    server.set(|p| p.stop_fails = false);
    again.look_after().await;
    assert_eq!(server.status(0), "STOPPED");
    assert!(!again.may_still_cost("expo"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_goes_on_with_what_runs_and_starts_nothing() {
    let server = Server::new("restart").await;
    let id = server.there(IPHONE).await;
    let again = server.restarted().await;
    assert!(is_there(&again, &id));
    assert_eq!((server.created(), server.status(0)), (1, "IN_PROGRESS"));

    // Expo ended it while the worker was away.
    server.set(|p| p.sessions[0].status = "ERRORED");
    let later = server.restarted().await;
    assert!(!is_there(&later, &id) && !later.may_still_cost("expo"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_before_expo_was_asked_does_not_ask() {
    let server = Server::new("before").await;
    let model = json!({ "platform": "ios", "name": IPHONE, "version": "Cloud" });
    let coming = json!({
        "owner": null, "asked_ms": now_ms(), "model": model, "request": null
    });
    let note = json!({ "source": "expo", "lease": "iii-1-1", "what": { "coming": coming } });
    std::fs::create_dir_all(&server.folder).unwrap();
    let notes = json!({ "expo/iii-1-1": note }).to_string();
    std::fs::write(server.folder.join("leases.json"), notes).unwrap();
    let again = server.restarted().await;
    let why = why(&again).await;
    assert!(why.contains("nothing was started"), "{why}");
    assert_eq!(server.created(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refusal_is_told_without_the_token_and_takes_no_place() {
    let server = Server::new("refused").await;
    server.set(|p| p.create = Create::Refused);
    server.open(IPHONE).await.unwrap();
    let plan = why(&server.devices).await;
    assert!(
        plan.contains("You need a paid plan") && !plan.contains(TOKEN),
        "{plan}"
    );
    assert!(!server.devices.may_still_cost("expo"));

    server.set(|p| (p.create, p.refuses_token) = (Create::Works, true));
    let account = server.devices.sources.account("expo").await.unwrap_err();
    assert!(
        account.contains("refused (HTTP 401)") && !account.contains(TOKEN),
        "{account}"
    );
    server.set(|p| p.refuses_token = false);
    server.there(IPHONE).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_that_can_not_be_used_is_stopped() {
    let server = Server::new("useless").await;
    server.set(|p| p.no_screen = true);
    server.open(IPHONE).await.unwrap();
    assert!(
        why(&server.devices)
            .await
            .contains("no way to the simulator's screen")
    );
    assert_eq!(server.status(0), "STOPPED");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_that_never_gets_ready_is_stopped_after_a_quarter_of_an_hour() {
    let server = Server::new("slow").await;
    let (expo, model) = alone(&server).await;
    expo.ask(&model, "a", true).await.unwrap();
    server.set(|p| p.sessions[0].status = "STARTING");
    assert_eq!(expo.progress("a", true).await, Ok(Progress::Preparing));
    age(&server, 16);
    let late = expo.progress("a", true).await.unwrap();
    assert!(matches!(late, Progress::Failed(_)), "{late:?}");
    assert_eq!(server.status(0), "STOPPED");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_that_expo_knows_nothing_of_hides_no_other() {
    let server = Server::new("hides").await;
    let id = server.there(IPHONE).await;
    let file = server.folder.join("expo/expo.json");
    let mut entries: Vec<Value> = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let mut gone = entries[0].clone();
    (gone["lease"], gone["name"]) = ("gone".into(), "gone".into());
    (gone["project"], gone["session"]) = ("of-before".into(), Value::Null);
    gone["refused"] = true.into();
    entries.insert(0, gone);
    std::fs::write(&file, json!(entries).to_string()).unwrap();
    let again = server.restarted().await;
    assert!(is_there(&again, &id));

    // Expo said no, and it isn't there: soon nobody asks about it any more.
    let (expo, _) = alone(&server).await;
    assert!(matches!(expo.release("gone").await, Err(Failure::Other(_))));
    age(&server, 6);
    assert_eq!(expo.release("gone").await, Err(Failure::LeaseEnded));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_token_that_is_not_right_stops_what_runs_with_the_one_before() {
    let server = Server::new("tokens").await;
    let expo_is = near(&server.stand_in, &server.folder);
    let with = |token: &str| {
        let token = Token::new(token.into());
        expo_is.source(&config().expo[0], token).unwrap()
    };
    let expo = with(TOKEN);
    let model = expo.models().await.unwrap().remove(0);
    expo.ask(&model, "a", true).await.unwrap();
    let mistyped = with("of-another-account");
    assert_eq!(mistyped.held().await.unwrap(), ["a"]);
    mistyped.release("a").await.unwrap();
    assert_eq!(server.status(0), "STOPPED");
    // It starts none with it.
    assert!(mistyped.ask(&model, "b", true).await.is_err());
    assert_eq!(server.pretend.lock().unwrap().sessions.len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn somebody_elses_simulators_are_left_alone() {
    let server = Server::new("others").await;
    let other = |name: &str| Session {
        id: format!("of {name}"),
        name: name.into(),
        status: "IN_PROGRESS",
    };
    server.set(|p| {
        p.sessions = vec![
            other("iii · Cloud · iii-0-1"),
            other("T3 Code · Cloud · 00ff00"),
        ];
    });
    let id = server.there(IPHONE).await;
    server.restarted().await;
    assert_eq!(server.devices.leases.held().len(), 1);
    server.close(&id).await.unwrap();
    server.devices.look_after().await;
    assert_eq!(
        (server.status(0), server.status(1)),
        ("IN_PROGRESS", "IN_PROGRESS")
    );
    assert_eq!(server.status(2), "STOPPED");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_source_that_leaves_the_settings_has_its_simulators_stopped() {
    let server = Server::new("left").await;
    server.there(IPHONE).await;
    server.devices.config.store(Arc::default());
    server.devices.look_after().await;
    assert!(server.devices.leases.held().is_empty());
    assert_eq!(server.status(0), "STOPPED");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_browsers_greeting_gets_there_and_back_without_a_token() {
    let server = Server::new("picture").await;
    for model in [IPHONE, ANDROID] {
        let id = server.there(model).await;
        let using = server.devices.begin(&id, &Who::Anybody).await.unwrap();
        let watched = server.devices.watch(&using).await.map(|_| ()).unwrap_err();
        assert!(watched.contains("devices::webrtc::offer"), "{watched}");

        let devices = &server.devices;
        let settings = devices.at_expo(&using, |it| async move { it.settings().await });
        let settings = settings.await.unwrap();
        assert_eq!(settings.ice_transport_policy, "relay");
        assert_eq!(settings.ice_servers[0].urls, ["turn:turn.test:3478"]);
        assert!(!json!(settings).to_string().contains(SCREEN_TOKEN));

        let offer = devices.at_expo(&using, |it| async move { it.offer(LOOK, "v=0").await });
        assert_eq!(offer.await.unwrap(), "v=0 answer");
        for (look, sdp) in [("me", "v=0"), (LOOK, "hello")] {
            let bad = devices.at_expo(&using, |it| async move { it.offer(look, sdp).await });
            assert!(bad.await.is_err(), "{look} {sdp}");
        }
        let long = format!("v={}", "x".repeat(300_000));
        let bad = devices.at_expo(&using, |it| async move { it.offer(LOOK, &long).await });
        assert!(bad.await.is_err());
        devices
            .leases
            .close_any(&id, model, "a person", None)
            .await
            .unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn apps_start_and_what_expo_has_no_way_for_is_refused() {
    let server = Server::new("apps").await;
    let id = server.there(IPHONE).await;
    let using = server.devices.begin(&id, &Who::Anybody).await.unwrap();
    let run = |what| server.devices.run(&using, what);
    run(Do::Launch("com.example.App")).await.unwrap();
    let failed = run(Do::Terminate("com.example.App")).await.unwrap_err();
    assert!(!failed.contains("/Users"), "{failed}");
    assert!(
        run(Do::OpenUrl("myapp://x"))
            .await
            .unwrap_err()
            .contains("web addresses only")
    );
    server.close(&id).await.unwrap();

    let id = server.there(ANDROID).await;
    let using = server.devices.begin(&id, &Who::Anybody).await.unwrap();
    server
        .devices
        .run(&using, Do::Launch("com.example.app"))
        .await
        .unwrap();
    let url = server
        .devices
        .run(&using, Do::OpenUrl("https://example.com"))
        .await;
    assert!(url.unwrap_err().contains("no way to open an address"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_that_expo_ended_is_told_as_gone() {
    let server = Server::new("ended").await;
    let id = server.there(ANDROID).await;
    let using = server.devices.begin(&id, &Who::Anybody).await.unwrap();
    let launch = Do::Launch("com.example.app");
    server.set(|p| p.screen_down = true);
    let moment = server.devices.run(&using, launch).await.unwrap_err();
    assert!(moment.contains("try again"), "{moment}");
    assert!(is_there(&server.devices, &id));
    server.set(|p| p.sessions[0].status = "STOPPED");
    assert!(server.devices.run(&using, launch).await.is_err());
    let gone = server.devices.begin(&id, &Who::Anybody).await.map(|_| ());
    assert!(gone.unwrap_err().contains("Expo ended the session"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_list_that_hides_one_does_not_make_it_forgotten() {
    let server = Server::new("hidden").await;
    let id = server.there(IPHONE).await;
    server.set(|p| p.hides = true);
    let again = server.restarted().await;
    assert!(is_there(&again, &id), "its id is known");
}
