# Rotating a site's keys (CLD-002, CLD-003, P6-T09)

Each site has its own **command key** (Ed25519, what its hubs pin and the
only key they obey) and its own **certificate authority** (signs its
devices' certificates). Both live under the CA volume:

```
/canopy-ca/command.key                       shared key: sites from before P6-T09
/canopy-ca/sites/<site>/command.key          the site's command key        (0600)
/canopy-ca/sites/<site>/command.next.key     a rotation in progress        (0600)
/canopy-ca/sites/<site>/command.rotation     id of the command carrying it
/canopy-ca/sites/<site>/ca.pem               the site authority, cert + key (0600)
```

Neither rotation needs anybody to visit a hub.

## The command key

When: the key may have leaked, a scheduled rotation, or migrating a site from
the shared key to a key of its own.

1. Run, on the Canopy host:

   ```sh
   docker compose run --rm canopy-api canopy-api rotate-command-key <site-id>
   ```

   It writes `command.next.key` and logs the current and next **public**
   keys. It refuses if a rotation for that site is already in progress.
2. That is all an operator does. Within a second `canopy-workers` creates a
   `rotate_command_key` command for the site (it belongs to no account and
   shows in nobody's history), signs it **with the key the hubs pin now**,
   and publishes it on `canopy/<site>/down/cmd`.
3. Pollen verifies it like any command, writes the new key to
   `/var/lib/tendrix/pollen/command.key`, starts obeying only that key, and
   answers `ok`. `canopy.toml` is left as enrolment wrote it; the file under
   `/var/lib` wins while it exists.
4. On `ok`, the workers rename `command.next.key` over `command.key`. From
   then on every command for the site is signed with the new key, and the old
   one commands nothing.

What the workers do with other answers:

| hub answered | Canopy |
|---|---|
| `ok` | switches to the new key |
| `signature` | switches too — the hub refused the *old* key, so it already moved and its `ok` was lost |
| `expired`, or nothing for 10 minutes | sends the rotation again with a fresh deadline |
| anything else (`unknown_target` from a Pollen too old to know rotations, `not_persisted`, `malformed`) | abandons the rotation, keeps the current key, logs an error |

Until the switch Canopy keeps signing with the current key, so commands keep
working throughout. To give up by hand, delete `command.next.key` and
`command.rotation` for the site.

**Migrating a site from before P6-T09.** Such a site has devices and no
`sites/<site>/command.key`; it signs with the shared `command.key`, and a
device that enrols there still pins the shared key. Running the same
`rotate-command-key` on it moves its hubs from the shared key to a key of the
site's own. The shared key is untouched — other legacy sites still use it.
Once every site is migrated, the shared key signs nothing.

**What it cannot recover.** A hub that is offline for the whole rotation and
comes back after the switch still pins the old key and refuses everything
(the row says `signature`). Canopy no longer holds the old key once it has
switched, so that hub has to re-enrol. Rotate when the site's hubs are
online. The switch happens on the first `ok`, so a site with more than one
device that pins the key (two hubs, or Solo Stems) can strand the ones that
missed it in the same way.

## The site authority

A device certificate chains leaf → site authority → intermediate → root, and
hubs pin the **root** (HUB-050), so a new site authority changes nothing a
hub trusts.

1. Delete `sites/<site>/ca.pem`.
2. The next enrolment at that site creates a new one. Certificates already
   issued under the old one stay valid until they expire (a year): EMQX
   validates against the root, and the device presents its own chain.

If the old authority's key leaked, also delete the site's devices in the
Console (EMQX authorisation asks Canopy about every connection, so a deleted
device is refused at once) and re-enrol them.

## Deployments from before P6-T09

`ca-init` before P6-T09 made an intermediate with path length 0, which cannot
sign a site authority. Such a deployment keeps issuing every device from the
intermediate, as before; per-site **command keys** work regardless. Moving it
to site authorities needs a new intermediate signed by the offline root — a
root ceremony, not yet a command.
