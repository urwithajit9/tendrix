-- The login Grafana reads the pilot dashboard with. `make canopy-monitoring`
-- runs it every time, so it can be run again and picks up a changed password.
--
-- Column by column, on purpose: no account, no password hash, no token, no
-- address. A dashboard that needs another column adds it here.
\getenv password GRAFANA_DB_PASSWORD

select 'create role canopy_grafana' where not exists
    (select from pg_roles where rolname = 'canopy_grafana') \gexec

alter role canopy_grafana with login nosuperuser nocreatedb nocreaterole
    connection limit 10 password :'password';
alter role canopy_grafana set default_transaction_read_only = on;
alter role canopy_grafana set statement_timeout = '15s';

revoke all on all tables in schema public from canopy_grafana;
grant usage on schema public to canopy_grafana;
grant select (id, name, created_at) on site to canopy_grafana;
grant select (id, site_id, kind, name, fw_version, last_seen, battery_mv, rssi)
    on device to canopy_grafana;
grant select (time, site_id, kind, body) on event to canopy_grafana;
grant select (id, site_id, created_at, sent_at, result, result_at) on command to canopy_grafana;
grant select on reading_hourly to canopy_grafana;
