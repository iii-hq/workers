//! What the format promises, tried against whoever would break it.

use iii_chat_protocol::api::Proof;
use iii_chat_protocol::chain::{Chain, LINK_DOMAIN, LinkBody, PersonKey, create};
use iii_chat_protocol::conversation::{Conversation, KeyBatch, Kind, Op, channel_name, direct_id};
use iii_chat_protocol::entry::{Author, Body, Content, Entry};
use iii_chat_protocol::keys::{DataKey, MachineKeys, MachineKind, SealKeys};
use iii_chat_protocol::{Signed, codes};

struct Person {
    keys: MachineKeys,
    recovery: MachineKeys,
    chain: Chain,
    links: Vec<Signed>,
    secret: SealKeys,
}

fn person(name: &str) -> Person {
    let keys = MachineKeys::generate();
    let recovery = codes::recovery_keys(&codes::recovery()).unwrap();
    let (links, chain, secret, _) = create(name, &keys, "Laptop", &recovery, 1).unwrap();
    Person {
        keys,
        recovery,
        chain,
        links,
        secret,
    }
}

impl Person {
    fn push(&mut self, by: &MachineKeys, body: LinkBody) {
        let link = self.chain.link(by, 2, body).unwrap();
        self.chain.push(&link).unwrap();
        self.links.push(link);
    }
}

fn text(text: &str) -> Content {
    Content::Text {
        text: text.into(),
        thread: None,
        files: vec![],
        mentions: vec![],
        agent: false,
    }
}

#[test]
fn a_second_machine_gets_the_persons_secret_and_a_chain_reads_back() {
    let mut ana = person("ana");
    let second = MachineKeys::generate();
    let keys = ana.keys.clone();
    let machine = second.machine("Desktop", MachineKind::Machine);
    ana.push(
        &keys,
        LinkBody::Add {
            machine: machine.clone(),
        },
    );
    let sealed = ana.chain.box_for(1, &ana.secret, &machine).unwrap();
    let opened = ana.chain.open_box(&second, &sealed).unwrap();
    assert_eq!(opened.public(), ana.secret.public());
    assert_eq!(Chain::read("ana", &ana.links).unwrap(), ana.chain);
    assert!(ana.chain.open_box(&ana.keys, &sealed).is_err());
}

#[test]
fn nobody_else_adds_a_machine() {
    let ana = person("ana");
    let mallory = MachineKeys::generate();
    let machine = mallory.machine("Mine", MachineKind::Machine);
    let link = ana
        .chain
        .link(&mallory, 2, LinkBody::Add { machine })
        .unwrap();
    assert_eq!(ana.chain.clone().push(&link).unwrap_err().code, "UNTRUSTED");

    // Signed by Ana's machine in name, by another in fact.
    let forged = Signed {
        payload: link.payload.replace(&mallory.id(), &ana.keys.id()),
        signature: link.signature,
    };
    assert!(ana.chain.clone().push(&forged).is_err());
    assert!(Chain::read("bia", &ana.links).is_err());
}

#[test]
fn a_removed_machine_signs_nothing_and_does_not_get_the_next_key() {
    let mut ana = person("ana");
    let old = MachineKeys::generate();
    let keys = ana.keys.clone();
    ana.push(
        &keys,
        LinkBody::Add {
            machine: old.machine("Old", MachineKind::Machine),
        },
    );
    let next = SealKeys::generate();
    let key = |epoch| PersonKey {
        epoch,
        public: next.public(),
    };

    let same_key = LinkBody::Remove {
        machine_id: old.id(),
        person_key: key(1),
    };
    let link = ana.chain.link(&keys, 3, same_key).unwrap();
    assert!(
        ana.chain.clone().push(&link).is_err(),
        "the key must change"
    );
    let itself = LinkBody::Remove {
        machine_id: old.id(),
        person_key: key(2),
    };
    let link = ana.chain.link(&old, 3, itself.clone()).unwrap();
    assert!(ana.chain.clone().push(&link).is_err());

    ana.push(&keys, itself);
    let again = LinkBody::Add {
        machine: MachineKeys::generate().machine("X", MachineKind::Machine),
    };
    let link = ana.chain.link(&old, 4, again).unwrap();
    assert!(ana.chain.clone().push(&link).is_err());

    let conversation = direct_id(["ana", "bia"]);
    let bia = person("bia");
    let data_key = DataKey::generate();
    let batch: KeyBatch = KeyBatch::make(
        &bia.keys,
        "bia",
        &conversation,
        2,
        &data_key,
        [&ana.chain, &bia.chain],
        5,
    )
    .unwrap()
    .read()
    .unwrap();
    // The old machine has only the first secret.
    assert!(
        batch
            .open("ana", &ana.chain.genesis, 1, &ana.secret)
            .unwrap()
            .is_none()
    );
    assert!(
        batch
            .open("ana", &ana.chain.genesis, 2, &ana.secret)
            .is_err()
    );
    assert_eq!(
        batch
            .open("ana", &ana.chain.genesis, 2, &next)
            .unwrap()
            .unwrap(),
        data_key
    );
}

