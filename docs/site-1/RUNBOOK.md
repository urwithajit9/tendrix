# Site 1 runbook: operating and repairing from Korea

For the owner. The helper's one-page card is [HELPER-CARD.md](HELPER-CARD.md).
The plan this serves is [../plan/site-1-india.md](../plan/site-1-india.md).

Golden rule: **every fault ends in "water off"**. When unsure, turn the
pump plug off from its phone app and diagnose with the water off.

## 1. The kit

| What | In this repo | On the Pi |
|---|---|---|
| Site config | `packaging/config/site-1-india/site.toml` | `/etc/tendrix/site.toml` |
| Safety limits, valve map | `packaging/config/site-1-india/heartwood.toml` | `/etc/tendrix/heartwood.toml` |
| Health check | `scripts/site/hub-health.sh` | `/usr/local/lib/tendrix-site/hub-health.sh` |
| Heartbeat | `scripts/site/heartbeat.sh`, `packaging/site-1-india/tendrix-heartbeat.{service,timer}` | `/usr/local/lib/tendrix-site/heartbeat.sh`, `/etc/systemd/system/` |
| Heartbeat URL | `packaging/site-1-india/heartbeat.env.example` | `/etc/tendrix-site/heartbeat.env` (root, 600) |
| Hardware watchdog | `packaging/site-1-india/tendrix-watchdog.conf` | `/etc/systemd/system.conf.d/tendrix-watchdog.conf` |
| Board flashing | `scripts/site/flash-device.sh` | `/usr/local/lib/tendrix-site/flash-device.sh` |
| Hub deploy + rollback | `scripts/site/deploy-hub.sh` | runs on the laptop |
| Script tests (fakes, no hardware) | `scripts/site/tests/run.sh` | — |

Install it once, on the Pi, after the `.deb` (P1-T16a):

```sh
sudo install -m 644 site.toml heartwood.toml /etc/tendrix/          # from packaging/config/site-1-india/
sudo install -D -m 755 -t /usr/local/lib/tendrix-site \
    scripts/site/hub-health.sh scripts/site/heartbeat.sh scripts/site/flash-device.sh
sudo install -D -m 600 packaging/site-1-india/heartbeat.env.example /etc/tendrix-site/heartbeat.env
sudoedit /etc/tendrix-site/heartbeat.env                            # the real ping URL
sudo install -m 644 packaging/site-1-india/tendrix-heartbeat.{service,timer} /etc/systemd/system/
sudo install -D -m 644 packaging/site-1-india/tendrix-watchdog.conf /etc/systemd/system.conf.d/tendrix-watchdog.conf
sudo systemctl daemon-reexec
sudo systemctl enable --now tendrix-heartbeat.timer
sudo usermod -aG dialout "$USER"                                     # flash-device.sh
# Keep the installed package for the first rollback (deploy-hub.sh refuses without it):
sudo install -D -m 644 tendrix-hub_<installed-version>_arm64.deb /var/cache/tendrix-deploy/
```

Before the 25th, fill in the placeholders: `lat`/`lon` in `site.toml`, and
`stem = "stem-a"` in `heartwood.toml` must become the Stem's real device id
(the one in its certificate and its `dev/<id>/…` topics). After editing
`heartwood.toml` on the Pi: `sudo systemctl kill -s HUP tendrix-heartwood`
and read the journal. A file that fails validation is refused and the old
one stays in force (HUB-010); a *restart* with a bad file stops Heartwood,
which is safe (water off) but stops watering.

`trowel status` cannot be piped through `grep -q` in a script under
`set -o pipefail` (CLAUDE.md); the scripts here use here-strings.

## 2. What Heartwood needs from the Stem on this site (read this)

Two behaviours of Heartwood, found while writing `heartwood.toml`, decide
what the Stem firmware must publish. **Neither needs a change to Heartwood
and neither weakens a SAF rule.** Both fail closed until the firmware does
it: every run is refused, water stays off.

### 2.1 Leak pads as Guards (SAF-026)

How Heartwood behaves today (`crates/heartwood/src/lib.rs`):

* `guards = []` makes SAF-026 **vacuous**: `all_guards_offline` is
  `!guards.is_empty() && …`, so with no Guards configured leak sensing is
  treated as "not required" and silence is never noticed. Proved by
  `with_no_guards_leak_silence_is_never_noticed` (see §6).
* A Guard counts as alive whenever Heartwood receives `Event::Leak` or
  `Event::GuardHeartbeat` for its sensor id. **`heartwood-svc` never
  produces `GuardHeartbeat`**: `service.rs::telemetry_event` maps only
  `LeakReading`, `FlowReading`, `TankReading` and `ClimateReading`. So on
  any hub, a Guard's heartbeat *is* a `LeakReading { wet: false }`.
