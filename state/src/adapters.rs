//! Storage adapter implementations for the state worker (e.g. in-memory, file-based, Redis).
//!
//! Trait shape from engine/src/workers/state/adapters/mod.rs; kv wraps the
//! ported KvStore; redis is a port of
//! engine/src/workers/state/adapters/redis_adapter.rs (same `state:<scope>`
//! hash keys, same atomic Lua scripts).

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use crate::entries::{EntriesPage, Fit, PageBudget, Selection};
use crate::order::Ordered;
use crate::structs::{StateEntriesResult, StateEntry, StateScope, StateValue};
use crate::update_ops::{MAX_STORED_DEPTH, RESERVED_KEY, check_stored};
use async_trait::async_trait;
use iii_helpers::stream::{StreamSetResult, StreamUpdateResult, UpdateOp};
use iii_sdk::fx::{Connect, Fx};
use redis::{AsyncCommands, Client, RedisError, RedisResult, aio::ConnectionManager};
use serde_json::Value;
use tokio::sync::Mutex;
use tokio::time::timeout;

use crate::config::{StateConfig, broker_address};
use crate::fx::Redis;
use crate::store::KvStore;

const DEFAULT_REDIS_URL: &str = "redis://localhost:6379";
const REDIS_CONNECTION_TIMEOUT: Duration = Duration::from_secs(5);
const REDIS_CAS_MAX_ATTEMPTS: usize = 8;

pub(crate) fn cas_matches(expected: Option<&Value>, current: Option<&Value>) -> bool {
    match (expected, current) {
        (None | Some(Value::Null), None | Some(Value::Null)) => true,
        (Some(want), Some(got)) => want == got,
        _ => false,
    }
}

#[derive(Debug, PartialEq)]
pub enum CompareAndSetOutcome {
    Swapped {
        old_value: Option<Value>,
        order: Option<u64>,
    },
    NotSwapped {
        current: Value,
    },
}

/// Every write gives its change a place among the store's (see
/// [`crate::order`]), taken where the change is made.
#[async_trait]
pub trait StateAdapter: Send + Sync + 'static {
    async fn set(
        &self,
        scope: &str,
        key: &str,
        value: Value,
    ) -> anyhow::Result<Ordered<StreamSetResult>>;
    async fn get(&self, scope: &str, key: &str) -> anyhow::Result<Option<StateValue>>;
    /// Remove a key; what it held when it went, `None` when it was not there.
    async fn delete(&self, scope: &str, key: &str) -> anyhow::Result<Ordered<Option<StateValue>>>;
    async fn update(
        &self,
        scope: &str,
        key: &str,
        ops: Vec<UpdateOp>,
    ) -> anyhow::Result<Ordered<StreamUpdateResult>>;
    /// Swap `scope/key` from `expected` to `value` atomically. `expected:
    /// None` means "expect absent", and `value: None` removes the key. Returns
    /// the observed old value when the swap happened, or the current value when
    /// it did not.
    ///
    /// `get` then `set` from outside cannot express this: two callers reading
    /// the same value both believe they hold it, and both write.
    async fn compare_and_set(
        &self,
        scope: &str,
        key: &str,
        expected: Option<&Value>,
        value: Option<Value>,
    ) -> anyhow::Result<CompareAndSetOutcome>;
    /// Write `scope/key` atomically, only when the scope has no such key. One
    /// that holds `null` is there, which `compare_and_set` takes for absent.
    async fn create(
        &self,
        scope: &str,
        key: &str,
        value: Value,
    ) -> anyhow::Result<CompareAndSetOutcome>;
    /// Remove the keys of `scope` that hold `null`, and say how many they were.
    async fn remove_nulls(&self, scope: &str) -> anyhow::Result<usize>;

    /// Apply one barrier arrival atomically to `scope/key`.
    ///
    /// Not expressible with the `UpdateOp` set (there is no compare-and-set),
    /// and it must not be a get-then-set from outside: two arrivals racing on
    /// the last slot would both see "incomplete" and both answer `allow`.
    /// Adapters implement it with whatever atomicity they actually have.
    async fn barrier_arrive(
        &self,
        scope: &str,
        key: &str,
        cfg: &crate::barrier::BarrierConfig,
        event: &Value,
    ) -> anyhow::Result<crate::barrier::Decision>;
    async fn list(&self, scope: &str) -> anyhow::Result<Vec<StateValue>>;
    async fn list_keys(&self, scope: &str) -> anyhow::Result<Vec<String>>;
    async fn list_groups(&self) -> anyhow::Result<Vec<String>>;
    /// One page of `scope`, in byte order of the keys (see [`crate::entries`]).
    async fn entries(&self, scope: &str, page: &EntriesPage) -> anyhow::Result<StateEntriesResult>;
    /// Every scope that holds a key and how many it holds, in any order.
    async fn scopes(&self) -> anyhow::Result<Vec<StateScope>>;
    /// Only `save_interval_ms` is hot-tunable (kv file_based); default no-op.
    async fn reconfigure(&self, _config: &Value) -> anyhow::Result<()> {
        Ok(())
    }
    /// Persist pending writes now: the worker is stopping, so it waits for a
    /// slow disk only so long. Default no-op — correct for write-through
    /// adapters (redis); kv file_based overrides it.
    async fn flush(&self) -> anyhow::Result<()> {
        Ok(())
    }
    /// Whether what the adapter holds dies with this process, flushed or not.
    fn is_volatile(&self) -> bool;
    /// [`StateAdapter::flush`], and what `scope` holds survives a power loss
    /// when it returns (the `durable: true` path). Default: the plain flush,
    /// correct where the adapter has nothing on this machine's disk.
    async fn flush_durable(&self, _scope: &str) -> anyhow::Result<()> {
        self.flush().await
    }
    async fn destroy(&self) -> anyhow::Result<()>;
}

pub struct KvStoreAdapter {
    storage: KvStore,
}

impl KvStoreAdapter {
    pub fn new(config: Option<Value>) -> Self {
        Self {
            storage: KvStore::new(config),
        }
    }
}

#[async_trait]
impl StateAdapter for KvStoreAdapter {
    async fn set(
        &self,
        scope: &str,
        key: &str,
        value: Value,
    ) -> anyhow::Result<Ordered<StreamSetResult>> {
        check_stored(&value)?;
        self.storage.check_scope(scope).await?;
        Ok(self
            .storage
            .set(scope.to_string(), key.to_string(), value)
            .await)
    }
    async fn get(&self, scope: &str, key: &str) -> anyhow::Result<Option<StateValue>> {
        Ok(self.storage.get(scope.to_string(), key.to_string()).await)
    }
    async fn delete(&self, scope: &str, key: &str) -> anyhow::Result<Ordered<Option<StateValue>>> {
        let removed = self
            .storage
            .remove_shared(scope.to_string(), key.to_string())
            .await;
        Ok(Ordered {
            result: removed.result.map(StateValue),
            order: removed.order,
        })
    }
    async fn update(
        &self,
        scope: &str,
        key: &str,
        ops: Vec<UpdateOp>,
    ) -> anyhow::Result<Ordered<StreamUpdateResult>> {
        self.storage.check_scope(scope).await?;
        self.storage
            .update(scope.to_string(), key.to_string(), ops)
            .await
    }
    async fn compare_and_set(
        &self,
        scope: &str,
        key: &str,
        expected: Option<&Value>,
        value: Option<Value>,
    ) -> anyhow::Result<CompareAndSetOutcome> {
        if let Some(value) = &value {
            check_stored(value)?;
            self.storage.check_scope(scope).await?;
        }
        Ok(self
            .storage
            .compare_and_set(scope.to_string(), key.to_string(), expected, value)
            .await)
    }
    async fn create(
        &self,
        scope: &str,
        key: &str,
        value: Value,
    ) -> anyhow::Result<CompareAndSetOutcome> {
        check_stored(&value)?;
        self.storage.check_scope(scope).await?;
        Ok(self
            .storage
            .create(scope.to_string(), key.to_string(), value)
            .await)
    }
    async fn remove_nulls(&self, scope: &str) -> anyhow::Result<usize> {
        Ok(self.storage.remove_nulls(scope).await)
    }

