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
