//! Hold the selected connection through dispatch. In particular, never
//! recover a refused call by sending it again on a different connection.
use super::{
    Arc, BlockCtx, CallToolRequestParams, CallToolResponse, Conn, Keep, Manager, Server, State,
    Target, Value, function_id, strip_args, timeout, tool_result, wire,
};
use crate::managed::{Code, Invoke, Invoked};

impl Manager {
    async fn managed_server(&self, name: &str, fingerprint: &str) -> Result<Arc<Server>, Code> {
        let servers = self.servers.lock().await;
        let server = servers.get(name).ok_or(Code::Unavailable)?;
        if name == server.storage_key || server.spec().checked.fingerprint != fingerprint {
            return Err(Code::BindingMismatch);
        }
        Ok(server.clone())
    }

    pub(crate) async fn bound_generation(
        &self,
        name: &str,
        fingerprint: &str,
    ) -> Result<Option<String>, Code> {
        let server = self.managed_server(name, fingerprint).await?;
        Ok(server
            .bound_peer()
            .await?
            .and_then(|p| p.generation.clone()))
    }

    pub(crate) async fn bound_read(
        &self,
        req: Invoke,
        guard: crate::managed::SessionGuard,
    ) -> Result<Invoked, Code> {
        let server = self
            .managed_server(&req.server, &req.expect.fingerprint)
            .await?;
        let peer = server.bound_peer().await?.ok_or(Code::BindingMismatch)?;
        if peer.generation.as_deref() != Some(req.expect.generation.as_str()) {
            return Err(Code::BindingMismatch);
        }
        // Dispatch rechecks this exact peer. A slow tool must not keep
        // unrelated accounts from reloading or finishing sign-in.
        drop(guard);
        server.read_on(peer, req).await
    }
}

impl Server {
    pub(super) fn ready_on(&self, peer: &Arc<Conn>) -> bool {
        self.status.borrow().state == State::Ready
            && self
                .approvals
                .is_approved(&self.storage_key, &self.spec().checked.fingerprint)
            && self
                .peer
                .read()
                .unwrap()
                .as_ref()
                .is_some_and(|p| Arc::ptr_eq(p, peer))
    }

    async fn bound_peer(&self) -> Result<Option<Arc<Conn>>, Code> {
        let conn = self.peer.read().unwrap().clone();
        let Some(conn) = conn else { return Ok(None) };
        let Some(id) = &conn.generation else {
            return Ok(None);
        };
        let store = self.session_store().ok_or(Code::Unavailable)?;
        let current = store
            .current_generation()
            .await
            .map_err(|_| Code::Unavailable)?;
        // No other call may come by to notice.
        if current.as_ref() != Some(id) {
            self.session_changed(&conn);
        }
        if current.as_ref() != Some(id) || !self.ready_on(&conn) {
            return Ok(None);
        }
        Ok(Some(conn))
    }

    async fn read_on(&self, conn: Arc<Conn>, req: Invoke) -> Result<Invoked, Code> {
        let id = function_id(&self.name, &req.tool);
        let tool = self
            .registry
            .read_tool(&id)
            .await
            .ok_or(Code::ToolRefused)?;
        let Target::Tool { name, app, typed } = tool.target else {
            return Err(Code::ToolRefused);
        };
        let marked = self
            .info
            .lock()
            .unwrap()
            .tools
            .get(&name)
            .and_then(Option::as_ref)
            .is_some_and(|a| a["readOnlyHint"] == true);
        if name != req.tool
            || !marked
            || tool.def.metadata["internal"] == true
            || !self.ready_on(&conn)
        {
            return Err(Code::ToolRefused);
        }
        let declared = tool.def.request_format["properties"]
            .as_object()
            .map(|p| p.keys().cloned().collect())
            .unwrap_or_default();
        let args = strip_args(
            Value::Object(req.arguments.into_iter().collect()),
            &declared,
        );
        let params = CallToolRequestParams::new(name).with_arguments(args);
        let response = timeout(self.timings.call, conn.peer.call_tool_once(params))
            .await
            .map_err(|_| Code::Unavailable)?
            .map_err(|_| Code::Unavailable)?;
        let response = match response {
            CallToolResponse::Complete(result) => result,
            // A bound read never waits for a person.
            CallToolResponse::InputRequired(_) => return Err(Code::ToolRefused),
            _ => return Err(Code::Unavailable),
        };
        let ctx = BlockCtx {
            server: &self.name,
            read_registered: false,
            asked_uri: None,
            many: false,
        };
        let result = tool_result(
            &wire(response),
            &ctx,
            Keep {
                structured: typed || app,
                meta: false,
            },
        )
        .map_err(|_| Code::ToolRefused)?;
        Ok(Invoked { result })
    }
}
