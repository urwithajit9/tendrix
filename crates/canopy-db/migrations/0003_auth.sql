-- Sessions and the two one-time links (CLD-010, CLD-011).
--
-- Neither table ever holds a credential in a form that is useful to somebody
-- who reads the database. Refresh tokens and the links sent by email are
-- random bytes shown to one person once and stored as their SHA-256, so a
-- database dump is not a drawer full of valid sessions.
--
-- `family_id` is what makes rotation detectable rather than merely frequent.
-- Every refresh token descended from one login shares a family; rotating
-- marks the old one `used_at` and issues its successor in the same family. A
-- token presented twice therefore means two parties hold it — the legitimate
-- client and somebody who copied it — and there is no way to tell which is
-- which, so the whole family is revoked and the real user logs in again.
-- That is the standard answer, and it only works if the used token is kept
-- rather than deleted.

create table refresh_token (
    id         uuid primary key default gen_random_uuid(),
    account_id uuid  not null references account(id) on delete cascade,
    family_id  uuid  not null,
    token_hash bytea not null unique,
    issued_at  timestamptz not null default now(),
    expires_at timestamptz not null,
    -- Set when this token was exchanged for its successor. A second
    -- presentation of a token with this set is a replay.
    used_at    timestamptz,
    revoked_at timestamptz
);

create index refresh_token_family  on refresh_token (family_id);
create index refresh_token_account on refresh_token (account_id);
-- The sweep that removes tokens nobody can use any more.
create index refresh_token_expires on refresh_token (expires_at);

create table email_token (
    id         uuid  not null primary key default gen_random_uuid(),
    account_id uuid  not null references account(id) on delete cascade,
    purpose    text  not null check (purpose in ('verify', 'reset')),
    token_hash bytea not null unique,
    created_at timestamptz not null default now(),
    expires_at timestamptz not null,
    used_at    timestamptz
);

create index email_token_account on email_token (account_id, purpose);