#[test]
fn the_recovery_code_lets_a_new_machine_in() {
    let mut ana = person("ana");
    let recovery = ana.recovery.clone();
    let boxed = ana
        .chain
        .box_for(1, &ana.secret, ana.chain.active(&recovery.id()).unwrap())
        .unwrap();
    let new = MachineKeys::generate();
    let secret = ana.chain.open_box(&recovery, &boxed).unwrap();
    ana.push(
        &recovery,
        LinkBody::Add {
            machine: new.machine("New", MachineKind::Machine),
        },
    );
    assert!(ana.chain.active(&new.id()).is_some());
    assert_eq!(secret.public(), ana.chain.key().public);
}

#[test]
fn a_made_up_chain_has_no_confirmation_of_the_recovery_code() {
    let ana = person("ana");
    let confirmed = |chain: &Chain| {
        let id = ana.recovery.id();
        chain.machine(&id).is_some_and(|m| m.confirmed)
    };
    assert!(confirmed(&ana.chain));
    // The server knows the public half of the code and makes a chain with it, on a machine of its own.
    let server = MachineKeys::generate();
    let (links, _, _, _) = create("ana", &server, "Laptop", &ana.recovery, 1).unwrap();
    let mut made_up = Chain::read("ana", &links[..1]).unwrap();
    assert!(!confirmed(&made_up));
    let confirm = made_up.link(&server, 2, LinkBody::Confirm {}).unwrap();
    assert!(made_up.push(&confirm).is_err());
    assert!(
        made_up.push(&ana.links[1]).is_err(),
        "the real one is of another chain"
    );
}

#[test]
fn a_private_message_is_ciphertext_and_moves_nowhere() {
    let (ana, bia) = (person("ana"), person("bia"));
    let conversation = direct_id(["bia", "ana"]);
    let key = DataKey::generate();
    let author = Author {
        keys: &ana.keys,
        person: "ana",
        conversation: &conversation,
        id: "7b0f6c1e-0000-4000-8000-000000000001",
        at: 10,
    };
    let secret = "the salary is 12345";
    let signed = author
        .content(Kind::Direct, Some((1, &key)), &text(secret))
        .unwrap();
    assert!(!signed.payload.contains("salary"), "{}", signed.payload);
    assert!(author.content(Kind::Direct, None, &text(secret)).is_err());

    let entry = Entry::check(&signed, &ana.chain.active(&ana.keys.id()).unwrap().sign_key).unwrap();
    assert_eq!(entry.open(&key).unwrap(), text(secret));
    assert!(entry.open(&DataKey::generate()).is_err());

    // The same ciphertext under another name or in another conversation does not open.
    let mut moved = entry.clone();
    moved.conversation = "c_other".into();
    assert!(moved.open(&key).is_err());
    let mut renamed = entry.clone();
    renamed.person = "bia".into();
    assert!(renamed.open(&key).is_err());

    // Nor can Bia put words in Ana's mouth.
    let forged = Author {
        keys: &bia.keys,
        ..author
    }
    .sign(Body::Open {
        content: text("I quit"),
    })
    .unwrap();
    assert!(Entry::check(&forged, &ana.chain.active(&ana.keys.id()).unwrap().sign_key).is_err());
    // Nor is a signature of one use good for another.
    assert!(
        signed
            .check(
                LINK_DOMAIN,
                &ana.chain.active(&ana.keys.id()).unwrap().sign_key
            )
            .is_err()
    );
}

