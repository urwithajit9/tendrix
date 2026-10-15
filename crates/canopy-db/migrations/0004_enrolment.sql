-- Claim tokens and what a device gets for one (PRO-051, CLD-002).
--
-- A claim token is the thing the app hands a device over the local pairing
-- session (spec 06 §6.5) and the device presents to Canopy in exchange for a
-- certificate. It is a bearer credential for thirty minutes, so it is stored
-- as a SHA-256 like every other token here, single-use, and it names the
-- site it may claim into — a token for one garden can never enrol a device
-- into another.
--
-- `used_by_device` is kept rather than the row deleted, for the same reason
-- a spent refresh token is kept: afterwards somebody will want to know which
-- token enrolled which device, and a deleted row answers nothing.

create table claim_token (
    id             uuid  primary key default gen_random_uuid(),
    site_id        uuid  not null references site(id) on delete cascade,
    issued_by      uuid  references account(id) on delete set null,
    token_hash     bytea not null unique,
    created_at     timestamptz not null default now(),
    expires_at     timestamptz not null,
    used_at        timestamptz,
    used_by_device uuid  references device(id) on delete set null
);

create index claim_token_site    on claim_token (site_id);
create index claim_token_expires on claim_token (expires_at);

-- What enrolment leaves on the device row. `cert_fingerprint` is already
-- there and already unique across all of Canopy: one certificate is one
-- device, and two sites claiming the same fingerprint is either a mistake or
-- an attack.
alter table device add column enrolled_at    timestamptz;
alter table device add column cert_not_after timestamptz;

-- EMQX asks "may this certificate publish here?" on every message, so the
-- lookup by fingerprint is the hottest query in Canopy.
create index device_cert on device (cert_fingerprint) where cert_fingerprint is not null;
