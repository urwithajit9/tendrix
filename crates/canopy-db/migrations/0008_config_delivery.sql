-- A site's offset from UTC right now, from the IANA name it was made with.
-- A name PostgreSQL does not know counts as UTC, so that one bad row cannot
-- stop a site from being read.
create function utc_offset_s(tz text) returns integer
language plpgsql stable as $$
begin
    return extract(epoch from (now() at time zone tz) - (now() at time zone 'UTC'))::integer;
exception when invalid_parameter_value then
    return 0;
end $$;

-- Settings are sent again until the hub confirms them (DEC-031).
create index command_setting on command (site_id, (body->>'kind'), created_at)
    where body->>'kind' in ('set_zone_config', 'set_mode', 'set_profile', 'set_away');
