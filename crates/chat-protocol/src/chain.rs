//! A person's machines: a chain of signed links.
//!
//! The first link is signed by the person's first machine and brings the
//! recovery code. Every later one is signed by a machine the chain holds at
//! that point, so the server can keep the chain but not add to it. Removing a
//! machine changes the person's shared key, which the removed one never gets.
//!
//! Who lost every machine and the recovery code starts over with a new chain,
//! whose first link names the end of the one before. So the last chain says
//! which ones there were, and nobody can slip another among them.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::keys::{Machine, MachineKeys, MachineKind, SealKeys, seal};
use crate::{ChatError, PROTOCOL, Res, Signed, hash, unb64_32};

pub const LINK_DOMAIN: &str = "chat/link/v1";
const MAX_MACHINES: usize = 40;

/// The public half of the key all machines of a person share. A new one, with the next epoch, each time a machine is
/// removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PersonKey {
    pub epoch: u32,
    pub public: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LinkBody {
    Create {
        machine: Machine,
        recovery: Machine,
        person_key: PersonKey,
        /// The last link of the chain this one takes the place of.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<String>,
    },
    Add {
        machine: Machine,
    },
    Remove {
        machine_id: String,
        person_key: PersonKey,
    },
    /// Signed by a recovery code: this is the chain it is of.
    Confirm {},
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Link {
    pub v: u32,
    pub person: String,
    pub seq: u32,
    /// The hash of the link before; none in the first.
    pub prev: Option<String>,
    /// The machine that signs.
    pub by: String,
    /// Milliseconds since 1970.
    pub at: i64,
    pub body: LinkBody,
}

/// The person's shared secret of one epoch, sealed to one machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PersonBox {
    pub epoch: u32,
    pub machine_id: String,
    pub sealed: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineState {
    pub machine: Machine,
    pub added_at: i64,
    pub removed_at: Option<i64>,
    /// It signed a [`LinkBody::Confirm`].
    pub confirmed: bool,
}

pub fn link_hash(link: &Signed) -> String {
    hash(&[link.payload.as_bytes()])
}

/// A chain whose every signature was checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chain {
    pub person: String,
    /// The hash of the first link: which set of machines this is. It holds `before`, so it also says which ones came
    /// before it.
    pub genesis: String,
    /// The end of the chain this one took the place of.
    pub before: Option<String>,
    pub head: String,
    pub len: u32,
    pub machines: Vec<MachineState>,
    pub keys: Vec<PersonKey>,
}

impl Chain {
    /// All the chains of a person, oldest first, each naming the end of the one before.
    pub fn read_all(person: &str, chains: &[Vec<Signed>]) -> Res<Vec<Self>> {
        let mut read: Vec<Self> = Vec::with_capacity(chains.len());
        for links in chains {
            let chain = Self::read(person, links)?;
            if chain.before.as_ref() != read.last().map(|c| &c.head) {
                return Err(ChatError::untrusted(
                    "this chain does not follow the one before it",
                ));
            }
            read.push(chain);
        }
        Ok(read)
    }

    pub fn read(person: &str, links: &[Signed]) -> Res<Self> {
        let (first, rest) = links
            .split_first()
            .ok_or_else(|| ChatError::invalid("a chain has at least one link"))?;
        let mut chain = Self::start(person, first)?;
        for link in rest {
            chain.push(link)?;
        }
        Ok(chain)
    }

    fn start(person: &str, signed: &Signed) -> Res<Self> {
        let link: Link = signed.read()?;
        let LinkBody::Create {
            machine,
            recovery,
            person_key,
            before,
        } = link.body
        else {
            return Err(ChatError::untrusted(
                "a chain begins with its first machine",
            ));
        };
        if link.v != PROTOCOL || link.person != person || link.seq != 0 || link.prev.is_some() {
            return Err(ChatError::untrusted("this is not the person's first link"));
        }
        machine.check()?;
        recovery.check()?;
        if machine.kind != MachineKind::Machine
            || recovery.kind != MachineKind::Recovery
            || machine.id == recovery.id
            || machine.id != link.by
            || person_key.epoch != 1
        {
            return Err(ChatError::untrusted("the first link is not well made"));
        }
        unb64_32(&person_key.public)?;
        signed.check(LINK_DOMAIN, &machine.sign_key)?;
        let genesis = link_hash(signed);
        let state = |machine| MachineState {
            machine,
            added_at: link.at,
            removed_at: None,
            confirmed: false,
        };
        Ok(Self {
            person: person.to_owned(),
            head: genesis.clone(),
            genesis,
            before,
            len: 1,
            machines: vec![state(machine), state(recovery)],
            keys: vec![person_key],
        })
    }

