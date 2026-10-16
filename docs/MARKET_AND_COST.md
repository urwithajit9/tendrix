# Market, cost and the hosted-Canopy question

Written 2026-10-16, prompted by a simple observation: **$750 of parts is a
lot for eleven houseplants.** That is true, and chasing why it is true says
more about the product than the number does.

Three sections: what else exists and what it costs, what Tendrix would
actually cost to build at volume, and whether running Canopy as a hosted
service is viable.

> **Every price here is a snapshot from a retailer listing, gathered on
> 2026-10-16.** Several came from affiliate and mirror sites with
> unreliable dates. Treat them as orders of magnitude, not quotes, and
> re-check before any decision rests on one. Sources are at the bottom.

---

## 1. What else exists

The competitive landscape is not one market. It is four, and Tendrix is
currently pointed at the smallest of them.

### Tier A — timer kits (US$13–35)

Programmable pump + tubing, sold for exactly Mr YJJ's situation.
Multi-pot indoor kits run $13–32; a 16-pot kit lists at $24.68.

**No soil sensing.** Some advertise "humidity detection", which is air
humidity and tells you nothing about the pot. No feedback, no safety, no
history. They water on a clock and keep watering if a tube pops off.

This is what most indoor hobbyists actually buy, and for a windowsill with
four pots it is the right answer.

### Tier B — passive capillary (US$93 for 12 pots)

**Blumat** is the interesting one, because it beats Tendrix on Mr YJJ's
exact use case and should be said out loud. A 12-sensor gravity kit is
about $93. It uses no electricity, no timer and no controller: a ceramic
cone's suction opens a valve when the soil dries.

What it cannot do: tell him anything, water on a schedule he chooses, stop
when something breaks, or be adjusted from anywhere but the cone itself.
Each sensor is tuned by hand.

**For eleven indoor pots with no data requirement, Blumat is better value
than Tendrix will ever be.** That is a real conclusion, not a rhetorical
concession.

### Tier C — consumer smart irrigation (US$92–270)

Outdoor, mains-pressure, weather-driven, almost none with soil sensing.

| Product | Zones | Price |
|---|---|---|
| Rain Bird ARC6 | 6 | ~$92 |
| RainPoint Wi-Fi hose timer | 2 | $99.99 |
| Orbit B-hyve | 6 stations | ~$120 |
| LinkTap D1 | 2 | $149 |
| Rachio 3 | 8–16 | ~$200–260 |
| LinkTap Q1 kit | 4 | $269 |
| Gardena smart sensor set | 6 | £269.99 |

These schedule from a weather forecast, not from the soil. Most have no
leak shutoff and no concept of a safety state. They are lawn controllers.

### Tier D — grow-room controllers (US$300–4,600)

**This is Tendrix's actual functional peer group**, and almost nobody
comparing Tendrix to a $25 drip kit realises it.

| Product | What it is | Price |
|---|---|---|
| Spider Farmer GGS Soil Sensor Pro | VWC + temp + EC sensor | $66–90 |
| Spider Farmer GGS controller kit | up to 8 spaces | $309.99 |
| TrolMaster Aqua-X NFS-1 | up to 30 zones, 8 moisture sensors | $322–349 |
| Growlink valveLINK | zone valve controller | $299 |
| Growlink Terralink | substrate moisture + EC sensor | $299 |
| Growlink 8-port hub | | $399 |
| **Growlink two-room kit** | | **$4,586** |

Sensors and valves are extra on the TrolMaster and Growlink figures. A
TrolMaster build matching Mr YJJ's two rooms — controller, two moisture
sensors, two valve outputs, pumps, reservoirs — lands somewhere around
**$600–800**, which is the same place Tendrix's prototype parts land.

### Where that leaves Tendrix

```
  capability
      ▲
      │                                    Growlink ($2,094–4,586)
      │                            TENDRIX
      │                    TrolMaster ($350+)
      │              Spider Farmer ($310+)
      │       Rachio / Gardena / LinkTap ($92–270)
      │   Blumat ($93, passive)
      │ timer kits ($13–35)
      └──────────────────────────────────────────────► price
```

Tendrix sits with the grow-room controllers on capability — multi-zone,
soil-driven, leak shutoff, a real safety supervisor — and it has two things
none of them has:

