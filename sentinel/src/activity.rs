//! When the errors came: the read behind every bar, grid and lane.
//!
//! The answer is bounded and never partial in silence. Hours without errors
//! are left out; when there are more rows than one answer carries, the range
//! is shortened from its older end, `from_ms` says where it begins and `cut`
//! that it was moved. Inside the range it names, every group is whole.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::service::Service;
use crate::store::{Db, number};
use crate::zone::ClockV1;
use crate::{
    ActivityRequestV1, ActivityResponseV1, GroupActivityV1, HourCountV1, SentinelError, ids,
};

const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 24 * HOUR_MS;
/// Groups one request may name.
const MAX_GROUPS: usize = 200;
/// Hours with errors in one answer, over all its groups.
const MAX_HOURS: usize = 5_000;
/// Moments in one answer, over all its groups.
const MAX_TIMES: usize = 3_000;

impl<D: Db> Service<D> {
    /// `kept_days` is how long the hourly counts are kept.
    pub async fn activity(
        &self,
        request: ActivityRequestV1,
        kept_days: u32,
    ) -> Result<ActivityResponseV1, SentinelError> {
        self.activity_at(request, kept_days, ids::now_ms()).await
    }

    /// [`Service::activity`] as of `now`.
    pub async fn activity_at(
        &self,
        request: ActivityRequestV1,
        kept_days: u32,
        now: i64,
    ) -> Result<ActivityResponseV1, SentinelError> {
        if request
            .group_ids
            .as_ref()
            .is_some_and(|ids| ids.len() > MAX_GROUPS)
        {
            return Err(SentinelError::invalid(format!(
                "at most {MAX_GROUPS} group_ids"
            )));
        }
        let to_ms = request.to_ms.unwrap_or(now).min(now + HOUR_MS);
        let wanted = request.from_ms.unwrap_or(to_ms - DAY_MS);
        if wanted >= to_ms {
            return Err(SentinelError::invalid("from_ms must be before to_ms"));
        }
        // The hour the oldest kept count is of: retention drops whole hours.
        let oldest = ids::hour_bucket_ms(now - i64::from(kept_days) * DAY_MS) + HOUR_MS;
        let mut from_ms = ids::hour_bucket_ms(wanted.max(oldest));
        let mut cut = wanted < oldest;

        let mut groups: BTreeMap<String, GroupActivityV1> = BTreeMap::new();
        let mut hours = self.hours(&request, from_ms, to_ms).await?;
        if hours.len() > MAX_HOURS {
            // Newest first: the oldest hour that fits may be missing groups,
            // so the range begins at the one after it.
            from_ms = hours[MAX_HOURS].1 + HOUR_MS;
            cut = true;
            hours.retain(|(_, hour, _)| *hour >= from_ms);
        }
        for (group_id, at_ms, count) in hours.into_iter().rev() {
            groups
                .entry(group_id.clone())
                .or_insert_with(|| GroupActivityV1 {
                    group_id,
                    hours: Vec::new(),
                    times: Vec::new(),
                    times_cut: false,
                })
                .hours
                .push(HourCountV1 { at_ms, count });
        }

        if request.times && !groups.is_empty() {
            for (group_id, at_ms) in self.times(&groups, from_ms, to_ms).await?.into_iter().rev() {
                if let Some(group) = groups.get_mut(&group_id) {
                    group.times.push(at_ms);
                }
            }
            for group in groups.values_mut() {
                // Rows go before counts do: fewer moments than were counted
                // in the same hours means that some are gone.
                let counted: u64 = group.hours.iter().map(|hour| hour.count).sum();
                group.times_cut = (group.times.len() as u64) < counted;
            }
        }

        let mut groups: Vec<GroupActivityV1> = groups.into_values().collect();
        groups.sort_by_key(|group| std::cmp::Reverse(group.hours.last().map(|hour| hour.at_ms)));
        Ok(ActivityResponseV1 {
            clock: ClockV1::around(request.viewer_timezone.as_deref(), now),
            from_ms,
            to_ms,
            cut,
            groups,
        })
    }

    /// The hours with errors, newest first, one more than an answer carries.
    async fn hours(
        &self,
        request: &ActivityRequestV1,
        from_ms: i64,
        to_ms: i64,
    ) -> Result<Vec<(String, i64, u64)>, SentinelError> {
        let mut params: Vec<Value> = vec![json!(from_ms), json!(to_ms)];
        let of = match &request.group_ids {
            Some(ids) if ids.is_empty() => return Ok(Vec::new()),
            Some(ids) => {
                params.extend(ids.iter().map(|id| json!(id)));
                format!("group_id IN ({})", vec!["?"; ids.len()].join(", "))
            }
            None => "group_id IN (SELECT id FROM sentinel_groups WHERE archived = 0)".into(),
        };
        params.push(json!(MAX_HOURS as i64 + 1));
        Ok(self
            .store()
            .db()
            .query(
                &format!(
                    "SELECT group_id, hour_ms, count FROM sentinel_buckets \
                     WHERE hour_ms >= ? AND hour_ms < ? AND count > 0 AND {of} \
                     ORDER BY hour_ms DESC, group_id LIMIT ?"
                ),
                params,
            )
            .await?
            .iter()
            .filter_map(|row| {
                Some((
                    row.get("group_id")?.as_str()?.to_string(),
                    number(row, "hour_ms")?,
                    number(row, "count")?.max(0) as u64,
                ))
            })
            .collect())
    }

    /// The moments still on record in the hours of `groups`, newest first.
    async fn times(
        &self,
        groups: &BTreeMap<String, GroupActivityV1>,
        from_ms: i64,
        to_ms: i64,
    ) -> Result<Vec<(String, i64)>, SentinelError> {
        let slots = vec!["?"; groups.len()].join(", ");
        // To the end of the last hour counted, so both say the same errors.
        let end = ids::hour_bucket_ms(to_ms - 1) + HOUR_MS;
        let mut params = vec![json!(from_ms), json!(end)];
        params.extend(groups.keys().map(|id| json!(id)));
        params.push(json!(MAX_TIMES as i64));
        Ok(self
            .store()
            .db()
            .query(
                &format!(
                    "SELECT group_id, at_ms FROM sentinel_occurrences \
                     WHERE at_ms >= ? AND at_ms < ? AND group_id IN ({slots}) \
                     ORDER BY at_ms DESC LIMIT ?"
                ),
                params,
            )
            .await?
            .iter()
            .filter_map(|row| {
                Some((
                    row.get("group_id")?.as_str()?.to_string(),
                    number(row, "at_ms")?,
                ))
            })
            .collect())
    }
}