    pub fn push(&mut self, signed: &Signed) -> Res<()> {
        let link: Link = signed.read()?;
        if link.v != PROTOCOL
            || link.person != self.person
            || link.seq != self.len
            || link.prev.as_deref() != Some(&self.head)
        {
            return Err(ChatError::untrusted("the link does not follow the chain"));
        }
        let signer = self
            .active(&link.by)
            .ok_or_else(|| ChatError::untrusted("the link is signed by a machine not in use"))?;
        signed.check(LINK_DOMAIN, &signer.sign_key)?;
        match link.body {
            LinkBody::Create { .. } => {
                return Err(ChatError::untrusted("a chain begins once"));
            }
            LinkBody::Add { machine } => {
                machine.check()?;
                if self.machines.iter().any(|m| m.machine.id == machine.id) {
                    return Err(ChatError::untrusted(
                        "this machine was in the chain already",
                    ));
                }
                if self.machines.len() >= MAX_MACHINES {
                    return Err(ChatError::invalid("too many machines"));
                }
                self.machines.push(MachineState {
                    machine,
                    added_at: link.at,
                    removed_at: None,
                    confirmed: false,
                });
            }
            LinkBody::Remove {
                machine_id,
                person_key,
            } => {
                if machine_id == link.by {
                    return Err(ChatError::invalid("a machine is removed from another one"));
                }
                if person_key.epoch != self.key().epoch + 1 {
                    return Err(ChatError::untrusted("removing a machine changes the key"));
                }
                unb64_32(&person_key.public)?;
                let state = self
                    .machines
                    .iter_mut()
                    .find(|m| m.machine.id == machine_id && m.removed_at.is_none())
                    .ok_or_else(|| ChatError::invalid("this machine is not in use"))?;
                state.removed_at = Some(link.at);
                self.keys.push(person_key);
            }
            LinkBody::Confirm {} => {
                let state = self
                    .machines
                    .iter_mut()
                    .find(|m| m.machine.id == link.by && m.machine.kind == MachineKind::Recovery)
                    .ok_or_else(|| ChatError::untrusted("only a recovery code confirms"))?;
                state.confirmed = true;
            }
        }
        self.head = link_hash(signed);
        self.len += 1;
        Ok(())
    }

    /// The person's current shared key.
    pub fn key(&self) -> &PersonKey {
        self.keys.last().expect("a chain has a key")
    }

    pub fn active(&self, machine_id: &str) -> Option<&Machine> {
        self.machines
            .iter()
            .find(|m| m.machine.id == machine_id && m.removed_at.is_none())
            .map(|m| &m.machine)
    }

    pub fn actives(&self) -> impl Iterator<Item = &Machine> {
        self.machines
            .iter()
            .filter(|m| m.removed_at.is_none())
            .map(|m| &m.machine)
    }

    pub fn machine(&self, machine_id: &str) -> Option<&MachineState> {
        self.machines.iter().find(|m| m.machine.id == machine_id)
    }

    /// The next link, signed by `keys`.
    pub fn link(&self, keys: &MachineKeys, at: i64, body: LinkBody) -> Res<Signed> {
        let link = Link {
            v: PROTOCOL,
            person: self.person.clone(),
            seq: self.len,
            prev: Some(self.head.clone()),
            by: keys.id(),
            at,
            body,
        };
        Signed::make(keys, LINK_DOMAIN, &link)
    }

    fn box_context(&self, epoch: u32, machine_id: &str) -> String {
        format!(
            "chat/person-key/v1|{}|{}|{epoch}|{machine_id}",
            self.person, self.genesis
        )
    }

    /// Seals the shared secret of an epoch to a machine.
    pub fn box_for(&self, epoch: u32, secret: &SealKeys, machine: &Machine) -> Res<PersonBox> {
        Ok(PersonBox {
            epoch,
            machine_id: machine.id.clone(),
            sealed: seal(
                &machine.seal_key,
                &self.box_context(epoch, &machine.id),
                secret.seed(),
            )?,
        })
    }

    /// Opens a box made for `keys`. What comes out must be the half the chain signed, so a box made by anyone else is
    /// refused.
    pub fn open_box(&self, keys: &MachineKeys, sealed: &PersonBox) -> Res<SealKeys> {
        let seed = keys.open(&sealed.sealed, &self.box_context(sealed.epoch, &keys.id()))?;
        let secret = SealKeys::from_seed(
            seed.as_slice()
                .try_into()
                .map_err(|_| ChatError::invalid("a key has 32 bytes"))?,
        );
        let public = self
            .keys
            .iter()
            .find(|k| k.epoch == sealed.epoch)
            .map(|k| k.public.as_str());
        if public != Some(secret.public().as_str()) {
            return Err(ChatError::untrusted("the box holds another key"));
        }
        Ok(secret)
    }
}

/// A new chain: its links, what they make, and the boxes of the first shared secret. `before`: the head of the chain it
/// takes the place of.
pub fn create(
    person: &str,
    before: Option<&str>,
    keys: &MachineKeys,
    name: &str,
    recovery: &MachineKeys,
    at: i64,
) -> Res<(Vec<Signed>, Chain, SealKeys, Vec<PersonBox>)> {
    let secret = SealKeys::generate();
    let link = Link {
        v: PROTOCOL,
        person: person.to_owned(),
        seq: 0,
        prev: None,
        by: keys.id(),
        at,
        body: LinkBody::Create {
            machine: keys.machine(name, MachineKind::Machine),
            recovery: recovery.machine("Recovery code", MachineKind::Recovery),
            person_key: PersonKey {
                epoch: 1,
                public: secret.public(),
            },
            before: before.map(str::to_owned),
        },
    };
    let signed = Signed::make(keys, LINK_DOMAIN, &link)?;
    let mut chain = Chain::read(person, std::slice::from_ref(&signed))?;
    let confirm = chain.link(recovery, at, LinkBody::Confirm {})?;
    chain.push(&confirm)?;
    let boxes = chain
        .actives()
        .map(|machine| chain.box_for(1, &secret, machine))
        .collect::<Res<Vec<_>>>()?;
    Ok((vec![signed, confirm], chain, secret, boxes))
}