* **It keeps working with the internet down.** Every product in tiers C and
  D above routes decisions through a vendor cloud. Tendrix's hub decides
  locally and Canopy is optional (PRD-021).
* **The safety core is separable and auditable.** Nothing opens a valve
  except Heartwood, and the valve lease means a dead controller closes the
  valve rather than leaving it open.

And one thing they all have that it does not: **existing.**

---

## 2. What it would actually cost to build

The $750 is prototype parts in quantity one or two: dev boards, breakouts,
no PCB, no case, no assembly. It is a bad proxy for product cost in both
directions — too high on the electronics, far too low on everything a
product needs.

### Volume BOM, rough

At ~1,000 units, with the P2-T13 PCB in place, bare ESP32-C6-MINI-1 modules
instead of dev boards, and injection-moulded cases:

| Node | Prototype | Est. BOM @1k |
|---|---|---|
| Root (soil) | ₩43,350 (~$32) | ~$13 |
| Guard (leak) | ₩37,000 (~$27) | ~$11 |
| Leaf (climate) | ₩73,500 (~$54) | ~$17 |
| Stem (valve/pump) + 12 V PSU | ₩61,300 (~$45) | ~$40 |
| Grove radio | ₩18,500 (~$14) | ~$8 |
| **Grove Hub** | ₩384,000 (~$282) | **~$120** |

Mr YJJ's kit at volume BOM: hub $120 + radio $8 + 2×Stem $80 + 2×Root $26
+ Leaf $17 + 2×Guard $22 + water hardware $48 + plumbing $12 ≈ **$333**.
At a conventional 2.2–2.5× to retail, that is **$730–830**.

Which is the uncomfortable finding: **volume manufacturing does not make
this cheap, because the hub is a general-purpose computer.**

### The hub is the problem, and the spec already knows

$120 of BOM for a machine whose job is arithmetic on soil-moisture readings
is hard to defend. The spec's own answer is the **Sprout / Solo** tier,
where the Stem runs the core logic and there is no hub at all — with a
stated hardware cost target of **≤ $65** for a Sprout Tank build.

Applied to Mr YJJ: **two Solo Stems, one per room, instead of a hub and two
Stems.**

| | Garden (hub) | Two Solos |
|---|---|---|
| Prototype parts | ₩1,001,000 (~$736) | ~₩560,000 (~$412) |
| Est. retail at volume | $730–830 | **$260–320** |
| Works offline | yes | yes, per room |
| One site in the app | yes | **no — two sites** |
| Local REST API / Home Assistant | yes | no |
| Shared Leaf, cross-zone logic | yes | no |

**This is an open product question, not a resolved one.** Two Solos halve
the price and cost him a unified view of his own flat — which for a product
whose pitch is "it looks after itself" may matter more than the money. It
is worth deciding deliberately rather than discovering when somebody asks
why the app shows their home twice.

A third option worth costing later: a **CM5-based hub on a custom carrier**
(HW-040 names CM5 for production) could take the hub BOM towards $70–80, at
the cost of designing the carrier.

### What is missing from every number above

Tooling and moulds, certification (DEC-014 explicitly defers this, and it
is not free when it arrives), packaging, freight, warranty reserve,
returns, support, and the cost of money. A hardware product that costs $333
to build does not sell for $400.

---

## 3. Hosted Canopy as a service

### The infrastructure is nearly free

Spec 07 already states the anchor: **one VPS with 4 vCPU, 8 GB RAM and
160 GB SSD is enough for about 2,000 sites.** That is a claim P3-T12 has to
verify on real hardware, but it is the right order of magnitude for a
workload that is a few hundred bytes per site per minute.

A Hetzner CPX32 (4 vCPU / 8 GB) is about €36/month after the April 2026
increase, plus €0.50 for the IPv4 address — roughly **$39/month**.

