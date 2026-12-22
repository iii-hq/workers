//! A broker checks the person's grant. Here we check who asked and bind
//! that decision to a single live OAuth session.
use super::{Binding, Code, Invoke, Invoked, Snapshot};
use crate::server::Manager;

impl Manager {
    async fn reviewed_entry(
        &self,
        actor: Option<&str>,
        name: &str,
        invoke: bool,
    ) -> Result<String, Code> {
        let policy = &self.control.policy;
        let actor = actor.ok_or(Code::NotOwner)?;
        let reader = policy.reader(actor);
        if !policy.enabled() || (!reader && (invoke || policy.target(actor, name).is_err())) {
            return Err(Code::NotOwner);
        }
        let snap = Snapshot::read(&*self.host()).await?;
        let record = snap.registry.servers.get(name).ok_or(Code::InvalidEntry)?;
        if !reader && actor != record.owner {
            return Err(Code::NotOwner);
        }
        if snap.manual.0.contains_key(name) || policy.current(name, record).is_err() {
            return Err(Code::InvalidEntry);
        }
        Ok(record.fingerprint.clone())
    }

    pub async fn managed_binding(
        &self,
        actor: Option<&str>,
        server: &str,
    ) -> Result<Binding, Code> {
        let _lock = self.control.session(server).await;
        let fingerprint = self.reviewed_entry(actor, server, false).await?;
        let generation = self.bound_generation(server, &fingerprint).await?;
        Ok(Binding {
            server: server.into(),
            fingerprint,
            signed_in: generation.is_some(),
            generation,
            identity: (),
        })
    }

    pub async fn managed_invoke(&self, actor: Option<&str>, req: Invoke) -> Result<Invoked, Code> {
        let guard = self.control.session(&req.server).await;
        let fingerprint = self.reviewed_entry(actor, &req.server, true).await?;
        if req.expect.fingerprint != fingerprint {
            return Err(Code::BindingMismatch);
        }
        self.bound_read(req, guard).await
    }
}
