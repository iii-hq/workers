# Private mounted publisher contract (Linux)

The store owns mount creation, kernel session/placement evidence and its lifetime. The service never constructs a grant from an existing directory, a helper PID, a mount type, or a reported challenge. `Owner` is the logical-only smoke authority; its memfd identities and its `ReadAttempt` are not inputs to the mounted API.

Integrated Rust seam (visibility `pub(in crate::folder_host)`):

```rust
store::MountedOwner::provision(project: &File) -> io::Result<MountedOwner>;
MountedOwner::placement(&self) -> io::Result<(String, PinId, PinId, NonZeroU64)>;
MountedOwner::enroll(&mut self, run: SealRun, generation: NonZeroU64) -> io::Result<MountedGrant>;
MountedGrant::authorize(&self, attempt: &ReadAttempt) -> io::Result<store::Lease>;
MountedOwner::initiate_revocation(&mut self) -> io::Result<()>;
```

`project` must be an explicitly provisioned, private deployment workspace. Provision only a **new** direct child, never mount over an existing folder. `placement` returns its simple basename, live project/folder identities (`PinId::from_pin`, directories only) and exact expected admission generation. The generation is fixed for this reservation and is echoed in the `ReadOffer`; if internal rotation is used, return the generation that the lease will carry. Capability construction without the kernel/placement proof **must fail**. Neither a caller-supplied pin set nor random regular file pins may instantiate either type. Publisher mutation is private to this owner. No restore may resurrect a grant. Monitor or placement loss must cut the gate for every read and drain the view, even with an idle/open control socket. The child calls `initiate_revocation` and requires a successful result before reporting successful exit; Drop is a fallback, not a positive receipt. Startup and shutdown must be bounded; admission failure must not leave a publisher running.

The service retains the owner across both deployment and the entire one-run lease. It sends placement metadata on a private supervisor pair, receives only the exact reserved run and expected generation, creates its own connected control pair, and calls `authorize` with the subsequently received adapter challenge. The manager trusts its own spawned child PID and private delivery channel, pins its own configured project and named directory, and makes a new `ReadAttempt` after reservation. The provider matches every field except the new challenge against independently owned enrollment, then echoes that exact attempt. `store::Lease::{offer,open_view,revoke}` remains the only read transport. A verified handshake qualifies neither backend. Any divergent store API must be reconciled in the service; never emulate a mounted authority in the client.