| | Monthly |
|---|---|
| VPS (4 vCPU / 8 GB) | $39 |
| Off-site backup storage | ~$5 |
| Transactional email (verification, resets) | ~$15 |
| Monitoring / alerting | ~$10 |
| Domain, TLS (Caddy does Let's Encrypt) | ~$2 |
| **Fixed, first 2,000 sites** | **~$71** |

**That is about $0.035 per site per month.** Even at a 10× safety margin
for a workload that turns out heavier than the spec expects, infrastructure
is not the constraint. At $3/month or $30/year, gross margin on compute is
somewhere above 95%.

Managed Postgres would change this — DigitalOcean's 4 vCPU / 8 GB single
node is about $122/month, three times the whole self-managed stack — but
Tendrix's Compose file already runs TimescaleDB itself, which is the right
call here and makes DEC-015 pay for itself twice.

### What actually costs money

Not servers. In rough order:

1. **On-call.** This is a system that controls water in people's homes. Not
   24/7-critical — see below — but somebody answers when it breaks.
2. **Support.** Hardware products generate support load that software
   products do not, and it scales with units, not revenue.
3. **Data protection.** Korean PIPA, and GDPR the moment one EU customer
   signs up. Location, watering history and device identities are personal
   data. CLD-021's "delete a site and its data goes" is already built,
   which is a real head start.
4. **Payment processing**, 3–4% of a small monthly fee, which hurts
   disproportionately at $3/month. Annual billing matters.

### Tendrix is unusually well suited to being a SaaS, for one reason

**An outage does not hurt anybody's plants.** Every hub keeps deciding
locally; Canopy going down costs remote access, notifications and history,
not water. That removes the thing that makes most home-automation SaaS
frightening to operate — and it is a design property, not an operational
one, so it cannot be eroded by a bad deployment.

It also means a credible free tier: **hub-only costs nothing to support**,
because there is nothing hosted. Cloud is the upsell.

### What would have to change in the code

Canopy is already multi-tenant in its data model — accounts, sites and
`site_member` were built that way, and the EMQX ACL confines every device
certificate to its own site. Four things are not ready:

| | State |
|---|---|
| Per-account data isolation | ✅ built and tested (P3-T04, P3-T06) |
| Device certificates scoped to a site | ✅ built, enforced at the broker |
| **One device CA for every customer** | ⚠️ a single intermediate signs every device in the fleet. Tolerable for self-hosting, a concentration of risk for SaaS. Consider a per-tenant intermediate, or at least a documented rotation plan. |
| **One command-signing key for every customer** | ⚠️ same shape, worse consequence: hubs pin it at enrolment, so rotating it means visiting every hub. Per-tenant keys would be issued at enrolment anyway — worth doing *before* there is a fleet. |
| Billing, plans, quotas | ⬜ nothing |
| Horizontal scale | ⬜ the rate limiter is in-process (CLD-013), which is correct for one container and wrong for two. Written down in `ratelimit.rs`. |
| Tenant-aware backups and restore drills | ⬜ P3-T11 covers backups, not per-tenant restore |

**The two ⚠️ rows are the ones to decide early**, because both are cheap now
and expensive once devices are in the field carrying pinned keys.

### A plausible shape

| Plan | Price | What |
|---|---|---|
| **Local** | free | Hub only. No account needed. Everything works. |
| **Connected** | $3/mo or $30/yr | Remote access, notifications, weather, 90-day history, backups |
| **Self-hosted** | free | The same Compose file. DEC-015 means this stays a real option, not a brochure one. |

Keeping self-hosting genuinely supported is worth more than the revenue it
costs. It is the thing that makes "your garden does not stop if we do"
believable rather than a slogan.

---

## 4. So what should change

Nothing in the code today. Three decisions to make before hardware exists:

1. **Cost the Sprout/Solo path for small indoor sites properly.** If two
   Solo Stems at $300 serve Mr YJJ as well as a $780 hub, the hub is for
   bigger gardens and the case study is selling him the wrong thing.
2. **Decide per-tenant CA and command keys now** (§3), while changing them
   costs a migration rather than a recall.
3. **Do not chase tier A.** Tendrix cannot win on price against a $25 timer
   and should not try. The honest pitch is tier D's capability at tier C's
   price, with local-first operation nobody else offers — and for somebody
   who genuinely just wants eleven pots watered and no data, the right
   recommendation is Blumat.

---

## Sources

Prices gathered 2026-10-16 from retailer and review listings; several
carry unreliable dates and should be re-checked.

* [Blumat 12-sensor gravity kit — Atlantis Hydroponics](https://atlantishydroponics.com/products/blumat-12-sensor-drip-irrigation-kit-gravity)
* [Blumat drip system — hydroponics.co.uk](https://hydroponics.co.uk/products/blumat-drip-irrigation-system-170-250l)
* [TrolMaster Aqua-X NFS-1 — Hydrofarm](https://ftp.hydrofarm.com/p/trolmaster-aqua-x-irrigation-control-system-with-water-detector-set-nfs-1/trcnfs1)
* [Growlink shop](https://shop.growlink.com)
* [Spider Farmer GGS controller series](https://www.spider-farmer.com/collections/ggs-grow-room-controller-series/)
* [Spider Farmer GGS 3-in-1 Soil Sensor Pro](https://spiderfarmer.com.au/products/2025-spider-farmer-3-pcs-ggs-3-in-1-soil-sensor-pro-ggs-controller-kit-accurate-drip-irrigation-control-monitoring-real-time-soil-datasmart-control-via-app-and-controller/)
* [Rachio controllers — Walmart](https://www.walmart.com/c/kp/rachio-controller)
* [Smart irrigation controller guides — Homey](https://homey.app/en-co/best-buy-guide/irrigation-controllers)
* [Hetzner 2026 price increase analysis — Findstack](https://findstack.com/resources/hetzner-price-increase-2026)
* [Hetzner Cloud review — Better Stack](https://betterstack.com/community/guides/web-servers/hetzner-cloud-review/)
* [DigitalOcean managed PostgreSQL pricing 2026 — InfraTally](https://infratally.com/articles/digitalocean-managed-postgresql-pricing-2026-billing-model/)
* Tendrix's own figures: `docs/PROTOTYPE_HARDWARE.md` (Seoul, 2026-09-27) and `docs/spec/07-cloud.md`

---

## 5. Tier D in detail

Tendrix's functional peers, in enough depth to know what competing with
them means. Written from public product documentation and retailer
listings — **nobody has opened one of these on a bench**, so the hardware
notes are inference from connectors, specifications and price, and are
marked where that is the case. A teardown would settle most of it and is
worth doing before the Phase 2 PCB work.

### 5.1 How the category is built

All three follow the same architecture, and it is not the one Tendrix
chose.

```
   [ sensors ]──┐
                ├── wired bus ──> [ controller ]── Wi-Fi ──> [ vendor cloud ]
   [ valves  ]──┘                  (the brain)                    │
                                                              [ phone app ]
```

**One wired bus, one controller, one cloud.** TrolMaster runs everything
over an RJ12 bus — the same four-wire connector as an old telephone
handset — with sensors, flow meters and output adapters daisy-chained onto
it. Growlink's hub has eight ports. Spider Farmer's GGS controller takes up
to six soil sensors.

> **Bus** — one shared set of wires that several devices talk over, instead
> of a separate cable per device. Cheap in parts, expensive in installation:
> every sensor needs a physical run back to the controller.

> **RJ12** — a connector, not a protocol. It says six contacts in a small
> plastic clip, nothing about the signalling inside. TrolMaster's documents
> do not say what runs over it; RS-485 would be the usual choice at that
> price and cable length, but **that is a guess until somebody probes one**.

Three consequences fall out of this shape:

* **Wired means installed.** A grow room has a ceiling, a frame and a
  tolerance for cable. A flat does not. Running RJ12 from a spare bedroom
  to a study is the thing Mr YJJ will not do, and it is why Tendrix is
  battery-and-radio rather than bus-and-cable.
* **The controller is a box with a screen.** These are panel-mounted units
  with buttons and an LCD. That is a real cost (enclosure, display, keypad,
  mains supply) and a real benefit: the thing works when the Wi-Fi does,
  because the UI is on the wall.
* **The cloud is not optional.** Scheduling, logging and alerts route
  through a vendor service. None of the three advertises full local
  operation. This is the gap Tendrix is actually built into.

### 5.2 Hardware, inferred

| | TrolMaster Aqua-X | Growlink | Spider Farmer GGS |
|---|---|---|---|
| Controller | NFS-1, $322–349 | 8-port hub, $399 | $309.99 |
| Zones | up to 30 | 8 per hub | up to 8 spaces |
| Soil sensors | up to 8 | Terralink, $299 each | Sensor Pro, $66–90 |
| Sensor measures | water content | VWC + EC | VWC + temp + EC |
| Topology | RJ12 bus | ports on a hub | wireless to controller |
| Two-room kit | ~$600–800 built up | **$4,586** | ~$450 |

> **VWC** — volumetric water content, the fraction of a pot's volume that
> is water. The honest way to measure soil moisture. A cheap capacitive
> probe reports a number that *tracks* VWC without being calibrated to it,
> which is why Tendrix's Almanac works in profile-relative terms rather
> than absolute percentages.

> **EC** — electrical conductivity, a proxy for dissolved nutrient. It
> matters in hydroponics and coco, where you feed with every watering, and
> barely at all in houseplant potting mix. Its presence in all three
> products is the clearest sign of who they are built for.

**The Growlink spread is the interesting number.** $299 for a sensor and
$4,586 for two rooms is not a hardware cost — a VWC+EC probe is perhaps
$25–40 to build. It is a commercial-horticulture price, set against the
value of a cannabis crop rather than the cost of the parts. That tells you
something useful: **the category has no price discipline at the top**,
because its customers are businesses, and there is room underneath it.

Spider Farmer at $310 for a controller and $66–90 for a sensor is the one
to watch. That is consumer pricing with grow-room capability, and it is the
nearest thing to a direct competitor if Tendrix ever ships.

### 5.3 Software, from the outside

Nothing public describes any of their internals, so this is what the
product behaviour implies.

* **Closed-loop on substrate moisture.** Aqua-X is described as triggering
  irrigation from measured VWC and adjusting dosing from sensor feedback.
  That is the same decision Tendrix's Cambium makes, so the horticultural
  logic is not a differentiator — everyone in tier D does this.
* **Vendor cloud for schedules, logs and alerts**, with a phone app. The
  Growlink knowledge base documents an integration hub for TrolMaster
  hardware, which implies ordinary REST or MQTT underneath rather than
  anything exotic.
* **No published safety model.** None of the three documents anything like
  Heartwood: a separable supervisor, a valve lease that closes on silence,
  a lockout that needs a person to clear. They have watchdogs and alarms —
  everything in this category does — but the design property that a dead
  controller leaves valves *closed* is not something any of them claims.
* **No published offline guarantee.** The absence is conspicuous. For a
  grow room with staff on site it hardly matters; for a flat somebody left
  for a fortnight it is the whole question.

**Where that leaves the comparison.** Tendrix does not win on sensing, on
zone count or on polish — three funded companies have all of that and
Tendrix has none of it shipping. It wins, if it wins, on two things they
have chosen not to build: **the garden keeps running when the cloud does
not**, and **the part that can open a valve is small enough to audit**.
Everything in `docs/spec/09-safety-security.md` is in service of the
second.

### 5.4 What their BOM probably looks like

Rough, for calibration against Tendrix's own numbers in §2. These are
estimates from the function and the price, not from a teardown.

| | Est. BOM | Sells for | Ratio |
|---|---|---|---|
| Soil sensor (VWC+EC, wired) | $25–40 | $66–299 | 2–8× |
| Zone controller, 8 ports, LCD, mains | $60–90 | $310–399 | 4–5× |
| Valve output adapter | $8–15 | $40–80 | 4–5× |

The 4–5× at the consumer end is ordinary for hardware sold through
distribution: it has to carry the channel, the warranty, the support and
the tooling. The 8× on a Growlink sensor is not ordinary, and is the price
of selling to businesses.

Tendrix's own §2 estimate — $333 of BOM at 1,000 units, $730–830 retail at
2.2–2.5× — is **below the ratio this category runs at**. That is either an
opportunity or a sign the estimate is optimistic, and the honest answer is
that it will not be known until P2-T13 produces a real board and a real
quote. `docs/HARDWARE_MANUFACTURING.md` is how that number gets replaced
with a measured one.

### 5.5 Worth doing before Phase 2's PCBs

1. **Buy one Spider Farmer GGS Soil Sensor Pro ($66–90) and open it.** It
   is the cheapest thing in the category that does what a Root does, and
   an afternoon with it answers more about achievable BOM than any amount
   of this document.
2. **Check what TrolMaster's RJ12 actually carries.** If it is RS-485,
   that is a reference design worth knowing about for a future wired
   variant of the Stem.
3. **Look up the FCC filings.** Internal photographs and block diagrams are
   public for anything with a radio in it, and they are free.