    async fn barrier_arrive(
        &self,
        scope: &str,
        key: &str,
        cfg: &crate::barrier::BarrierConfig,
        event: &Value,
    ) -> anyhow::Result<crate::barrier::Decision> {
        self.storage
            .barrier_arrive(scope.to_string(), key.to_string(), cfg, event)
            .await
            .map_err(|e| anyhow::anyhow!(e))
    }
    async fn list(&self, scope: &str) -> anyhow::Result<Vec<StateValue>> {
        Ok(self.storage.list(scope.to_string()).await)
    }
    async fn list_keys(&self, scope: &str) -> anyhow::Result<Vec<String>> {
        Ok(self.storage.list_keys(scope.to_string()).await)
    }
    async fn list_groups(&self) -> anyhow::Result<Vec<String>> {
        Ok(self.storage.list_groups().await)
    }
    async fn entries(&self, scope: &str, page: &EntriesPage) -> anyhow::Result<StateEntriesResult> {
        self.storage.entries(scope, page).await
    }
    async fn scopes(&self) -> anyhow::Result<Vec<StateScope>> {
        Ok(self.storage.scopes().await)
    }
    async fn reconfigure(&self, config: &Value) -> anyhow::Result<()> {
        self.storage.reconfigure(config);
        Ok(())
    }
    async fn flush(&self) -> anyhow::Result<()> {
        self.storage.flush_to_stop().await
    }
    async fn flush_durable(&self, scope: &str) -> anyhow::Result<()> {
        self.storage.flush_durable(scope).await
    }
    fn is_volatile(&self) -> bool {
        self.storage.is_volatile()
    }
    async fn destroy(&self) -> anyhow::Result<()> {
        Ok(())
    }
}

