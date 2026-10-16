-- The rest of a zone's watering policy (HUB-063, spec 07 §7.3).
--
-- Spec 07 §7.3's sketch of `zone` stopped at `expected_lpm`, but the shape
-- the API serves is `tendrix_wire::Zone`, which the hub serves too — and
-- HUB-063 says a client must not be able to tell which of the two it is
-- talking to. Five fields of `seed::ZoneConfig` had nowhere to live on this
-- side, so Canopy could only have served them as invented constants.
--
-- The defaults are `seed::ZoneConfig`'s own, so a zone created through
-- Canopy before a hub has ever configured it reads the same as one the hub
-- would have made.

alter table zone add column stale_after_s   integer not null default 7200;
alter table zone add column rain_skip_mm    double precision not null default 4.0;
alter table zone add column heat_boost_at_c double precision not null default 30.0;
alter table zone add column heat_boost_pct  double precision not null default 5.0;
alter table zone add column fallback        boolean not null default true;
