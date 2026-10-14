# P1-T16a — smoke test, amd64 development machine

`scripts/hub-smoke-test.sh` against the amd64 package, 2026-10-14.
51 checks, no failures. This is the *package* proven, not the NFRs:
the figures at the end are from a development machine and NFR-001 and
NFR-002 are specified on a CM5 (HW-040) — P1-T16b records those.

The arm64 package has still never been run on hardware.

```

== The machine ==
        model   not a device-tree machine
        arch    amd64
        memory  14.4 GB
        os      Ubuntu 26.04 LTS
        kernel  7.0.0-38-generic
        package amd64
  PASS  the package architecture matches this machine
        NOTE: not the CM5/Pi 5 of HW-040. Good for this test, which only
              checks that the package works; NFR numbers belong on the
              target (P1-T16b).

== Install ==
Reading package lists...
Building dependency tree...
Reading state information...
Solving dependencies...
The following NEW packages will be installed:
  tendrix-hub
0 upgraded, 1 newly installed, 0 to remove and 124 not upgraded.
Need to get 0 B/6,490 kB of archives.
After this operation, 31.2 MB of additional disk space will be used.
Get:1 /home/ajit/Pictures/ajit/tendrix-repos/tendrix/target/debian/tendrix-hub_0.1.0-1_amd64.deb tendrix-hub amd64 0.1.0-1 [6,490 kB]
Selecting previously unselected package tendrix-hub.
(Reading database… (Reading database… 5%(Reading database… 10%(Reading database… 15%(Reading database… 20%(Reading database… 25%(Reading database… 30%(Reading database… 35%(Reading database… 40%(Reading database… 45%(Reading database… 50%(Reading database… 55%(Reading database… 60%(Reading database… 65%(Reading database… 70%(Reading database… 75%(Reading database… 80%(Reading database… 85%(Reading database… 90%(Reading database… 95%(Reading database… 100%(Reading database… 294043 files and directories currently installed.)
Preparing to unpack …/tendrix-hub_0.1.0-1_amd64.deb…
Unpacking tendrix-hub (0.1.0-1)…
Setting up tendrix-hub (0.1.0-1)…
tendrix: disabling the stock mosquitto.service; tendrix-vein
         supervises its own broker on the same port.
tendrix: no /etc/tendrix/site.toml yet — copy site.toml.example and edit it,
         then: systemctl start tendrix-vein && trowel pair
Created symlink '/etc/systemd/system/multi-user.target.wants/tendrix-vein.service' → '/usr/lib/systemd/system/tendrix-vein.service'.
Created symlink '/etc/systemd/system/multi-user.target.wants/tendrix-heartwood.service' → '/usr/lib/systemd/system/tendrix-heartwood.service'.
Created symlink '/etc/systemd/system/multi-user.target.wants/tendrix-cambium.service' → '/usr/lib/systemd/system/tendrix-cambium.service'.
Created symlink '/etc/systemd/system/multi-user.target.wants/tendrix-rings.service' → '/usr/lib/systemd/system/tendrix-rings.service'.
Created symlink '/etc/systemd/system/multi-user.target.wants/tendrix-api.service' → '/usr/lib/systemd/system/tendrix-api.service'.
  PASS  the package installs, with its dependencies
  PASS  /usr/bin/tendrix-vein is installed
  PASS  /usr/bin/tendrix-heartwood is installed
  PASS  /usr/bin/tendrix-cambium is installed
  PASS  /usr/bin/tendrix-rings is installed
  PASS  /usr/bin/tendrix-api is installed
  PASS  /usr/bin/trowel is installed
  PASS  the binaries execute on this CPU

== Users and directories (SEC-006) ==
  PASS  group 'tendrix' exists
  PASS  user tendrix-vein exists and cannot log in
  PASS  user tendrix-heartwood exists and cannot log in
  PASS  user tendrix-cambium exists and cannot log in
  PASS  user tendrix-rings exists and cannot log in
  PASS  user tendrix-api exists and cannot log in
  PASS  /var/lib/tendrix/heartwood belongs to tendrix-heartwood (mode 750)
  PASS  /var/lib/tendrix/cambium belongs to tendrix-cambium (mode 750)
  PASS  /var/lib/tendrix/rings belongs to tendrix-rings (mode 750)
  PASS  /var/lib/tendrix/api belongs to tendrix-api (mode 750)

== Units ==
  PASS  tendrix-vein.service is installed and enabled
  PASS  tendrix-heartwood.service is installed and enabled
  PASS  tendrix-cambium.service is installed and enabled
  PASS  tendrix-rings.service is installed and enabled
  PASS  tendrix-api.service is installed and enabled
  PASS  nothing was started before the hub was configured

== Configure ==
  PASS  site.toml and heartwood.toml written from the shipped examples
[2m2026-10-14T13:24:10.947695Z[0m [32m INFO[0m [2mtendrix_vein[0m[2m:[0m configuring Vein [3msite[0m[2m=[0msmoke
[2m2026-10-14T13:24:10.955943Z[0m [32m INFO[0m [2mtendrix_vein[0m[2m:[0m configuration is valid
  PASS  the configuration validates (tendrix-vein check)

== Start ==
  PASS  the broker starts
  PASS  per-service broker tokens were written
  PASS  token files are owner-readable only
  PASS  tendrix-heartwood is running
  PASS  tendrix-cambium is running
  PASS  tendrix-rings is running
  PASS  tendrix-api is running
  PASS  heartwood wrote its state to heartwood.state
  PASS  cambium wrote its state to cambium.db
  PASS  rings wrote its state to rings.db
  PASS  every service that connected was accepted by the broker

== Sandboxing (SEC-006) ==
  PASS  tendrix-vein is confined (exposure 4.7, systemd's scale, lower is better)
  PASS  tendrix-heartwood is confined (exposure 4.6, systemd's scale, lower is better)
  PASS  tendrix-cambium is confined (exposure 4.6, systemd's scale, lower is better)
  PASS  tendrix-rings is confined (exposure 4.6, systemd's scale, lower is better)
  PASS  tendrix-api is confined (exposure 4.7, systemd's scale, lower is better)

== The hub answers ==
tendrix/smoke

  safety    ok
  supply    off

  devices
    (none have reported)

  zones
    (none configured — nothing will be watered)

  PASS  trowel status runs
  PASS  Heartwood has published its safety state
  PASS  trowel pair issues a token
  PASS  the token is not stored in the clear
  PASS  the local API answers over HTTPS on :8443 (HUB-060)
  PASS  the local API refuses an unauthenticated request
wrote /tmp/smoke-bundle.tar.gz
  6 files, 0 values redacted, 16 withheld
  withheld (secret or personal):
    /etc/tendrix/heartwood.toml.example
    /etc/tendrix/site.toml.example
    /etc/mosquitto/aclfile.example
    /etc/mosquitto/ca_certificates
    /etc/mosquitto/certs
    /etc/mosquitto/conf.d
    /etc/mosquitto/pskfile.example
    /etc/mosquitto/pwfile.example
    /etc/mosquitto/tendrix-acl.devices
    /etc/mosquitto/tendrix-acl.services
    /etc/mosquitto/tendrix-passwd
    /var/lib/tendrix/api
    /var/lib/tendrix/cambium
    /var/lib/tendrix/heartwood
    /var/lib/tendrix/rings
    /var/lib/tendrix/vein
  PASS  trowel bundle builds a diagnostic archive
  PASS  the bundle does not contain the API token

== Informational (not NFR evidence) ==
        NFR-001 and NFR-002 are specified on a CM5 with 4 GB (HW-040).
        Anything below is a sanity check on this board, not a measurement
        against the requirement. P1-T16b records those on the target.
        resident memory, all services: 37 MB   (CM5 budget is < 150 MB)
        broker start to all five up: 12 s
        an RTC is present (HW-042)

== Result ==
51 passed, 0 failed, 0 skipped
model: not a device-tree machine / amd64 / 14.4 GB
full log: tendrix-smoke-20261014-222402.txt

== Cleaning up ==
Reading package lists...
Building dependency tree...
Reading state information...
Solving dependencies...
The following packages will be REMOVED:
  tendrix-hub*
0 upgraded, 0 newly installed, 1 to remove and 124 not upgraded.
After this operation, 31.2 MB disk space will be freed.
(Reading database… (Reading database… 5%(Reading database… 10%(Reading database… 15%(Reading database… 20%(Reading database… 25%(Reading database… 30%(Reading database… 35%(Reading database… 40%(Reading database… 45%(Reading database… 50%(Reading database… 55%(Reading database… 60%(Reading database… 65%(Reading database… 70%(Reading database… 75%(Reading database… 80%(Reading database… 85%(Reading database… 90%(Reading database… 95%(Reading database… 100%(Reading database… 294058 files and directories currently installed.)
Removing tendrix-hub (0.1.0-1)…
(Reading database… (Reading database… 5%(Reading database… 10%(Reading database… 15%(Reading database… 20%(Reading database… 25%(Reading database… 30%(Reading database… 35%(Reading database… 40%(Reading database… 45%(Reading database… 50%(Reading database… 55%(Reading database… 60%(Reading database… 65%(Reading database… 70%(Reading database… 75%(Reading database… 80%(Reading database… 85%(Reading database… 90%(Reading database… 95%(Reading database… 100%(Reading database… 294044 files and directories currently installed.)
Purging configuration files for tendrix-hub (0.1.0-1)…
tendrix: re-enabling mosquitto.service, which was disabled on install.
tendrix: /var/lib/tendrix and the tendrix-* users were left in place.
         Remove them by hand if you really want the history gone.
dpkg: warning: while removing tendrix-hub, directory '/etc/tendrix' not empty so not removed
  PASS  removed
```