* Nothing ties a sensor id to a device: `heartwood-svc` reads
  `dev/+/telemetry` and takes the `LeakReading`'s `sensor` field as is.
  Vein lets every device publish on its own `dev/<id>/telemetry`.
* A wet `LeakReading` from any sensor id locks out and turns the supply off
  (SAF-020), whether or not the id is in `guards`.
* `guard_timeout_s` is 3 h 10 min and **cannot be set in `heartwood.toml`**
  (`HeartwoodFile` has no such field). For 3 h 10 min after Heartwood starts,
  a Guard never heard from counts as online (start-up grace).

**Recommended (and configured):** the Stem is the Guard source. Its two leak
pads are sensors **50 and 51**, listed in `guards = [50, 51]`. The Stem
firmware publishes `Telemetry { leak: LeakReading { sensor, wet } }` on
`dev/<stem-id>/telemetry` for each pad **on every change, and every 15 min
while dry**. It still cuts the pump locally on wet without waiting for the
hub (plan §3, layer 5). Then:

* both pads silent for 3 h 10 min → new runs refused (`LeakSensingOffline`);
* a pad wet → lockout, supply off, `trowel status` says `LOCKED OUT`, the
  heartbeat pings `/fail` and the owner gets an email.

Limits of this, stated plainly:

* SAF-026 here proves "the Stem is alive and reading its inputs", not "the
  pad is wired". A pad whose wire is cut reads dry. Mitigate in hardware:
  configure the Stem input so an unplugged comparator board reads **wet**
  (FC-37 boards pull DO low when wet, so use a pull-*down* on the input),
  and test it in drill 5.
* The Guard and the valves are the same board, so a dead Stem is also an
  unreachable valve (HUB-007). That is fine: both refuse.

Rejected options: `guards = []` (SAF-026 silently off); a separate Guard
device (not in the shopping list, and one more firmware before the 25th).

### 2.2 The tank (dry-run protection, `supply = "pump"`)

`Supply::Pump` refuses every run unless a `TankReading` arrived within
`tank_stale_s` (default 3600 s) at or above `tank_min_pct` (default 10 %):
no reading is `TankUnknown`. Site 1 has a float switch, not a level sensor.
**The Stem must publish `TankReading { level_pct }` from the float: 100
while the float is up, 0 when it is down, on every change and every 15 min.**
`trowel status` will show those two values only. The Stem still stops the
pump itself on a low float.

## 3. Daily look, from Korea

```sh
tailscale status                       # is the Pi there?
ssh tendrix-pi sudo trowel status      # safety, supply, devices, zones
ssh tendrix-pi sudo /usr/local/lib/tendrix-site/hub-health.sh
ssh tendrix-pi sudo trowel logs        # the services' journal (HUB-073)
```

Plus the camera app (tank level, tray dry, floor dry) and the healthchecks.io
dashboard.

## 4. Repairs, by symptom

**Heartbeat email "down" (no ping).** In order:
1. `tailscale status`. Pi not there → step 4. Pi there → `ssh`, then
   `hub-health.sh` says which service; `sudo journalctl -u tendrix-<x> -n 100`;
   `sudo systemctl restart tendrix-<x>`.
2. Camera: is water running when it should not? → pump plug **off** first.
3. A bad deploy → `deploy-hub.sh` already rolled back; if it exited 3, install
   an older `.deb` from `/var/cache/tendrix-deploy/` with `sudo dpkg -i`.
4. Pi unreachable: Pi plug off for 10 s and on (if the second plug was
   bought), else the helper does it. Wait 3 min. Still unreachable → rescue
   card (§5).

**Heartbeat `/fail` email "locked out".** Heartwood stopped everything.
`trowel status` names the alarm.
* `Leak` → camera on the tray and floor; the helper dries the pad and checks
  for a leak. Only when every pad reads dry **and** you have seen it: clear
  the lockout (SAF-021). There is no app before January; clear it with the hub API's
  `POST /sites/{site}/safety/reset` and `checklist_confirmed: true` over
  Tailscale (a `trowel pair` token), never by editing state files.
* `StateLost` → the saved safety state was unreadable at start (HUB-012).
  Find out why (disk? bad package?) before clearing.

**Runs refused.** `sudo trowel logs` shows the `RejectReason`:
`TankUnknown` (Stem not publishing tank, §2.2), `TankLow` (helper refills),
`LeakSensingOffline` (Stem not publishing leak frames, §2.1),
`ValveUnreachable` (Stem off the network: check its USB power and logs,
reflash §4.1), `DailyLimit` (working as designed).

**Stem misbehaving / needs new firmware.** §4.1.