#[test]
fn a_proof_is_of_one_connection_and_of_now() {
    let ana = person("ana");
    let id = ana.keys.id();
    let key = |machine: &str| ana.chain.active(machine).map(|m| m.sign_key.clone());
    let proof = Proof::make(&ana.keys, "c1", 1_000_000).unwrap();
    assert_eq!(Proof::check(&proof, "c1", 1_000_500, key).unwrap(), id);
    assert_eq!(
        Proof::check(&proof, "c2", 1_000_500, key).unwrap_err().code,
        "UNTRUSTED"
    );
    assert_eq!(
        Proof::check(&proof, "c1", 9_000_000, key).unwrap_err().code,
        "CLOCK_OFF"
    );
    let other = Proof::make(&MachineKeys::generate(), "c1", 1_000_000).unwrap();
    assert_eq!(
        Proof::check(&other, "c1", 1_000_500, key).unwrap_err().code,
        "MACHINE_NOT_IN_USE"
    );
}

fn channel(kind: Kind, members: &[&str], main: bool) -> Conversation {
    let op = Op::Create {
        kind,
        name: "design".into(),
        topic: String::new(),
        members: members.iter().map(ToString::to_string).collect(),
        main,
    };
    Conversation::create("c_1", members[0], 1, &op).unwrap()
}

#[test]
fn only_members_change_a_private_channel() {
    let mut private = channel(Kind::Private, &["ana", "bia"], false);
    assert_eq!(
        private.apply("caio", &Op::Join).unwrap_err().code,
        "NOT_ALLOWED"
    );
    let add = Op::Add {
        people: vec!["caio".into()],
    };
    assert!(private.apply("caio", &add).is_err());
    private.apply("bia", &add).unwrap();
    assert!(private.may_read("caio"));
    private
        .apply(
            "ana",
            &Op::Remove {
                person: "caio".into(),
            },
        )
        .unwrap();
    assert!(!private.may_read("caio") && private.ever.contains("caio"));
    private.apply("ana", &Op::Archive).unwrap();
    assert!(
        private
            .apply("ana", &Op::Rename { name: "x".into() })
            .is_err()
    );
    private.apply("bia", &Op::Restore).unwrap();
}

#[test]
fn anyone_joins_an_open_channel_and_nobody_leaves_the_main_one() {
    let mut open = channel(Kind::Open, &["ana"], true);
    assert!(open.may_read("bia"));
    open.apply("bia", &Op::Join).unwrap();
    for op in [
        Op::Leave,
        Op::Archive,
        Op::Remove {
            person: "ana".into(),
        },
    ] {
        assert!(open.apply("bia", &op).is_err(), "{op:?}");
    }
}

#[test]
fn a_direct_message_is_of_its_people() {
    let id = direct_id(["bia", "ana"]);
    assert_eq!(id, direct_id(["ana", "bia"]));
    let op = |members: &[&str]| Op::Create {
        kind: Kind::Direct,
        name: String::new(),
        topic: String::new(),
        members: members.iter().map(ToString::to_string).collect(),
        main: false,
    };
    let mut direct = Conversation::create(&id, "ana", 1, &op(&["ana", "bia"])).unwrap();
    assert!(Conversation::create(&id, "ana", 1, &op(&["ana", "bia", "mallory"])).is_err());
    assert!(Conversation::create(&id, "mallory", 1, &op(&["ana", "bia"])).is_err());
    assert!(
        direct
            .apply(
                "ana",
                &Op::Add {
                    people: vec!["caio".into()]
                }
            )
            .is_err()
    );
}

#[test]
fn channel_names_are_kept_in_one_form() {
    assert_eq!(channel_name(" #Design  Review ").unwrap(), "design-review");
    assert_eq!(channel_name("Produção").unwrap(), "produção");
    assert_eq!(channel_name("a / b").unwrap(), "a-b");
    assert!(channel_name(" #!? ").is_err());
}
