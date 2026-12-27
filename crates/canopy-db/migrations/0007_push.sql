-- Push notifications waiting to go out (P3-T10, CLD-005).
--
-- A queue rather than a flag on `event`: one event goes to several phones,
-- each can fail on its own, and `event` is a hypertable with no id.

-- A token is one installation of the app, so it has one account: whoever
-- signed in there last. Otherwise the previous person's phone would keep
-- receiving a garden it can no longer open.
create unique index push_token_owner on push_token (platform, token);

create table push (
    id         uuid primary key default gen_random_uuid(),
    site_id    uuid not null references site(id) on delete cascade,
    platform   text not null,
    token      text not null,
    kind       text not null,
    zone       integer,
    at         timestamptz not null,
    next_at    timestamptz not null,
    -- After this it is news nobody needs, and is dropped unsent.
    expires_at timestamptz not null,
    foreign key (platform, token) references push_token (platform, token) on delete cascade
);

create index push_next on push (next_at);
create index push_target on push (platform, token);