### 4.1 Flashing a board

On the Pi, always with the `by-id` port:

```sh
ls -l /dev/serial/by-id/
/usr/local/lib/tendrix-site/flash-device.sh --dry-run --device stem-a \
    --port /dev/serial/by-id/usb-Espressif_..._<stem serial>-if00 fw-stem.elf
/usr/local/lib/tendrix-site/flash-device.sh --device stem-a --port ... fw-stem.elf
```

Exit 0: running and checked, now last-good. Exit 1: the new image failed and
the last good one is back. Exit 3: nothing good is running; outputs are off by
hardware (NC valves closed); flash an older image by hand. Requires
`espflash` on the Pi and the firmware printing `tendrix: ready` as plain text
on its serial log once it is connected to Vein. The pre-flashed spare board
is the fallback if a board is dead: the helper swaps the USB cable.

### 4.1a Building a board's image (development machine)

Once per site, the certificates (§1 lists where the hub's go):

```sh
scripts/site/make-certs.sh --out ~/tendrix-site-1/certs --hub-ip <Pi's reserved IP> stem-a sensor-a spare-a
cp -r ~/tendrix-site-1/certs/devices/* ../tendrix-firmware/fw-idf/secrets/
# On the Pi:
sudo install -D -m 644 hub/tendrix-device-ca.pem /etc/mosquitto/ca_certificates/tendrix-device-ca.pem
sudo install -D -m 644 hub/vein.pem /etc/mosquitto/certs/vein.pem
sudo install -D -m 640 -g mosquitto hub/vein.key /etc/mosquitto/certs/vein.key
sudo systemctl restart tendrix-vein   # the device listener is enabled only once all three exist
```

`ca.key` stays on the development machine, never on the Pi. The Pi's IP must
be reserved in the router: the boards check it against `vein.pem`.

Then each board, from `tendrix-firmware/fw-idf`:

```sh
export TENDRIX_SITE=india-1 TENDRIX_WIFI_SSID=... TENDRIX_WIFI_PASS=... \
       TENDRIX_MQTT_URL=mqtts://<Pi's IP>:8883
TENDRIX_DEVICE=stem-a cargo build --release --bin stem
TENDRIX_DEVICE=sensor-a TENDRIX_PROBES="1@0:3100:1400,2@1:3050:1380" \
    cargo build --release --bin sensor
# The image: target/riscv32imac-esp-espidf/release/{stem,sensor}
```

`TENDRIX_PROBES` is `sensor@gpio:dry:wet` per probe. Leave it empty for the
bench: the board then publishes nothing and logs every pin's raw median
every 10 s. Log about a minute with the probes in air, then a minute in a
glass of water, and let the script compute the line:

```sh
espflash monitor --port /dev/ttyACM0 | tee air.log     # Ctrl-C after ~1 min
espflash monitor --port /dev/ttyACM0 | tee water.log
../../tendrix/scripts/site/probe-cal.sh --air air.log --water water.log 1@0 2@1
# TENDRIX_PROBES=1@0:3104:1401,2@1:3050:1380
```

It refuses a probe that is unplugged, at a rail, or whose air and water
counts are under 200 apart (the firmware would refuse that calibration
too). Sensor ids 50 and 51 are the leak pads; no probe may use them.

The spare: flash it with exactly the `stem-a` image, certificate included,
so swapping the USB cable needs no config change from Korea. Only one of the
two may be powered: Mosquitto drops whichever connected first when a second
client presents the same id. `spare-a`'s own certificate is for a spare that
becomes a second sensor board.

### 4.2 Deploying hub software

From the laptop, with CI's arm64 `.deb`:

```sh
./scripts/site/deploy-hub.sh --dry-run --host tendrix-pi tendrix-hub_X_arm64.deb
./scripts/site/deploy-hub.sh --host tendrix-pi tendrix-hub_X_arm64.deb
```

It refuses (exit 2) if the installed version's `.deb` is not in
`/var/cache/tendrix-deploy/` on the Pi, if the version is already installed,
or while a valve is open. After installing it waits up to a minute for
`hub-health.sh` to pass, and reinstalls the previous packages if it does not
(exit 1; exit 3 if even that is unhealthy). The ssh user needs passwordless
`sudo`. The cache is never pruned; each package is a few MB.

**Never change a safety limit remotely without re-running drills 1–3 by
camera** (plan §7).

## 5. Rescue card

Purpose: the Pi does not boot or is unreachable after a power-cycle. A
pre-imaged rescue system with Tailscale already joined boots instead, and
you repair the main disk over SSH.

**Which boot order depends on the disk.** Plan §3 assumes the system is on
NVMe and gives `BOOT_ORDER=0xf461` (read right to left: SD, then NVMe, then
USB, then retry). The reduced shopping list (§4, 7 Dec) has **no NVMe**: the
system is on the microSD. Then a rescue microSD in the SD slot would mean
taking the system card *out*, and it cannot be repaired from Korea. So:

| System disk | Rescue medium | `BOOT_ORDER` | Helper action |
|---|---|---|---|
| NVMe (plan §3) | rescue microSD in the SD slot | `0xf461` | insert the card, power-cycle |
| microSD (shopping list) | rescue microSD **in a USB card reader** | `0xf14` (USB, then SD, then retry) | plug the reader into the Pi's marked USB port, power-cycle |

Set it on the Pi (either case):

```sh
sudo rpi-eeprom-config --edit        # set BOOT_ORDER=..., save; applies at next reboot
vcgencmd bootloader_config | grep BOOT_ORDER
```

Prepare the rescue card (before the 24th):

1. Raspberry Pi Imager: Raspberry Pi OS Lite 64-bit, hostname
   `tendrix-rescue`, your SSH key, the site's Wi-Fi.
2. Boot it once on the Pi, `sudo apt install tailscale`, `sudo tailscale up`,
   name it `tendrix-rescue` in the admin console and **disable key expiry**
   for it (and for `tendrix-pi`).
3. Copy the last good `.deb`s and the site config onto it.
4. Shut down, label it **RESCUE**, and put it in the spares box.

Using it: the helper inserts it and switches the Pi's plug off and on.
`ssh tendrix-rescue`; the main disk is `/dev/nvme0n1` or `/dev/mmcblk0`:
`fsck`, mount, read `var/log/journal`, fix or re-image. Then the helper
removes the rescue card and power-cycles again; the main system boots.

## 6. Proof the config is what this page says

The configuration was checked through the real loaders and Heartwood itself
on 7 Dec (results in the change that added this page): `parse_site` and
`parse_heartwood` accept both files with the values above; `tendrix-heartwood`
with `TENDRIX_ETC=packaging/config/site-1-india` loads both and gets as far
as connecting to Vein, and refuses a copy with `max_daily_s` below
`max_run_s`. The Heartwood behaviour in §2 was demonstrated by tests that
feed this file to `Heartwood`: no tank reading → `TankUnknown`; dry leak
frames for 50 and 51 plus a tank reading → pump on; leak frames stop for
3 h 11 min → `LeakSensingOffline`; a wet pad → supply off and lockout;
`guards` removed → opens still accepted 72 h later with no leak frame.
The scripts' logic is covered by `scripts/site/tests/run.sh`.

## 7. The ten drills

Run every one on the bench on **18 Dec** (the gate) and on the installed
system on **23 Dec**. Each during a real run: start one with a short
`OpenValve` from the hub API, watch the camera and `trowel status`. Write
the time-to-close in the table. **"Within the lease"** means within the
Stem's lease time, which the bench confirms (PRO-020…023).

| # | Drill | How | Pass when |
|---|---|---|---|
| 1 | Network loss | Pull the Pi's Ethernet / turn its Wi-Fi off during a run | Valve closes and pump stops within the lease |
| 2 | Heartwood stopped | `sudo systemctl stop tendrix-heartwood` during a run | Closes within the lease; heartbeat `/fail` within 5 min |
| 3 | Pi dead | Pi plug off during a run | Closes within the lease; heartbeat email within 15 min |
| 4 | Stem power lost | Unplug the Stem's USB during a run | Closes at once (NC valves, gate pull-downs) |
| 5 | Leak | Wet one pad during a run, then the other; also unplug a pad's comparator board | Pump off at once (Stem), `LOCKED OUT Leak` in `trowel status`, `/fail` email; the unplugged board reads wet |
| 6 | Dry tank | Drain below the float, then request a run | Pump does not start; Heartwood rejects with `TankLow` |
| 7 | Kill switch | Pump plug off from the vendor app on mobile data during a run | Everything stops; Tendrix reports no false "watering" afterwards |
| 8 | Reflash | Over Tailscale: `flash-device.sh` a good image, then a deliberately broken one | Good → exit 0; broken → exit 1, last-good running again, valves closed throughout |
| 9 | Rescue card | Insert it, power-cycle, `ssh tendrix-rescue`, remove it, power-cycle | Both systems reachable over Tailscale |
| 10 | Deploy + rollback | Over Tailscale: `deploy-hub.sh` a new `.deb`, then one that fails health (e.g. a build whose Heartwood exits) | First exit 0; second exit 1 and back on the previous version |

Also once: `sudo sh -c 'echo c > /proc/sysrq-trigger'` (kernel panic) →
the hardware watchdog reboots the Pi within a minute and the hub comes back.