// Validation bounds mirrored from `engine/src/update_ops.rs`. If you
// change one side, change both.
//   MAX_PATH_DEPTH    = 32
//   MAX_SEGMENT_BYTES = 256
//   MAX_VALUE_DEPTH   = 16
//   MAX_VALUE_KEYS    = 1024
// Prototype-pollution sinks: __proto__, constructor, prototype.
const JSON_UPDATE_SCRIPT: &str = r#"
    local json_decode = cjson.decode
    local json_encode = cjson.encode

    local MAX_PATH_DEPTH = 32
    local MAX_SEGMENT_BYTES = 256
    local MAX_VALUE_DEPTH = 16
    local MAX_VALUE_KEYS = 1024
    local PROTO = { __proto__ = true, constructor = true, prototype = true }
    local DOC_URL = 'https://workers.iii.dev/workers/iii-state#error-codes'

    local key = KEYS[1]
    local field = ARGV[1]
    local ops_json = ARGV[2]
    local MAX_STORED_DEPTH = tonumber(ARGV[3])
    local RESERVED_KEY = ARGV[4]

    local old_value_str = redis.call('HGET', key, field)
    local old_value = {}
    if old_value_str then
        local ok, decoded = pcall(json_decode, old_value_str)
        if ok then
            old_value = decoded
        else
            return {'false', 'failed to decode existing JSON: ' .. tostring(decoded)}
        end
    end

    local ops = json_decode(ops_json)
    local current = json_decode(json_encode(old_value))
    local using_missing_default = old_value_str == nil
    local errors = {}

    -- get_path for legacy non-merge ops: collapses anything to a single
    -- first-level key for backward compat.
    local function get_path(path)
        if path == nil then return nil end
        if type(path) == 'string' then return path end
        if type(path) == 'table' then
            if path[1] then return path[1] end
            if path['0'] then return path['0'] end
        end
        return path
    end

    -- merge_path_segments: returns a Lua array of literal segments, or
    -- empty array meaning "root merge".
    local function merge_path_segments(path)
        if path == nil then return {} end
        if type(path) == 'string' then
            if path == '' then return {} end
            return { path }
        end
        if type(path) == 'table' then
            local out = {}
            for i, seg in ipairs(path) do
                out[i] = seg
            end
            return out
        end
        return {}
    end

    local function push_error(op_index, code, message)
        errors[#errors + 1] = {
            op_index = op_index,
            code = code,
            message = message,
            doc_url = DOC_URL,
        }
    end

    local function path_error_code(op_name, reason)
        return op_name .. '.path.' .. reason
    end

    local function json_type_name(value)
        if value == cjson.null then return 'null' end
        local value_type = type(value)
        if value_type == 'boolean' then return 'boolean' end
        if value_type == 'number' then return 'number' end
        if value_type == 'string' then return 'string' end
        if value_type == 'table' then
            if value[1] ~= nil then return 'array' end
            return 'object'
        end
        return value_type
    end

    local function path_label(path)
        if path == nil or path == '' then return 'root' end
        return path
    end

    -- Bracket-notation label for nested-segment paths. Mirrors the Rust
    -- helper `path_label_segments` in `engine/src/update_ops.rs` so the
    -- error messages produced by the two adapters match byte-for-byte.
    local function path_label_segments(segments)
        if segments == nil or #segments == 0 then return 'root' end
        return '[' .. table.concat(segments, ', ') .. ']'
    end

    local function field_path_segments(path)
        if path == nil or path == '' then return {} end
        return { path }
    end

    local function json_depth(value)
        if type(value) ~= 'table' then return 0 end
        local max = 0
        for _, v in pairs(value) do
            local d = json_depth(v)
            if d > max then max = d end
        end
        return 1 + max
    end

    local function validate_op_path(op_name, op_index, segments)
        if #segments > MAX_PATH_DEPTH then
            push_error(op_index, path_error_code(op_name, 'too_deep'),
                'Path depth ' .. #segments .. ' exceeds maximum of ' .. MAX_PATH_DEPTH)
            return false
        end
        for _, seg in ipairs(segments) do
            if type(seg) ~= 'string' or seg == '' then
                push_error(op_index, path_error_code(op_name, 'empty_segment'),
                    'Path contains an empty or non-string segment')
                return false
            end
            if #seg > MAX_SEGMENT_BYTES then
                push_error(op_index, path_error_code(op_name, 'segment_too_long'),
                    'Path segment of ' .. #seg .. ' bytes exceeds maximum of ' .. MAX_SEGMENT_BYTES)
                return false
            end
            if PROTO[seg] then
                push_error(op_index, path_error_code(op_name, 'proto_polluted'),
                    "Path segment '" .. seg .. "' is not allowed (prototype pollution).")
                return false
            end
        end
        return true
    end

    local function validate_merge_path(op_index, segments)
        return validate_op_path('merge', op_index, segments)
    end

    local function validate_merge_value(op_index, value)
        if type(value) ~= 'table' or value == cjson.null then
            push_error(op_index, 'merge.value.not_an_object',
                'Merge value must be a JSON object')
            return false
        end
        local key_count = 0
        for k, _ in pairs(value) do
            -- JSON arrays land as Lua arrays with numeric keys; reject.
            if type(k) ~= 'string' then
                push_error(op_index, 'merge.value.not_an_object',
                    'Merge value must be a JSON object')
                return false
            end
            if PROTO[k] then
                push_error(op_index, 'merge.value.proto_polluted',
                    'Merge value top-level key "' .. k .. '" is a prototype-pollution sink')
                return false
            end
            key_count = key_count + 1
            if key_count > MAX_VALUE_KEYS then
                push_error(op_index, 'merge.value.too_many_keys',
                    'Merge value has more than ' .. MAX_VALUE_KEYS .. ' top-level keys')
                return false
            end
        end
        if json_depth(value) > MAX_VALUE_DEPTH then
            push_error(op_index, 'merge.value.too_deep',
                'Merge value JSON nesting depth exceeds maximum of ' .. MAX_VALUE_DEPTH)
            return false
        end
        return true
    end

    -- "Object shape" check used at the IMP-003 root gate and inside
    -- `walk_or_create` to decide whether to walk into a node or replace
    -- it. Mirrors `json_type_name`'s convention (`value[1] ~= nil`
    -- means array, otherwise object) so empty Lua tables count as
    -- objects here. Aligns the Lua walk with the Rust path, which uses
    -- `matches!(v, Value::Object(_))` and replaces non-object
    -- intermediates (including arrays) with `Value::Object(Map::new())`.
    --
    -- Defined before `walk_or_create` (and other consumers) so the
    -- closure resolves it as an upvalue rather than a missing global.
    local function is_object_shape(value)
        if type(value) ~= 'table' or value == cjson.null then
            return false
        end
        return value[1] == nil
    end

    -- Walk segments inside `root`, replacing any non-object intermediate
    -- (null, scalar, OR array) with a fresh empty object. Mirrors the
    -- Rust `walk_or_create` (engine/src/update_ops.rs) which calls
    -- `*entry = Value::Object(Map::new())` whenever the intermediate is
    -- not already a `Value::Object(_)`. Without the array branch, Lua
    -- would walk into an existing array intermediate and produce a
    -- corrupted mixed-key form like `{1=1, 2=2, b=[42]}` for state
    -- `{"a": [1,2,3]}` + nested append `["a","b"]`.
    local function walk_or_create(root, segments)
        if not is_object_shape(root) then
            return nil  -- caller normalises root before invoking
        end
        local node = root
        for _, seg in ipairs(segments) do
            local next_node = node[seg]
            if not is_object_shape(next_node) then
                next_node = {}
                node[seg] = next_node
            end
            node = next_node
        end
        return node
    end

    local function initial_append_value(value)
        if type(value) == 'string' then
            return value
        end
        return {value}
    end

    -- Used by `append_to_target` to decide whether an existing leaf is
    -- appendable as an array. cjson loses the empty-`[]` vs empty-`{}`
    -- distinction across the encode/decode roundtrip (both materialise
    -- as a `{}` Lua table; Redis cjson does not expose `array_mt`), so
    -- this heuristic accepts empty tables as arrays. That matches the
    -- common case where users append into a freshly-stored `[]` leaf
    -- (e.g. `{"buffer": []}` + `append("buffer", x)`); the dual case
    -- where the leaf is stored as `{}` is documented as a known
    -- limitation of the Lua path. The IMP-003 root gate and
    -- `walk_or_create` use `is_object_shape` instead, so empty-document
    -- nested append still works.
    local function is_array(value)
        if type(value) ~= 'table' then
            return false
        end
        local max = 0
        local count = 0
        for k, _ in pairs(value) do
            if type(k) ~= 'number' or k < 1 or math.floor(k) ~= k then
                return false
            end
            if k > max then
                max = k
            end
            count = count + 1
        end
        return count == max
    end

    local function append_to_target(target, value, path, op_index)
        if target == nil or target == cjson.null then
            return true, initial_append_value(value)
        end
        if type(target) == 'string' then
            if type(value) == 'string' then
                return true, target .. value
            end
            push_error(op_index, 'append.type_mismatch',
                "Expected string append value at path '" .. path_label(path) .. "', got " .. json_type_name(value) .. ".")
            return false, target
        end
        if is_array(target) then
            table.insert(target, value)
            return true, target
        end
        push_error(op_index, 'append.type_mismatch',
            "Cannot append at path '" .. path_label(path) .. "': target is " .. json_type_name(target) .. ", expected array, string, null, or missing field.")
        return false, target
    end

    for op_index, op in ipairs(ops) do
        -- ipairs yields 1-based; mirror the engine's 0-based op_index.
        local zero_index = op_index - 1
        if op.type == 'set' then
            local path = get_path(op.path)
            if validate_op_path('set', zero_index, field_path_segments(path)) then
              if (path == '' or path == nil) and op.value ~= nil then
                current = op.value
                using_missing_default = false
              elseif type(current) == 'table' and current ~= cjson.null then
                if op.value == nil then
                    current[path] = cjson.null
                else
                    current[path] = op.value
                end
                using_missing_default = false
              else
                push_error(zero_index, 'set.target_not_object',
                    "Cannot set at path '" .. path_label(path) .. "': target is " .. json_type_name(current) .. ", expected object.")
              end
            end
        elseif op.type == 'merge' then
            local segments = merge_path_segments(op.path)
            if validate_merge_path(zero_index, segments) and
               validate_merge_value(zero_index, op.value) then
                if #segments == 0 then
                    -- Root merge — preserve existing semantics.
                    if type(current) == 'table' and current ~= cjson.null then
                        for k, v in pairs(op.value) do
                            current[k] = v
                        end
                        using_missing_default = false
                    end
                else
                    if type(current) ~= 'table' or current == cjson.null then
                        current = {}
                    end
                    local target = walk_or_create(current, segments)
                    if target ~= nil then
                        for k, v in pairs(op.value) do
                            target[k] = v
                        end
                        using_missing_default = false
                    end
                end
            end
        elseif op.type == 'increment' then
            local path = get_path(op.path)
            if validate_op_path('increment', zero_index, field_path_segments(path)) then
              if path == '' or path == nil then
                if using_missing_default then
                    current = op.by
                    using_missing_default = false
                elseif type(current) == 'number' then
                    current = current + op.by
                    using_missing_default = false
                else
                    push_error(zero_index, 'increment.not_number',
                        "Expected number at path '" .. path_label(path) .. "', got " .. json_type_name(current) .. ".")
                end
              elseif type(current) == 'table' and current ~= cjson.null then
                local val = current[path]
                if val == nil then
                    current[path] = op.by
                    using_missing_default = false
                elseif type(val) == 'number' then
                    current[path] = val + op.by
                    using_missing_default = false
                else
                    push_error(zero_index, 'increment.not_number',
                        "Expected number at path '" .. path_label(path) .. "', got " .. json_type_name(val) .. ".")
                end
              else
                push_error(zero_index, 'increment.target_not_object',
                    "Cannot increment at path '" .. path_label(path) .. "': target is " .. json_type_name(current) .. ", expected object.")
              end
            end
        elseif op.type == 'decrement' then
            local path = get_path(op.path)
            if validate_op_path('decrement', zero_index, field_path_segments(path)) then
              if path == '' or path == nil then
                if using_missing_default then
                    current = -op.by
                    using_missing_default = false
                elseif type(current) == 'number' then
                    current = current - op.by
                    using_missing_default = false
                else
                    push_error(zero_index, 'decrement.not_number',
                        "Expected number at path '" .. path_label(path) .. "', got " .. json_type_name(current) .. ".")
                end
              elseif type(current) == 'table' and current ~= cjson.null then
                local val = current[path]
                if val == nil then
                    current[path] = -op.by
                    using_missing_default = false
                elseif type(val) == 'number' then
                    current[path] = val - op.by
                    using_missing_default = false
                else
                    push_error(zero_index, 'decrement.not_number',
                        "Expected number at path '" .. path_label(path) .. "', got " .. json_type_name(val) .. ".")
                end
              else
                push_error(zero_index, 'decrement.target_not_object',
                    "Cannot decrement at path '" .. path_label(path) .. "': target is " .. json_type_name(current) .. ", expected object.")
              end
            end
        elseif op.type == 'append' then
            -- Validation order is load-bearing (mirror of update_ops.rs):
            --   1. validate_op_path  (bounds + proto-pollution)
            --   2. root-is-object    (before walk_or_create can mutate)
            --   3. walk_or_create    (nested only)
            --   4. leaf-type matrix  (FR-11)
            local segments = merge_path_segments(op.path)
            if validate_op_path('append', zero_index, segments) then
              if #segments == 0 then
                -- Root append: legacy semantics preserved.
                local target_root = using_missing_default and cjson.null or current
                local changed, next_value = append_to_target(target_root, op.value, 'root', zero_index)
                if changed then
                    current = next_value
                    using_missing_default = false
                end
              elseif not is_object_shape(current) then
                -- Non-empty path requires object root (IMP-003). Empty
                -- Lua tables count as objects per `is_object_shape`, so
                -- empty-document nested append succeeds (matching the
                -- Rust path's `Value::Object({})` initialization).
                push_error(zero_index, 'append.target_not_object',
                    "Cannot append at path '" .. path_label_segments(segments) .. "': target is " .. json_type_name(current) .. ", expected object.")
              elseif #segments == 1 then
                -- Single-segment path: back-compat with the legacy
                -- single-string `FieldPath` semantics — `initial_append_value`
                -- keeps the string-concat tier for missing leaves.
                local leaf_key = segments[1]
                local existing_val = current[leaf_key]
                if existing_val ~= nil and existing_val ~= cjson.null then
                    local changed, next_value = append_to_target(existing_val, op.value, leaf_key, zero_index)
                    if changed then
                        current[leaf_key] = next_value
                    end
                else
                    current[leaf_key] = initial_append_value(op.value)
                end
                using_missing_default = false
              else
                -- Nested path: walk parent (creating intermediates), then
                -- operate on the leaf key. FR-11 nested-path rule: missing
                -- leaf is ALWAYS an array (no string-concat tier).
                local parent_segments = {}
                for i = 1, #segments - 1 do
                    parent_segments[i] = segments[i]
                end
                local leaf_key = segments[#segments]
                local parent_map = walk_or_create(current, parent_segments)
                if parent_map ~= nil then
                    local existing_val = parent_map[leaf_key]
                    if existing_val ~= nil and existing_val ~= cjson.null then
                        local changed, next_value = append_to_target(existing_val, op.value, leaf_key, zero_index)
                        if changed then
                            parent_map[leaf_key] = next_value
                        end
                    else
                        -- FR-11: nested-path missing leaf is always an array.
                        parent_map[leaf_key] = { op.value }
                    end
                    using_missing_default = false
                end
              end
            end
        elseif op.type == 'remove' then
            local path = get_path(op.path)
            if validate_op_path('remove', zero_index, field_path_segments(path)) then
              if path == '' or path == nil then
                current = cjson.null
                using_missing_default = false
              elseif type(current) == 'table' and current ~= cjson.null then
                current[path] = nil
                using_missing_default = false
              else
                push_error(zero_index, 'remove.target_not_object',
                    "Cannot remove at path '" .. path_label(path) .. "': target is " .. json_type_name(current) .. ", expected object.")
              end
            end
        end
    end

    -- The rule of `check_stored` in update_ops.rs. No depth: the reserved key.
    local function checked_depth(value)
        if type(value) ~= 'table' then return 0 end
        local inside = 0
        for k, v in pairs(value) do
            local depth = k ~= RESERVED_KEY and checked_depth(v)
            if not depth then return nil end
            if depth > inside then inside = depth end
        end
        return 1 + inside
    end
    local depth = checked_depth(current)
    if not depth then
        return {'false', 'the key `' .. RESERVED_KEY .. '` is reserved'}
    end
    if depth > MAX_STORED_DEPTH then
        return {'false', 'value is nested ' .. depth .. ' levels deep; state stores at most ' .. MAX_STORED_DEPTH}
    end

    local new_value_str = json_encode(current)
    redis.call('HSET', key, field, new_value_str)

    -- Return tuple shape:
    --   {'true', old_value_str, new_value_str, errors_json, clock}
    -- errors_json is '' when no errors occurred.
    return {
        'true',
        old_value_str or '',
        new_value_str,
        #errors > 0 and json_encode(errors) or '',
        place(),
    }
"#;

/// Where the last place given to a change is kept, on the server: the same
/// for every worker on it, and replicated with the writes.
pub const ORDER_KEY: &str = "iii-state:order";

/// Goes before every script that writes. `place()` gives the change just
/// made its place: the server's time in microseconds, or one more than the
/// last place when that is later, since a clock may go back. Called after the
/// write: a server older than 5 refuses a write that follows `TIME`. Never a
/// reason to fail one: `''` when this Redis user may not run `TIME` or touch
/// [`ORDER_KEY`]. That key is reached by name, not among the script's keys: the
/// server refuses a whole script one of whose keys a user may not touch, and a
/// user limited to the scopes' keys would have every write refused.
static PLACE: LazyLock<String> = LazyLock::new(|| {
    format!(
        r#"
    local function place()
        local now = redis.pcall('TIME')
        if now.err then return '' end
        local at = tonumber(now[1]) * 1000000 + tonumber(now[2])
        local last = redis.pcall('GET', '{ORDER_KEY}')
        if type(last) == 'table' then return '' end
        last = last and tonumber(last)
        if last and last >= at then at = last + 1 end
        local kept = redis.pcall('SET', '{ORDER_KEY}', string.format('%.0f', at))
        if kept.err then return '' end
        return string.format('%.0f', at)
    end
"#
    )
});

/// A script that writes, with [`PLACE`] before it.
fn write_script(body: &str) -> redis::Script {
    redis::Script::new(&format!("{}{body}", *PLACE))
}

/// The place of a read about to begin: the last one given, as every change up
/// to it is made already and the next one gets more. `''` when this Redis user
/// may not run `TIME` (its changes have no place either) or read the key.
static READ_PLACE: LazyLock<redis::Script> = LazyLock::new(|| {
    redis::Script::new(&format!(
        r#"
        if redis.pcall('TIME').err then return '' end
        local last = redis.pcall('GET', '{ORDER_KEY}')
        if type(last) == 'table' then return '' end
        return last or '0'
        "#
    ))
});

static SET: LazyLock<redis::Script> = LazyLock::new(|| {
    write_script(
        r#"
        local old_value = redis.call('HGET', KEYS[1], ARGV[1])
        redis.call('HSET', KEYS[1], ARGV[1], ARGV[2])
        return {old_value, place()}
        "#,
    )
});

/// The value that is there, or nothing and the place of the new one.
static CREATE: LazyLock<redis::Script> = LazyLock::new(|| {
    write_script(
        r#"
        if redis.call('HSETNX', KEYS[1], ARGV[1], ARGV[2]) == 0 then
            return {redis.call('HGET', KEYS[1], ARGV[1]), ''}
        end
        return {false, place()}
        "#,
    )
});

static DELETE: LazyLock<redis::Script> = LazyLock::new(|| {
    write_script(
        r#"
        local old_value = redis.call('HGET', KEYS[1], ARGV[1])
        redis.call('HDEL', KEYS[1], ARGV[1])
        return {old_value, place()}
        "#,
    )
});

static UPDATE: LazyLock<redis::Script> = LazyLock::new(|| write_script(JSON_UPDATE_SCRIPT));

/// The write of a compare-and-set, sent whole inside its `MULTI`.
static SWAP: LazyLock<String> = LazyLock::new(|| {
    format!(
        r#"{}
        if ARGV[2] then
            redis.call('HSET', KEYS[1], ARGV[1], ARGV[2])
        else
            redis.call('HDEL', KEYS[1], ARGV[1])
        end
        return place()
        "#,
        *PLACE
    )
});

/// Only a value as long as `null` is read, so a large one costs nothing.
static REMOVE_NULLS: LazyLock<redis::Script> = LazyLock::new(|| {
    redis::Script::new(
        r#"
        local removed = 0
        for _, field in ipairs(ARGV) do
            if redis.call('HSTRLEN', KEYS[1], field) == 4
                and redis.call('HGET', KEYS[1], field) == 'null' then
                removed = removed + redis.call('HDEL', KEYS[1], field)
            end
        end
        return removed
        "#,
    )
});
/// Keys gone over in one run of [`REMOVE_NULLS`]: nothing else runs on the
/// server meanwhile.
const REMOVE_NULLS_STEP: usize = 500;

/// Evaluate `$call` (an awaited Redis call), and once more when its error
/// passes `$retry_on`.
///
/// A Redis restart (node drain, upgrade, OOM kill) closes every client
/// socket. `ConnectionManager` only finds out when the next command hits the
/// dead socket: it starts reconnecting but still fails that command with an
/// I/O error ("broken pipe"). The second attempt waits for the new connection.
///
/// Only for reads and for `PING` (see `ready`). A dropped connection does not
/// say whether the command reached the server: an EOF or a reset can come after
/// the server ran it. A write sent twice would report a wrong old value, or undo
/// what another writer did in between, so writes are never sent twice.
macro_rules! retry_once {
    ($retry_on:expr, $call:expr) => {
        match $call {
            Err(error) if $retry_on(&error) => {
                tracing::warn!(%error, "Redis connection lost; retrying on a new connection");
                $call
            }
            result => result,
        }
    };
}

pub struct RedisAdapter {
    publisher: Arc<Mutex<ConnectionManager>>,
}

/// A connection the server dropped (a restart, an idle timeout), the one case
/// a command is sent again (see `retry_once!`). Not a refused connection: the
/// manager returns it when its reconnect backoff failed, and a second round
/// would double the wait while every caller queues on the lock. Ceiling: after
/// an outage longer than that backoff (about 6 to 12 s), the manager hands the
/// next call its cached refusal, so the first call after Redis is back fails
/// once; retrying refusals too would fix that at the cost of the double wait.
fn dropped(error: &RedisError) -> bool {
    error.is_connection_dropped() && !error.is_connection_refusal()
}

/// Before a write: a `PING`, sent again once if the connection was dropped. It
/// takes the hit of a socket a Redis restart left dead, so the write that
/// follows goes once, on a live connection. A connection that drops between the
/// two fails the write, which is not retried (see `retry_once!`). Only an I/O
/// error stops the write: any answer from the server, even an error (an ACL
/// without `ping`, a renamed command), proves the socket is alive.
async fn ready(conn: &mut ConnectionManager) -> anyhow::Result<()> {
    match retry_once!(
        dropped,
        redis::cmd("PING").query_async::<()>(&mut *conn).await
    ) {
        Err(error) if error.is_io_error() => Err(anyhow::anyhow!(
            "Redis did not answer, nothing was written: {error}"
        )),
        _ => Ok(()),
    }
}

/// The name of every `state:<scope>` hash, repeated when `SCAN` repeats it.
async fn scan_scopes(conn: &mut ConnectionManager) -> RedisResult<Vec<String>> {
    let mut cursor = 0u64;
    let mut scopes = Vec::new();
    loop {
        let (next, keys): (u64, Vec<String>) = redis::cmd("SCAN")
            .arg(cursor)
            .arg("MATCH")
            .arg("state:*")
            .arg("COUNT")
            .arg(100)
            .query_async(&mut *conn)
            .await?;
        scopes.extend(
            keys.iter()
                .filter_map(|key| key.strip_prefix("state:"))
                .map(str::to_owned),
        );
        cursor = next;
        if cursor == 0 {
            return Ok(scopes);
        }
    }
}

impl RedisAdapter {
    pub async fn new(redis_url: String) -> anyhow::Result<Self> {
        let client = Client::open(redis_url.as_str())?;
        let manager = timeout(REDIS_CONNECTION_TIMEOUT, client.get_connection_manager())
            .await
            .fx::<Connect<Redis>>()
            .map_err(|_| {
                anyhow::anyhow!(
                    "Redis connection timed out after {:?}. Please ensure Redis is running at: {}",
                    REDIS_CONNECTION_TIMEOUT,
                    broker_address(&redis_url)
                )
            })?
            .map_err(|e| {
                let address = broker_address(&redis_url);
                anyhow::anyhow!("Failed to connect to Redis at {address}: {e}")
            })?;

        let publisher = Arc::new(Mutex::new(manager));
        Ok(Self { publisher })
    }

    /// The place of a read about to begin (see [`READ_PLACE`]).
    async fn read_place(&self, conn: &mut ConnectionManager) -> Option<u64> {
        let told: String = retry_once!(dropped, READ_PLACE.invoke_async(&mut *conn).await).ok()?;
        place(&told)
    }
}

/// The place a script told (see [`PLACE`]): kept on the server, so the places
/// of every worker on it grow whatever its clock does. A failover to a replica
/// that missed writes goes back to the last place it has.
fn place(told: &str) -> Option<u64> {
    told.parse().ok()
}

/// What the size of a key's value says of it.
#[derive(Debug, PartialEq)]
enum Measured {
    Fits,
    /// Too large to send: this many bytes.
    Omitted(usize),
    /// Deleted since the keys were read.
    Gone,
}

/// The keys of a page as far as their values fit, by the size of each, and
/// whether one that did not ended it.
fn measured<'a>(keys: impl Iterator<Item = (&'a str, usize)>) -> (Vec<(&'a str, Measured)>, bool) {
    let mut budget = PageBudget::default();
    let mut wanted = Vec::new();
    for (key, bytes) in keys {
        // No value is empty text: a key that measures nothing is not there.
        let value = if bytes == 0 {
            Measured::Gone
        } else {
            match budget.fit(key, bytes) {
                Fit::Send => Measured::Fits,
                Fit::Omit => Measured::Omitted(bytes),
                Fit::Cut => return (wanted, true),
            }
        };
        wanted.push((key, value));
    }
    (wanted, false)
}

/// The entries of a page and its cursor. `values` are those of the keys that
/// fit, read after they were measured: another worker may have written a larger
/// one since, so what is sent is measured again. `more`: keys follow these.
fn page_of(
    wanted: Vec<(&str, Measured)>,
    values: Vec<Option<String>>,
    mut more: bool,
) -> anyhow::Result<(Vec<StateEntry>, Option<String>)> {
    let mut budget = PageBudget::default();
    let mut values = values.into_iter();
    let mut entries = Vec::with_capacity(wanted.len());
    // The last key the page got to, also one that is gone: the next page
    // starts after it, and has the first one that did not fit.
    let mut last = None;
    for (key, value) in wanted {
        let encoded = match value {
            Measured::Fits => values.next().flatten(),
            _ => None,
        };
        let bytes = match (&encoded, value) {
            (Some(encoded), _) => encoded.len(),
            (None, Measured::Omitted(bytes)) => bytes,
            (None, _) => {
                last = Some(key);
                continue;
            }
        };
        let (value, omitted_bytes) = match (budget.fit(key, bytes), encoded) {
            (Fit::Cut, _) => {
                more = true;
                break;
            }
            (Fit::Send, Some(encoded)) => {
                let value = serde_json::from_str(&encoded).map_err(|e| {
                    anyhow::anyhow!("Failed to deserialize the value of `{key}`: {e}")
                })?;
                (value, None)
            }
            _ => (Value::Null, Some(bytes as u64)),
        };
        entries.push(StateEntry {
            key: key.to_owned(),
            value: StateValue::from(value),
            omitted_bytes,
        });
        last = Some(key);
    }
    Ok((entries, last.filter(|_| more).map(str::to_owned)))
}

/// What a script read of a key before it wrote over it.
fn old_value(encoded: Option<String>) -> Option<Value> {
    encoded.map(|s| serde_json::from_str(&s).unwrap_or(Value::Null))
}

#[async_trait]
impl StateAdapter for RedisAdapter {
    /// Compare parsed JSON values, then commit only if the watched scope has
    /// not changed. This gives Redis the same semantic equality as the KV
    /// adapter instead of depending on object-key serialization order.
    async fn compare_and_set(
        &self,
        scope: &str,
        key: &str,
        expected: Option<&Value>,
        value: Option<Value>,
    ) -> anyhow::Result<CompareAndSetOutcome> {
        let scope_key = format!("state:{}", scope);
        let mut write = redis::cmd("EVAL");
        write.arg(SWAP.as_str()).arg(1).arg(&scope_key).arg(key);
        if let Some(value) = &value {
            check_stored(value)?;
            let next = serde_json::to_string(value)
                .map_err(|e| anyhow::anyhow!("Failed to serialize value: {}", e))?;
            write.arg(next);
        }

        // ponytail: WATCH is scope-wide and retries are capped at 8; use
        // per-field version keys if unrelated writes cause contention.
        for _ in 0..REDIS_CAS_MAX_ATTEMPTS {
            let mut conn = self.publisher.lock().await;
            // WATCH lives on the connection, so a retry must WATCH again.
            let read: RedisResult<Option<String>> = retry_once!(
                dropped,
                async {
                    redis::cmd("WATCH")
                        .arg(&scope_key)
                        .query_async::<()>(&mut *conn)
                        .await?;
                    conn.hget(&scope_key, key).await
                }
                .await
            );
            let encoded = match read {
                Ok(encoded) => encoded,
                Err(error) => {
                    let _ = redis::cmd("UNWATCH").query_async::<()>(&mut *conn).await;
                    return Err(anyhow::anyhow!("Failed to read Redis CAS value: {error}"));
                }
            };
            let current = match encoded.as_deref().map(serde_json::from_str).transpose() {
                Ok(current) => current,
                Err(error) => {
                    let _ = redis::cmd("UNWATCH").query_async::<()>(&mut *conn).await;
                    return Err(anyhow::anyhow!("Failed to parse Redis CAS value: {error}"));
                }
            };

            if !cas_matches(expected, current.as_ref()) {
                redis::cmd("UNWATCH")
                    .query_async::<()>(&mut *conn)
                    .await
                    .map_err(|e| anyhow::anyhow!("Failed to unwatch Redis CAS value: {e}"))?;
                return Ok(CompareAndSetOutcome::NotSwapped {
                    current: current.unwrap_or(Value::Null),
                });
            }

            // Not retried: a lost EXEC reply may hide our own commit, and the
            // retry would then report our write as someone else's.
            let committed: Option<(String,)> = redis::pipe()
                .atomic()
                .add_command(write.clone())
                .query_async(&mut *conn)
                .await
                .map_err(|e| anyhow::anyhow!("Failed to compare-and-set value in Redis: {e}"))?;
            if let Some((clock,)) = committed {
                return Ok(CompareAndSetOutcome::Swapped {
                    old_value: current,
                    order: place(&clock),
                });
            }
        }
        anyhow::bail!(
            "Failed to compare-and-set value in Redis after {REDIS_CAS_MAX_ATTEMPTS} attempts"
        )
    }

    async fn create(
        &self,
        scope: &str,
        key: &str,
        value: Value,
    ) -> anyhow::Result<CompareAndSetOutcome> {
        check_stored(&value)?;
        let encoded = serde_json::to_string(&value)
            .map_err(|e| anyhow::anyhow!("Failed to serialize value: {}", e))?;
        let mut conn = self.publisher.lock().await;
        ready(&mut conn).await?;
        let (there, clock): (Option<String>, String) = CREATE
            .key(format!("state:{scope}"))
            .arg(key)
            .arg(encoded)
            .invoke_async(&mut *conn)
            .await
            .map_err(|e| anyhow::anyhow!("Failed to create value in Redis: {}", e))?;
        Ok(match old_value(there) {
            Some(current) => CompareAndSetOutcome::NotSwapped { current },
            None => CompareAndSetOutcome::Swapped {
                old_value: None,
                order: place(&clock),
            },
        })
    }

    /// Checked and removed in one script, so a key written in between stays;
    /// in steps, so that a wide scope does not hold the server.
    async fn remove_nulls(&self, scope: &str) -> anyhow::Result<usize> {
        let failed = |e| anyhow::anyhow!("Failed to remove the nulls of a scope from Redis: {e}");
        let scope_key = format!("state:{scope}");
        let mut removed = 0;
        for step in self.list_keys(scope).await?.chunks(REMOVE_NULLS_STEP) {
            let mut conn = self.publisher.lock().await;
            ready(&mut conn).await?;
            let gone: usize = REMOVE_NULLS
                .key(&scope_key)
                .arg(step)
                .invoke_async(&mut *conn)
                .await
                .map_err(failed)?;
            removed += gone;
        }
        Ok(removed)
    }

    /// Redis has the atomicity for this (a Lua script over the hash field),
    /// but the decision logic lives in Rust and porting it to Lua would mean
    /// maintaining the same rules twice — the kind of divergence that shows up
    /// as "the barrier behaves differently in prod". Refuse clearly instead;
    /// the port is a bounded task if a redis-backed deployment needs it.
    async fn barrier_arrive(
        &self,
        _scope: &str,
        _key: &str,
        cfg: &crate::barrier::BarrierConfig,
        _event: &Value,
    ) -> anyhow::Result<crate::barrier::Decision> {
        anyhow::bail!(
            "barrier `{}` needs the kv adapter: the redis adapter has no atomic \
             read-modify-write for it yet, and a non-atomic one would let two arrivals \
             both complete the same barrier",
            cfg.id
        )
    }

    async fn set(
        &self,
        scope: &str,
        key: &str,
        value: Value,
    ) -> anyhow::Result<Ordered<StreamSetResult>> {
        check_stored(&value)?;
        let scope_key: String = format!("state:{}", scope);
        let mut conn = self.publisher.lock().await;
        let serialized = serde_json::to_string(&value)
            .map_err(|e| anyhow::anyhow!("Failed to serialize value: {}", e))?;

        ready(&mut conn).await?;
        let (old, clock): (Option<String>, String) = SET
            .key(&scope_key)
            .arg(key)
            .arg(&serialized)
            .invoke_async(&mut *conn)
            .await
            .map_err(|e| anyhow::anyhow!("Failed to atomically set value in Redis: {}", e))?;

        Ok(Ordered {
            result: StreamSetResult {
                old_value: old_value(old),
                new_value: value,
            },
            order: place(&clock),
        })
    }

    async fn get(&self, scope: &str, key: &str) -> anyhow::Result<Option<StateValue>> {
        let scope_key = format!("state:{}", scope);
        let mut conn = self.publisher.lock().await;

        match retry_once!(
            dropped,
            conn.hget::<_, _, Option<String>>(&scope_key, &key).await
        ) {
            Ok(Some(s)) => serde_json::from_str::<Value>(&s)
                .map_err(|e| anyhow::anyhow!("Failed to deserialize value from Redis: {}", e))
                .map(|value| Some(StateValue::from(value))),
            Ok(None) => Ok(None),
            Err(e) => Err(anyhow::anyhow!("Failed to get value from Redis: {}", e)),
        }
    }

    async fn update(
        &self,
        scope: &str,
        key: &str,
        ops: Vec<UpdateOp>,
    ) -> anyhow::Result<Ordered<StreamUpdateResult>> {
        let mut conn = self.publisher.lock().await;
        let scope_key = format!("state:{}", scope);

        // Serialize operations to JSON
        let ops_json = serde_json::to_string(&ops)
            .map_err(|e| anyhow::anyhow!("Failed to serialize update operations: {}", e))?;

        // A single Lua script atomically gets, applies operations, and sets.
        ready(&mut conn).await?;
        let result: RedisResult<Vec<String>> = UPDATE
            .key(&scope_key)
            .arg(key)
            .arg(&ops_json)
            .arg(MAX_STORED_DEPTH)
            .arg(RESERVED_KEY)
            .invoke_async(&mut *conn)
            .await;

        match result {
            Ok(values) if values.len() >= 2 => {
                // Check if the Lua update script reported a failure.
                if values[0] == "false" {
                    return Err(anyhow::anyhow!(
                        "Redis atomic update script failed: {}",
                        values.get(1).map_or("unknown error", String::as_str)
                    ));
                }

                if values.len() == 5 {
                    let old_value = if values[1].is_empty() {
                        None
                    } else {
                        serde_json::from_str(&values[1]).map_err(|e| {
                            anyhow::anyhow!("Failed to deserialize old value: {}", e)
                        })?
                    };

                    let new_value = serde_json::from_str(&values[2])
                        .map_err(|e| anyhow::anyhow!("Failed to deserialize new value: {}", e))?;

                    let errors = if !values[3].is_empty() {
                        serde_json::from_str(&values[3]).map_err(|e| {
                            anyhow::anyhow!("Failed to deserialize update errors: {}", e)
                        })?
                    } else {
                        Vec::new()
                    };

                    Ok(Ordered {
                        result: StreamUpdateResult {
                            old_value,
                            new_value,
                            errors,
                        },
                        order: place(&values[4]),
                    })
                } else {
                    Err(anyhow::anyhow!(
                        "Unexpected return value from update script: expected 5 values, got {}",
                        values.len()
                    ))
                }
            }
            Err(e) => Err(anyhow::anyhow!("Redis atomic update script failed: {}", e)),
            _ => Err(anyhow::anyhow!(
                "Unexpected return value from update script"
            )),
        }
    }

    async fn delete(&self, scope: &str, key: &str) -> anyhow::Result<Ordered<Option<StateValue>>> {
        let scope_key = format!("state:{}", scope);
        let mut conn = self.publisher.lock().await;

        ready(&mut conn).await?;
        let (old, clock): (Option<String>, String) = DELETE
            .key(&scope_key)
            .arg(key)
            .invoke_async(&mut *conn)
            .await
            .map_err(|e| anyhow::anyhow!("Failed to delete value from Redis: {}", e))?;
        Ok(Ordered {
            result: old_value(old).map(StateValue::from),
            order: place(&clock),
        })
    }

    async fn list(&self, scope: &str) -> anyhow::Result<Vec<StateValue>> {
        let scope_key = format!("state:{}", scope);
        let mut conn = self.publisher.lock().await;

        let values = retry_once!(
            dropped,
            conn.hgetall::<_, HashMap<String, String>>(&scope_key).await
        )
        .map_err(|e| anyhow::anyhow!("Failed to get group from Redis: {}", e))?;

        let mut result = Vec::new();
        for v in values.into_values() {
            result.push(StateValue::from(
                serde_json::from_str::<Value>(&v)
                    .map_err(|e| anyhow::anyhow!("Failed to deserialize value: {}", e))?,
            ));
        }
        Ok(result)
    }

    async fn list_keys(&self, scope: &str) -> anyhow::Result<Vec<String>> {
        let scope_key = format!("state:{}", scope);
        let mut conn = self.publisher.lock().await;

        retry_once!(dropped, conn.hkeys::<_, Vec<String>>(&scope_key).await)
            .map_err(|e| anyhow::anyhow!("Failed to list keys from Redis: {}", e))
    }

    async fn list_groups(&self) -> anyhow::Result<Vec<String>> {
        let mut conn = self.publisher.lock().await;
        // A retry restarts the scan from cursor 0.
        Ok(retry_once!(dropped, scan_scopes(&mut conn).await)?)
    }

    /// The keys, then the size of each value on the page, then only the values
    /// that fit: a page never brings more from Redis than it sends.
    async fn entries(&self, scope: &str, page: &EntriesPage) -> anyhow::Result<StateEntriesResult> {
        let scope_key = format!("state:{}", scope);
        let mut conn = self.publisher.lock().await;

        // Before anything is read: a change made after this may not be here.
        let order = self.read_place(&mut conn).await;
        let keys = match &page.keys {
            Some(named) => named.iter().cloned().collect::<Vec<_>>(),
            None => retry_once!(dropped, conn.hkeys(&scope_key).await)
                .map_err(|e| anyhow::anyhow!("Failed to list keys from Redis: {}", e))?,
        };
        let Selection {
            picked,
            more,
            mut total,
        } = page.select(keys.iter().map(|key| (key.as_str(), ())));
        if page.keys.is_some() {
            total = retry_once!(dropped, conn.hlen(&scope_key).await)
                .map_err(|e| anyhow::anyhow!("Failed to count keys in Redis: {}", e))?;
        }
        if picked.is_empty() {
            return Ok(StateEntriesResult {
                entries: Vec::new(),
                next_cursor: None,
                total: total as u64,
                order,
            });
        }

        let mut lengths = redis::pipe();
        for (key, ()) in &picked {
            lengths.cmd("HSTRLEN").arg(&scope_key).arg(key);
        }
        let lengths: Vec<usize> = retry_once!(dropped, lengths.query_async(&mut *conn).await)
            .map_err(|e| anyhow::anyhow!("Failed to measure values in Redis: {}", e))?;

        let (wanted, cut) = measured(picked.into_iter().map(|(key, ())| key).zip(lengths));
        let mut values = redis::pipe();
        for (key, _) in wanted.iter().filter(|(_, value)| *value == Measured::Fits) {
            values.cmd("HGET").arg(&scope_key).arg(key);
        }
        let values: Vec<Option<String>> = if values.is_empty() {
            Vec::new()
        } else {
            retry_once!(dropped, values.query_async(&mut *conn).await)
                .map_err(|e| anyhow::anyhow!("Failed to get values from Redis: {}", e))?
        };

        let (entries, next_cursor) = page_of(wanted, values, more || cut)?;
        Ok(StateEntriesResult {
            entries,
            next_cursor,
            total: total as u64,
            order,
        })
    }

    async fn scopes(&self) -> anyhow::Result<Vec<StateScope>> {
        let mut conn = self.publisher.lock().await;
        let mut names = retry_once!(dropped, scan_scopes(&mut conn).await)?;
        // SCAN may return a key more than once.
        names.sort_unstable();
        names.dedup();
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let mut lengths = redis::pipe();
        for name in &names {
            lengths.cmd("HLEN").arg(format!("state:{name}"));
        }
        // A `state:` key that is no hash is not a scope of this worker, and
        // must not fail the others.
        lengths.ignore_errors();
        let lengths: Vec<RedisResult<u64>> =
            retry_once!(dropped, lengths.query_async(&mut *conn).await)
                .map_err(|e| anyhow::anyhow!("Failed to count keys in Redis: {}", e))?;
        Ok(names
            .into_iter()
            .zip(lengths)
            .filter_map(|(name, keys)| {
                // 0: its last key went after the scan.
                let keys = keys.ok().filter(|keys| *keys > 0)?;
                Some(StateScope { name, keys })
            })
            .collect())
    }

    /// The data is the server's, and outlives this process.
    fn is_volatile(&self) -> bool {
        false
    }

    async fn destroy(&self) -> anyhow::Result<()> {
        tracing::debug!("Destroying RedisAdapter");
        Ok(())
    }
}

/// Build the adapter named in the config. Unknown names error (parity with the
/// builtin's adapter registry). `bridge` is intentionally not ported.
pub async fn build_adapter(config: &StateConfig) -> anyhow::Result<Arc<dyn StateAdapter>> {
    match config.effective_adapter_name() {
        "kv" => Ok(Arc::new(KvStoreAdapter::new(config.adapter_config()))),
        "redis" => {
            let url = config
                .adapter
                .as_ref()
                .and_then(|a| a.config.as_ref())
                .and_then(|c| c.get("redis_url"))
                .and_then(|v| v.as_str())
                .unwrap_or(DEFAULT_REDIS_URL)
                .to_string();
            Ok(Arc::new(RedisAdapter::new(url).await?))
        }
        other => anyhow::bail!("unknown state adapter '{other}' (expected 'kv' or 'redis')"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::StateConfig;

    #[tokio::test]
    async fn a_failed_connect_has_no_user_and_no_password_in_its_error() {
        // Port 1: nothing listens.
        let url = "redis://user:made-up@127.0.0.1:1".to_string();
        let error = RedisAdapter::new(url).await.err().unwrap().to_string();
        assert!(error.contains("Redis"), "{error}");
        assert!(error.contains("127.0.0.1:1"), "{error}");
        assert!(
            !error.contains("made-up") && !error.contains("user"),
            "{error}"
        );
    }

    #[test]
    fn cas_uses_json_value_equality() {
        let stored = serde_json::from_str(r#"{"a":1,"b":2}"#).unwrap();
        let reordered = serde_json::from_str(r#"{"b":2,"a":1}"#).unwrap();
        assert!(cas_matches(Some(&reordered), Some(&stored)));
        assert!(cas_matches(None, Some(&Value::Null)));
        assert!(cas_matches(Some(&Value::Null), None));
        assert!(!cas_matches(
            Some(&serde_json::json!([])),
            Some(&serde_json::json!({}))
        ));
    }

    /// A page as another worker may change it between its steps.
    fn page(
        keys: &[(&str, usize)],
        values: &[Option<&str>],
        more: bool,
    ) -> (Vec<(String, Option<u64>)>, Option<String>) {
        let (wanted, cut) = measured(keys.iter().copied());
        let values = values.iter().map(|value| value.map(str::to_owned));
        let (entries, next) = page_of(wanted, values.collect(), more || cut).unwrap();
        let entries = entries.into_iter().map(|one| (one.key, one.omitted_bytes));
        (entries.collect(), next)
    }

    #[test]
    fn a_redis_page_goes_on_past_the_keys_deleted_while_it_was_read() {
        // Before their size was read, and before their value was.
        for (bytes, values) in [(0, vec![]), (1, vec![None])] {
            assert_eq!(
                page(&[("a", bytes)], &values, true),
                (vec![], Some("a".into()))
            );
            assert_eq!(page(&[("a", bytes)], &values, false), (vec![], None));
        }
        assert_eq!(
            page(&[("a", 1), ("b", 0)], &[Some("1")], true),
            (vec![("a".into(), None)], Some("b".into()))
        );
        // Not past one that did not fit: it is the next page's first.
        let large = crate::entries::MAX_PAGE_BYTES;
        assert_eq!(
            page(&[("a", 1), ("b", 0), ("c", large)], &[Some("1")], false),
            (vec![("a".into(), None)], Some("b".into()))
        );
    }

    #[test]
    fn a_redis_page_measures_the_values_it_sends() {
        let text = |bytes: usize| format!("\"{}\"", "x".repeat(bytes - 2));
        let (huge, large) = (crate::entries::MAX_VALUE_BYTES + 1, 600_000);
        // Each was small when it was measured.
        assert_eq!(
            page(
                &[("a", 1), ("b", 1), ("c", 1)],
                &[Some("1"), Some(&text(huge)), Some("1")],
                false
            ),
            (
                vec![
                    ("a".into(), None),
                    ("b".into(), Some(huge as u64)),
                    ("c".into(), None)
                ],
                None
            )
        );
        assert_eq!(
            page(
                &[("a", 1), ("b", 1), ("c", 1)],
                &[Some(&text(large)), Some(&text(large)), Some("1")],
                false
            ),
            (vec![("a".into(), None)], Some("a".into()))
        );
    }

    #[test]
    fn redis_exec_result_distinguishes_watch_abort() {
        let clock = redis::Value::BulkString(b"1".to_vec());
        let committed: Option<(String,)> =
            redis::from_redis_value(redis::Value::Array(vec![clock])).unwrap();
        let aborted: Option<(String,)> = redis::from_redis_value(redis::Value::Nil).unwrap();
        assert_eq!(committed, Some(("1".to_owned(),)));
        assert_eq!(aborted, None);
    }

    #[tokio::test]
    async fn kv_adapter_set_get_delete_update_list_roundtrip() {
        // Pin in_memory: the default store_method is file_based and would
        // write under ./data/state in the test cwd.
        let a = KvStoreAdapter::new(Some(serde_json::json!({"store_method": "in_memory"})));
        a.set("s", "k", serde_json::json!({"count": 0}))
            .await
            .unwrap();
        assert_eq!(
            a.get("s", "k").await.unwrap().as_deref(),
            Some(&serde_json::json!({"count": 0}))
        );
        let updated = a
            .update(
                "s",
                "k",
                vec![iii_helpers::stream::UpdateOp::increment("count", 2)],
            )
            .await
            .unwrap();
        assert_eq!(updated.new_value["count"], 2);
        assert_eq!(a.list("s").await.unwrap().len(), 1);
        assert_eq!(a.list_groups().await.unwrap(), vec!["s".to_string()]);
        a.delete("s", "k").await.unwrap();
        assert_eq!(a.get("s", "k").await.unwrap(), None);
    }

    #[tokio::test]
    async fn file_backed_cas_and_barrier_survive_a_reload() {
        let dir = std::env::temp_dir().join(format!("state-cas-file-{}", uuid::Uuid::new_v4()));
        let config = serde_json::json!({
            "store_method": "file_based",
            "file_path": dir.to_string_lossy(),
            "save_interval_ms": 100,
        });

        let store = KvStore::new(Some(config.clone()));
        let outcome = store
            .compare_and_set(
                "claims".into(),
                "slot".into(),
                None,
                Some(serde_json::json!({"owner": "a"})),
            )
            .await;
        assert!(matches!(outcome, CompareAndSetOutcome::Swapped { .. }));
        let cfg = crate::barrier::BarrierConfig {
            id: "join".into(),
            expect: crate::barrier::Expect::Count(2),
            key_from: None,
            carry: None,
        };
        store
            .barrier_arrive(
                "state_barrier".into(),
                "join".into(),
                &cfg,
                &serde_json::json!({"key": "a"}),
            )
            .await
            .unwrap();

        // Both writes mark their scope dirty. Counting files would not tell
        // when both are on disk: the folder also keeps the last place and the
        // temporary files of a save in flight.
        store.flush().await.unwrap();

        let reloaded = KvStore::new(Some(config));
        assert_eq!(
            reloaded
                .get("claims".into(), "slot".into())
                .await
                .as_deref(),
            Some(&serde_json::json!({"owner": "a"}))
        );
        let barrier = reloaded
            .get("state_barrier".into(), "join".into())
            .await
            .expect("barrier state must survive the reload");
        assert_eq!(barrier["arrived"].as_object().unwrap().len(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn build_adapter_defaults_to_kv_and_rejects_unknown() {
        // In-memory keeps the default-adapter check off ./data/state (the
        // file_based default dir) in the test cwd.
        let kv_default: StateConfig = serde_json::from_value(serde_json::json!({
            "adapter": {"name": "kv", "config": {"store_method": "in_memory"}}
        }))
        .unwrap();
        assert_eq!(StateConfig::default().effective_adapter_name(), "kv");
        assert!(build_adapter(&kv_default).await.is_ok());
        let bad: StateConfig =
            serde_json::from_value(serde_json::json!({"adapter": {"name": "postgres"}})).unwrap();
        assert!(build_adapter(&bad).await.is_err());
    }

    #[tokio::test]
    async fn flush_persists_dirty_entries_without_waiting_a_save_window() {
        let dir = std::env::temp_dir().join(format!("state-flush-{}", uuid::Uuid::new_v4()));
        let config = serde_json::json!({
            "store_method": "file_based",
            "file_path": dir.to_string_lossy(),
            // A cadence far beyond the test: only flush() can persist in time.
            "save_interval_ms": 3_600_000,
        });

        let a = KvStoreAdapter::new(Some(config.clone()));
        a.set("s", "k", serde_json::json!({"v": 1})).await.unwrap();
        a.flush().await.unwrap();

        let reloaded = KvStoreAdapter::new(Some(config));
        assert_eq!(
            reloaded.get("s", "k").await.unwrap().as_deref(),
            Some(&serde_json::json!({"v": 1}))
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
