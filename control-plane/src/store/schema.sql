CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE providers (
  namespace TEXT, provider TEXT, worker_id TEXT, instance_id TEXT, instance_started_at INTEGER,
  last_seq INTEGER, manifest TEXT, status TEXT, last_event_at INTEGER, last_snapshot_at INTEGER, error TEXT,
  PRIMARY KEY (namespace, provider));
CREATE TABLE activities (
  id TEXT PRIMARY KEY, provider TEXT, namespace TEXT, kind TEXT, external_id TEXT, instance_id TEXT,
  name TEXT, label TEXT, description TEXT, parent_id TEXT, root_id TEXT,
  project_id TEXT, session_id TEXT, turn_id TEXT, workflow_run_id TEXT, workflow_node_id TEXT,
  owner_type TEXT, owner_id TEXT, management TEXT, priority TEXT, class TEXT,
  desired_state TEXT, observed_state TEXT, health TEXT, reason TEXT,
  capabilities TEXT, process TEXT, local_port_targets TEXT, usage TEXT, attributes TEXT,
  instance_started_at INTEGER, revision INTEGER, cp_rev INTEGER,
  created_at INTEGER, started_at INTEGER, finished_at INTEGER, last_seen_at INTEGER, updated_at INTEGER);
CREATE INDEX activities_active ON activities (observed_state, project_id);
CREATE INDEX activities_parent ON activities (parent_id);
CREATE INDEX activities_root ON activities (root_id);
CREATE INDEX activities_cp_rev ON activities (cp_rev);
CREATE TABLE relations (source_id TEXT, target_id TEXT, relation TEXT, origin TEXT, created_at INTEGER,
  PRIMARY KEY (source_id, target_id, relation));
CREATE INDEX relations_target ON relations (target_id);
CREATE TABLE history (seq INTEGER PRIMARY KEY AUTOINCREMENT, activity_id TEXT, at INTEGER, type TEXT,
  from_value TEXT, to_value TEXT, detail TEXT);
CREATE INDEX history_activity ON history (activity_id, seq);
CREATE TABLE commands (id TEXT PRIMARY KEY, idempotency_key TEXT, origin TEXT, requester TEXT, action TEXT,
  target TEXT, preview TEXT, status TEXT, results TEXT, created_at INTEGER, updated_at INTEGER,
  UNIQUE (origin, idempotency_key));
CREATE TABLE previews (id TEXT PRIMARY KEY, requester TEXT, plan_hash TEXT, body TEXT, created_at INTEGER, expires_at INTEGER);
CREATE TABLE leases (id TEXT PRIMARY KEY, activity_id TEXT, class TEXT, project_id TEXT, priority TEXT,
  state TEXT, position INTEGER, reason TEXT, created_at INTEGER, granted_at INTEGER, released_at INTEGER);
CREATE TABLE attention (id TEXT PRIMARY KEY, activity_id TEXT, source TEXT, kind TEXT, severity TEXT,
  title TEXT, description TEXT, subject TEXT, actions TEXT, state TEXT, created_at INTEGER, resolved_at INTEGER,
  resolved_by TEXT, cp_rev INTEGER);
CREATE TABLE metrics (activity_id TEXT, resolution TEXT, at INTEGER, cpu_permille INTEGER, rss_bytes INTEGER,
  PRIMARY KEY (activity_id, resolution, at));
CREATE TABLE usage_events (activity_id TEXT, project_id TEXT, at INTEGER, input_tokens INTEGER,
  output_tokens INTEGER, cost_microusd INTEGER);
CREATE TABLE remote_commands (id TEXT PRIMARY KEY, kind TEXT, target TEXT, issued_by TEXT, issued_at INTEGER,
  expires_at INTEGER, status TEXT, reason TEXT, received_at INTEGER, finished_at INTEGER);
