# Phase 7 — After v1

Not scheduled. Each item needs its own spec section before work starts.

| ID | Item | Notes |
|---|---|---|
| P7-T01 | **Plant Check** (PRD-025) | Phone-photo health suggestions. Herbarium (Python) for data and training; ONNX model served from Canopy via `ort`. Needs consent flow (SEC-023). |
| P7-T02 | **Terrace pilot** | Runner (LoRaWAN gateway) + ChirpStack on the hub, Crown weather station, off-the-shelf LoRaWAN soil sensors, wind alerts, frost guard defaults, winter drain-down routine. |
| P7-T03 | **Matter bridge** (PRD-024, HUB-080) | Depends on the maturity of `rs-matter`; fallback: official SDK via FFI. |
| P7-T04 | **Garden Report** (PRD-020) | Monthly summary; Console + email. |
| P7-T05 | **Rule preview in app** (APP-013) | Seed on history via `seed-flutter`. |
| P7-T06 | **Social sign-in / OIDC** (CLD-014) | |
| P7-T07 | **Certification and regional launch** | Deferred by DEC-014: radio certification, electrical safety, privacy law review per market. |
| P7-T08 | **Pro tier** | Multi-site, staff roles, vents/shade/heating control. |
| P7-T09 | **Automatic probe calibration** | Learn the probe's dry/wet points from watering responses. |
| P7-T10 | **Cost the Solo path for small indoor sites** | The private market notes §2: at volume the hub is ~$120 of BOM for arithmetic, and two Solo Stems may serve a two-room flat better than a hub at a third of the price. What that costs is one site in the app, the local REST API and a shared Leaf. Needs a real BOM from P2-T13 and a decision, not an estimate. |
| P7-T11 | **Hosted Canopy (SaaS)** | The private market notes §3: infrastructure is ~$0.035/site/month, so the work is billing, quotas, per-tenant restore drills and a shared rate limiter — not servers. **Blocked on P6-T09**, which has to land before there is a fleet. DEC-015 stays: self-hosting remains a supported path, not a brochure one. |
| P7-T12 | **CM5 hub carrier** | HW-040 names CM5 for production. A custom carrier could take the hub BOM from ~$120 towards $70–80, at the cost of designing it. Costed in the private manufacturing notes. |
| P7-T13 | **Notification time per user** (extends PRD-017) | Each user picks a time of day for routine notifications; safety alarms still go out at once. Needs a stored time and time zone per user, a held queue in Canopy, and a setting in the app (APP-011). |
