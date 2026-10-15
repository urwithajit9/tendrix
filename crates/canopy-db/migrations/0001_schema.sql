-- Canopy's data model (spec 07 §7.3).
--
-- Three things here are not in the spec's sketch, and each is a line
-- elsewhere in the spec that needs a column to be true:
--   * `zone.hub_zone_id` — a hub addresses its zones by a small number
--     (seed::ZoneId), and P3-T07 has to turn a Canopy zone back into the
--     number the hub will act on.
--   * `event.account_id` — CLD-033 says every write that changes a site is
--     recorded with the account that made it. An audit trail that cannot name
--     anybody is not one.
--   * `command.created_at` — CLD-031 measures p95 from the request, and
--     `sent_at` is when the command reached the broker, which is the number
--     being measured against, not the start of it.
--
-- `on delete cascade` throughout is CLD-021: deleting a site deletes its data.
-- Doing it in the foreign keys rather than a worker means it cannot be
-- half-done, and a table added later without it fails a test rather than
-- leaving somebody's history behind.

create extension if not exists timescaledb;

-- --- people and sites -----------------------------------------------------

create table account (
    id            uuid primary key default gen_random_uuid(),
    email         text        not null unique,
    password_hash text        not null,
    created_at    timestamptz not null default now(),
    verified_at   timestamptz,
    totp_secret   text
);

create table site (
    id         uuid primary key default gen_random_uuid(),
    name       text        not null,
    lat        double precision not null,
    lon        double precision not null,
    tz         text        not null,
    topology   text        not null check (topology in ('hub', 'solo')),
    created_at timestamptz not null default now()
);

create table site_member (
    site_id    uuid not null references site(id)    on delete cascade,
    account_id uuid not null references account(id) on delete cascade,
    role       text not null check (role in ('owner', 'member', 'guest')),
    expires_at timestamptz,
    primary key (site_id, account_id)
);

create index site_member_account on site_member (account_id);

-- --- hardware and configuration -------------------------------------------

create table device (
    id               uuid primary key default gen_random_uuid(),
    site_id          uuid not null references site(id) on delete cascade,
    kind             text not null check (kind in ('hub', 'stem', 'root', 'leaf', 'guard', 'radio')),
    name             text not null,
    fw_version       text,
    -- The device's client certificate (CLD-002). Unique across all of Canopy:
    -- one certificate is one device, and two sites claiming the same
    -- fingerprint is either a mistake or an attack.
    cert_fingerprint text unique,
    last_seen        timestamptz,
    battery_mv       integer,
    rssi             smallint
);

create index device_site on device (site_id);

create table zone (
    id           uuid primary key default gen_random_uuid(),
    site_id      uuid not null references site(id) on delete cascade,
    hub_zone_id  integer not null,
    name         text    not null,
    profile_key  text    not null,
    valve_output integer not null,
    sensor_ids   integer[] not null default '{}',
    mode         text    not null check (mode in ('watch', 'ask', 'auto')),
    outdoor      boolean not null default false,
    windows      jsonb   not null default '[]'::jsonb,
    pulse_s      integer not null check (pulse_s > 0),
    soak_s       integer not null check (soak_s >= 0),
    max_daily_s  integer not null check (max_daily_s > 0),
    expected_lpm double precision,
    updated_at   timestamptz not null default now(),
    unique (site_id, hub_zone_id)
);

create table plant_profile (
    id            uuid primary key default gen_random_uuid(),
    key           text not null,
    -- NULL is a built-in Almanac profile; a site may define its own under the
    -- same key to override one.
    site_id       uuid references site(id) on delete cascade,
    name          text not null,
    moisture_low  double precision not null,
    moisture_high double precision not null,
    temp_min_c    double precision,
    temp_max_c    double precision,
    humidity_min  double precision,
    humidity_max  double precision,
    check (moisture_low < moisture_high)
);

-- Two partial indexes rather than `unique (key, site_id)`: in SQL, NULLs do
-- not equal each other, so that constraint would allow any number of
-- built-ins with the same key.
create unique index plant_profile_builtin on plant_profile (key) where site_id is null;
create unique index plant_profile_site    on plant_profile (site_id, key) where site_id is not null;

-- --- measurements ---------------------------------------------------------

-- The hub stores a reading's kind as a small integer (tendrix-rings), and the
-- two have to mean the same thing. This table is that agreement written down,
-- and a test reads both so they cannot drift.
create table reading_kind (
    code smallint primary key,
    name text     not null unique
);

insert into reading_kind (code, name) values
    (1,  'moisture'),
    (2,  'soil_temp'),
    (3,  'air_temp'),
    (4,  'humidity'),
    (5,  'lux'),
    (6,  'co2'),
    (7,  'flow'),
    (8,  'tank_level'),
    (9,  'battery'),
    (10, 'rssi'),
    (11, 'leak');

create table reading (
    time      timestamptz not null,
    site_id   uuid        not null references site(id) on delete cascade,
    sensor_id integer     not null,
    kind      smallint    not null references reading_kind(code),
    value     double precision not null
);

-- A device that did not hear an acknowledgement sends the same reading again
-- (FW-003). Counting the retry would move the hourly mean, so the key is the
-- measurement and a resend replaces it — the same rule Rings follows on the
-- hub. `time` is in the key because a hypertable requires it there.
create unique index reading_point on reading (site_id, sensor_id, kind, time);

create table event (
    time       timestamptz not null,
    site_id    uuid not null references site(id) on delete cascade,
    kind       text not null,
    zone_id    uuid references zone(id)    on delete set null,
    account_id uuid references account(id) on delete set null,
    body       jsonb not null default '{}'::jsonb
);

create index event_site_time on event (site_id, time desc);
create index event_kind      on event (site_id, kind, time desc);

-- --- commands and notifications -------------------------------------------

create table command (
    id         uuid primary key default gen_random_uuid(),
    site_id    uuid not null references site(id) on delete cascade,
    account_id uuid references account(id) on delete set null,
    body       jsonb not null,
    created_at timestamptz not null default now(),
    sent_at    timestamptz,
    result     jsonb,
    result_at  timestamptz
);

create index command_site_created on command (site_id, created_at desc);

create table push_token (
    account_id uuid not null references account(id) on delete cascade,
    platform   text not null check (platform in ('fcm', 'apns')),
    token      text not null,
    updated_at timestamptz not null default now(),
    primary key (account_id, platform, token)
);
