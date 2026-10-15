-- no-transaction
--
-- Hypertables, the hourly aggregate and the retention jobs (CLD-020).
--
-- `-- no-transaction` because `create materialized view ... with
-- (timescaledb.continuous)` cannot run inside a transaction block. The cost
-- is that a failure part-way leaves this migration half-applied; everything
-- below is written to be re-runnable so the next start finishes it.

select create_hypertable('reading', by_range('time', interval '1 day'), migrate_data => true);
select create_hypertable('event',   by_range('time', interval '7 days'), migrate_data => true);

-- Spec 07 §7.3's `reading_hourly`. `materialized_only = false` so a query
-- covering the current hour sees the raw rows that have not been rolled up
-- yet — which is the hour anybody is actually looking at.
create materialized view if not exists reading_hourly
with (timescaledb.continuous, timescaledb.materialized_only = false) as
select time_bucket(interval '1 hour', time) as bucket,
       site_id,
       sensor_id,
       kind,
       avg(value)   as avg_value,
       min(value)   as min_value,
       max(value)   as max_value,
       count(*)     as n
from reading
group by bucket, site_id, sensor_id, kind
with no data;

-- Roll up anything between three days and one hour old, twice an hour. The
-- hour-wide end offset keeps the job away from the bucket still being filled.
select add_continuous_aggregate_policy('reading_hourly',
    start_offset      => interval '3 days',
    end_offset        => interval '1 hour',
    schedule_interval => interval '30 minutes',
    if_not_exists     => true);

-- CLD-020: raw readings for ninety days. Deliberately nothing on
-- `reading_hourly` or on `event` — those are kept while the site exists, and
-- a retention policy on either would quietly delete somebody's watering
-- history. A test asserts that `reading` is the only one.
select add_retention_policy('reading',
    drop_after    => interval '90 days',
    if_not_exists => true);
