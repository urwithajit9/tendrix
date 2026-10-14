# Prototype hardware shopping list

Owner-facing buying guide for the Phase 2 bench and the Phase 1 hub, written for
an owner in **Seoul**. It is a decision aid: every line says what it is for,
which `HW-` requirements and plan tasks it serves, what the alternatives are and
when to pick them instead.

**Prices looked up 2026-09-27.** Re-check everything before ordering — Korean
retailers reprice weekly and AliExpress listings churn. FX used for the USD
figures in brackets: **₩1,360 = US$1** (USD/KRW was ~1,356 on 2026-09-25).

**Two conventions used throughout**

* 👤 owner action, 🤖 agent action — as in `docs/plan/`.
* Every link is labelled **[verified]** (the page was fetched on 2026-09-27 and
  the name/price below came from it), **[search]** (a retailer search URL that
  was confirmed to resolve — durable, but the hit list will change), or
  **[unverified]** (the site blocks automated fetching, so the link is
  constructed from the retailer's documented URL pattern and the price is an
  estimate). No product ID, price or stock figure below was invented; anything
  not confirmed is marked *est.*

**VAT warning.** 엘레파츠 / Eleparts lists prices **excluding VAT** (that is why
they end in `.09`, `.18`, `.45`). Multiply by 1.1. Mechasolution and ICbanQ
prices below are VAT-inclusive. Where this document quotes an Eleparts price it
gives the ex-VAT figure as listed and the inc-VAT figure used in the subtotals.

---

## 1. Scope and staging

Buy in stage order. Each stage unblocks specific tasks; nothing in a later stage
is needed to start the earlier one.

| Stage | Buy when | Unblocks | Comfortable | Minimum |
|---|---|---|---|---|
| **A** — bench bring-up | now | P2-T01…T08, P2-T10 | ₩406,000 (~$299) | ₩209,000 (~$154) |
| **B** — valve/pump bench | with A, or 1–2 weeks later | P2-T09, P2-T11, P2-T12 | ₩500,000 (~$368) | ₩244,000 (~$179) |
| **C** — hub | now if P1-T16b is imminent | P1-T16b, P2-T10, P1 hub work | ₩449,000 (~$330) | ₩243,000 (~$179) |
| **D** — measurement and lab gear | before P2-T02 | P2-T02, P2-T06, P2-T12 | ₩470,000 (~$346) | ₩238,000 (~$175) |
| **E** — Nursery HIL rig | **deferred** to P5-T01 | P5-T01, P5-T02 | ₩250,000–400,000 est | — |

**A–D total: ₩934,000 (~$687) minimum, ₩1,826,000 (~$1,343) comfortable.**
Stage E is not in the total. Neither are P2-T13 prototype PCBs (fab + assembly
is a separate quote once schematics exist).

Ordering notes for Seoul:

* Eleparts, DeviceMart, ICbanQ and Mechasolution all ship domestically in 1–3
  days; Eleparts and DeviceMart carry genuine Espressif and Sensirion stock.
* Coupang Rocket is same/next day and is the right channel for 12 V supplies,
  tubing, pumps, tanks, cells, tools and scales. Coupang blocks automated
  fetching, so every Coupang link here is **[unverified]** and every Coupang
  price is an estimate.
* AliExpress is 1–3 weeks to Korea. **Place AliExpress orders first**, on the
  same day you order Stage A locally, or the Stage B bench will wait on them.
* Mouser Korea / LCSC only for parts that need a real part number (SHT45,
  VEML7700, SCD41, TPS3823, MOSFETs).

---

## 2. Stage A — bench bring-up

Needed for P2-T01 (flash a board), P2-T02 (deep sleep), P2-T03 (ESP-NOW + Wi-Fi
on two boards), P2-T04…T08, P2-T10 (radio bridge).

| # | Item | Qty | Unit (₩, inc VAT) | Line |
|---|---|---|---|---|
| A1 | ESP32-C6-DevKitC-1-N8 | 6 | 15,500 | 93,000 |
| A2 | ESP32-C6-MINI-1-N4/N8 module + SMD→DIP adapter | 4 | 10,000 | 40,000 |
| A3 | Capacitive soil probe (DFRobot SEN0193) | 4 | 9,350 | 37,400 |
| A4 | NTC 10 kΩ B3950 thermistor, assorted pack | 1 | 6,000 | 6,000 |
| A5 | SHT45 breakout | 2 | 28,000 | 56,000 |
| A6 | VEML7700 breakout | 2 | 14,520 | 29,040 |
| A7 | AA Li-FeS₂ cells (Energizer L91) | 8 | 4,500 est | 36,000 |
| A8 | AAA Li-FeS₂ cells (Energizer L92) | 4 | 3,500 est | 14,000 |
| A9 | 2×AA and 2×AAA holders with leads | 4 | 1,500 est | 6,000 |
| A10 | Breadboard 830-point | 3 | 1,190 | 3,570 |
| A11 | Jumper wire kit | 1 | 2,420 | 2,420 |
| A12 | USB-C data cable | 6 | 3,000 est | 18,000 |
| A13 | Header / resistor / capacitor assortment, perfboard | — | 25,000 est | 25,000 |
| A14 | Piezo buzzer ×4, tactile buttons ×10 | — | 8,000 est | 8,000 |
| A15 | Leak sensing: 1 m rope sensor + pad stock | 2 | 6,000 est | 12,000 |
| A16 | 2-part epoxy + acrylic conformal coating spray | 1 | 20,000 est | 20,000 |
| | **Subtotal (comfortable)** | | | **₩406,430 (~$299)** |
| A17 | *Optional:* SCD41 breakout (Leaf+, HW-011 is S priority) | 1 | 68,000 | +68,000 |

Minimum path: 4× A1, drop A2, 2× A3, 1× A5, 1× A6, half the consumables, no
A17 → **₩209,000**. This still satisfies P2-T03 (2 boards) and P2-T10
(Root + Guard + radio), but leaves no spare board and no bare module for the
deep-sleep work.

---

### A1 — ESP32-C6 development boards

* **Serves:** HW-001, HW-010, HW-030, HW-041; P2-T01, P2-T03, P2-T04…T08, P2-T10.
* **Quantity 6, and why:** one each for Root, Leaf, Guard, Stem and the Grove
  radio (5 device roles that must run simultaneously to satisfy the Phase 2 exit
  criterion "7 days on the bench with the hub"), plus one spare. P2-T03 needs
  two boards at once on its own. Six also lets you brick one without stalling.
* **Primary:** ESP32-C6-DevKitC-1-N8, Eleparts ₩14,090.91 ex VAT (₩15,500 inc)
  — [verified](https://www.eleparts.co.kr/goods/view?no=18049422). A second
  Eleparts listing of the same board is ₩14,909.09 ex VAT —
  [verified](https://www.eleparts.co.kr/goods/view?no=14218296). Also
  [Eleparts search: ESP32-C6-DevKitC-1](https://www.eleparts.co.kr/goods/search?search_text=ESP32-C6-DevKitC-1) **[search]**.
* **Alternatives**

  | Option | Price | Choose this when… |
  |---|---|---|
  | Mechasolution, same official board | ₩24,000 inc VAT — [verified](https://mechasolution.com/goods/goods_view.php?goodsNo=604891) | you want Korean-language support, a single-parcel order with the SHT45 breakout (A5) and MOSFET module, and do not mind ~55 % more per board. Worth it for 1–2 boards, not for 6. |
  | DeviceMart | [search: ESP32-C6](https://www.devicemart.co.kr/goods/search?keyword=ESP32-C6) **[search]** — results load by script, so no price captured | you are already placing a DeviceMart order for the Pi 5 and other bits; prices are usually between Eleparts and Mechasolution. |
  | Waveshare ESP32-C6-Pico devkit | ₩19,720 (Eleparts listing, [search](https://www.eleparts.co.kr/goods/search?search_text=ESP32-C6)) **[search]** | you want a physically small board to sit in a pot enclosure mock-up. **Not** for general bring-up: non-standard pinout, and the pin numbers in every Espressif example will not match. |
  | AliExpress generic "ESP32-C6 DevKitC" / "C6 Super Mini" | $3–7 est **[unverified]**, 1–3 weeks | you want cheap spares or you are buying a board deliberately without a USB-UART bridge (see A2 watch-out). Not for the first boards — do not have the project wait 3 weeks. |
  | Mouser Korea | [search: ESP32-C6-DevKitC-1](https://www.mouser.kr/c/?q=ESP32-C6-DevKitC-1) **[unverified — Mouser search resolves but the listing could not be read]** | you want guaranteed-genuine stock with a traceable invoice, e.g. if certification paperwork later matters (DEC-014). |

* **Watch out for**
  * **"ESP32-C6" listings that are not C6.** A large share of marketplace
    listings labelled C6 ship a C3 or S3, or a C6 board photographed with a C3
    silkscreen. Check `esptool.py chip_id` on arrival; the C6 reports
    `ESP32-C6` and `riscv32imac`. A C3 will build but has no Wi-Fi 6 and a
    different ESP-NOW/Wi-Fi coexistence story, which would silently invalidate
    P2-T03.
  * **N4 vs N8 flash.** Buy **N8** (8 MB). If DEC-016 falls to `esp-idf-svc`
    the image is much larger, and FW-005's A/B OTA needs two slots plus the
    storage partition. N4 may not fit both.
  * Board revision: v1.1 and later put the addressable RGB LED on GPIO8, which
    is also a strapping pin. Fine, but do not be surprised when the LED flickers
    during reset.
  * The C6 has built-in USB-Serial-JTAG, so **no separate probe is needed** for
    `probe-rs` (as the Phase 2 note says). Do not buy an ESP-Prog.

### A2 — Bare ESP32-C6-MINI-1 / WROOM-1 modules

* **Serves:** HW-001, HW-030; P2-T02 (deep-sleep current), and de-risks P2-T13.
* **Quantity 4:** two for the deep-sleep measurement (one to modify, one
  reference), two spares for the first Root/Guard prototype PCBs.
* **Primary:** ESP32-C6-MINI-1-N4 / -N8 from Eleparts, ₩6,472–9,009 ex VAT
  depending on variant (₩7,120–9,910 inc) —
  [search: ESP32-C6](https://www.eleparts.co.kr/goods/search?search_text=ESP32-C6)
  **[search; prices read from that result page on 2026-09-27]**. Add a
  castellated-module-to-DIP adapter PCB (AliExpress, ~$1 each est, or hand-wire).
* **Alternatives**

  | Option | Price | Choose this when… |
  |---|---|---|
  | ESP32-C6-WROOM-1-N8 (bigger module, PCB antenna) | Mechasolution [verified listing](https://mechasolution.com/goods/goods_view.php?goodsNo=604898), price not captured | you have board space and want the better antenna; WROOM-1 generally gives a few dB over MINI-1, which matters for Root nodes at the end of a garden. |
  | `-1U` variants (MINI-1U / WROOM-1U) | Eleparts ₩6,472–7,891 ex VAT **[search]** | you are designing an enclosure with an external antenna. **Do not buy these by accident** — `U` means *no* on-module antenna, and the board will appear to have terrible range. |
  | Skip A2 entirely | ₩0 | you accept that P2-T02 produces only a relative number. See the watch-out — this is the wrong call. |

* **Watch out for**
  * **You cannot measure the HW-001 / NFR-007 sleep budget on a DevKitC-1.** The
    dev board's USB-UART bridge, LDO quiescent current and RGB LED put the
    sleeping board in the hundreds of µA to low mA range — one to two orders of
    magnitude above the ≤ 20 µA average that P2-T02 must confirm. Either cut the
    bridge's supply on a sacrificial DevKitC-1 or, better, wire a bare module on
    the bench with nothing else on the rail. Budget an afternoon for this; it is
    the single most common reason a deep-sleep spike produces a meaningless
    number.

### A3 — Capacitive soil probe

* **Serves:** HW-002, HW-003, HW-005, HW-008, HW-004 (with A4); P2-T06.
* **Quantity 4:** HW-005 allows 2 probes per node, and P2-T06's acceptance is a
  wet–dry cycle tracked against a gravimetric reference — you want two probes in
  the same pot to separate probe variation from firmware error, plus two in a
  second pot.
* **Primary:** DFRobot **SEN0193** analogue capacitive soil moisture sensor,
  Eleparts ₩8,500 ex VAT (₩9,350 inc) —
  [search: 토양수분센서](https://www.eleparts.co.kr/goods/search?search_text=%ED%86%A0%EC%96%91%EC%88%98%EB%B6%84%EC%84%BC%EC%84%9C)
  **[search; name and price read from that page 2026-09-27]**.
* **Alternatives**

  | Option | Price | Choose this when… |
  |---|---|---|
  | AliExpress "capacitive soil moisture sensor v1.2 / v2.0" | $1–2 each est **[unverified]**, 1–3 weeks | you want 10+ probes to characterise unit-to-unit spread before committing to a probe design in P2-T13. At this price buy a batch — it is the cheapest way to learn how bad the variation is. Do not make them the *only* probes on the bench, because of the regulator defect below. |
  | DFRobot SEN0308 / SEN0605 (potted, corrosion-resistant) | not stocked at Eleparts on 2026-09-27; DFRobot direct, ~$10–15 est | HW-002 (electronics potted below the soil line) is what you actually want to evaluate, and the SEN0193 is bare FR4. Buy one of these if you want to see what "properly potted" behaves like before designing the Tendrix probe. |
  | Industrial probes: 온시스텍 OSTSen-MOS100 ₩39,000, 네오틱스 NS-SMCM ₩30,000 (Eleparts, **[search]**) | ₩30,000–39,000 | you want a second opinion reference for P2-T06 that is not a hobby board. Cheaper than a lab TDR probe and more credible than another $1 board. |

* **Watch out for**
  * **Resistive probes are a trap.** The ₩550–3,300 "토양 수분센서" boards at
    Mechasolution and DeviceMart (e.g. Mechasolution 543105 ₩3,300, 581732
    ₩9,900) are almost all **resistive** two-prong types. They pass DC through
    the soil, corrode in weeks, and drift with fertiliser salts. HW-002 says
    capacitive and HW-003 says no DC through the soil. Buy none of them.
  * **v1.2 clone regulator defect.** A well-known batch of the $1 capacitive
    board fits the wrong regulator (or none), so the analogue output can exceed
    the supply rail. Measure the output with a meter at 3.3 V supply before
    connecting it to a C6 ADC pin.
  * **SEN0193 output range.** It is ratiometric to its supply. Run it at 3.3 V,
    not 5 V, and take the two-point calibration (air / water, HW-008) at 3.3 V —
    a calibration taken at 5 V is worthless.
  * The C6's ADC is noisy and non-linear near the rails. Keep the working range
    inside roughly 0.2–2.4 V and take medians (already in P2-T06's scope).

### A5 — SHT45 air temperature / humidity breakout

* **Serves:** HW-010; P2-T08.
* **Quantity 2:** one for the Leaf node, one as a bench reference (it is also
  the frost-guard input that DEVELOPMENT finding 8 depends on, so you want to
  cross-check two parts).
* **Primary:** Adafruit SHT45 breakout (STEMMA QT / Qwiic), Mechasolution
  ₩28,000 inc VAT, goodsNo 606212 —
  [search: SHT](https://mechasolution.com/goods/goods_search.php?keyword=SHT)
  **[search; name and price read from that page 2026-09-27]**.
* **Alternatives**

  | Option | Price | Choose this when… |
  |---|---|---|
  | adafruit.com #5665 | **$12.50 [verified](https://www.adafruit.com/product/5665)** | you are placing an Adafruit order anyway (e.g. for the SCD41, A17). ₩17,000 equivalent versus ₩28,000 locally — the saving only survives if shipping is shared across several items. |
  | Bare SHT45-AD1B-R3 from Mouser Korea | [search](https://www.mouser.kr/c/?q=SHT45) **[unverified]** | you are at P2-T13 and need the actual production part on a Tendrix PCB. Useless on a breadboard: DFN-4, 1.5×1.5 mm. |
  | SHT40 / SHT41 breakouts | cheaper | you only need a rough reading. **Not** for this project: HW-010 names the SHT45 specifically, and the 40/41 have wider tolerance, so your bench numbers would not represent the product. |

* **Watch out for** SHT4x is a **1.08–3.6 V** part. Do not put it on a 5 V bus.
  Fixed I²C address 0x44 (0x45 on some variants) — two on one bus needs a mux or
  the 0x45 variant. Self-heating: the on-chip heater must stay off for ambient
  readings.

### A6 — VEML7700 ambient light breakout

* **Serves:** HW-010; P2-T08. **Quantity 2** (Leaf plus a reference).
* **Primary:** DFRobot **SEN0228** I²C VEML7700 module, Eleparts ₩13,200 ex VAT
  (₩14,520 inc) —
  [search: VEML7700](https://www.eleparts.co.kr/goods/search?search_text=VEML7700)
  **[search; read 2026-09-27]**.
* **Alternatives**

  | Option | Price | Choose this when… |
  |---|---|---|
  | adafruit.com #4162 | **$4.95 [verified](https://www.adafruit.com/product/4162)** | you have an Adafruit order going. Cheapest per part by a wide margin. |
  | Bare Vishay VEML7700-TR / -TT | ₩1,427–2,536 ex VAT at Eleparts **[search]** | P2-T13 BOM work. Also the cheapest way to see the real production cost. |
  | BH1750 module | ~₩2,000–4,000 est | never, for this project. It is cheaper but noticeably worse below ~10 lux, and HW-010 names the VEML7700. |

* **Watch out for** 3.3 V part; the module's I²C pull-ups may be to 5 V on some
  clones. The VEML7700 has no address pin (fixed 0x10), so two on one bus needs
  a mux.

### A7–A9 — Batteries and holders

* **Serves:** HW-001 (2×AA Li-FeS₂, ≥ 12 months), HW-024 (2×AAA Li-FeS₂,
  ≥ 24 months); P2-T02, P2-T04 battery measurement.
* **Quantity:** 8 AA (four node-sets) and 4 AAA (two Guard sets) so you can run
  a 7-day bench test without cannibalising the measurement rig.
* **Primary:** Energizer **L91** (AA) and **L92** (AAA) lithium iron disulfide,
  Coupang — [search: 에너자이저 L91](https://www.coupang.com/np/search?q=%EC%97%90%EB%84%88%EC%9E%90%EC%9D%B4%EC%A0%80%20L91)
  **[unverified — Coupang blocks automated fetching]**, ~₩4,500/cell est.
* **Alternative:** alkaline AA for the first week of bring-up only (₩1,000/cell),
  while you are flashing and rebooting constantly and will flatten cells anyway.
* **Watch out for**
  * Alkaline AA cannot meet HW-001. Its capacity collapses at high pulse current
    and at low temperature — exactly the ESP-NOW transmit burst on a cold
    balcony. Any 12-month claim measured on alkaline is not transferable.
  * Do **not** substitute 14500 Li-ion. 4.2 V nominal will exceed the module's
    absolute maximum without a regulator, and the self-discharge and cold
    behaviour are wrong for a 12-month unattended node.
  * Buy holders with **leads**, not PCB-mount holders, for bench work.

### A15–A16 — Leak sensing and potting

* **Serves:** HW-020 (pad or 1 m cable), HW-022 (piezo), HW-002 (potting);
  P2-T07.
* **Quantity 2** so you can compare the pad and the rope variants that HW-020
  offers as alternatives.
* **Primary:** AliExpress "water leak detection rope / cable sensor", $3–6 est
  **[unverified]**, 1–3 weeks; plus bare FR4 or stainless screws for a hand-made
  interdigitated pad.
* **Watch out for** most commercial leak cables are designed for a mains-powered
  panel and pull continuous current through the sense loop. HW-021 requires wake
  on a GPIO interrupt with no polling, so you need a high-impedance sense that
  costs nothing while dry — expect to design this rather than buy it, and use
  the purchased cable only as a mechanical reference.

---

## 3. Stage B — valve and pump bench

Needed for P2-T09 (`fw-stem`), P2-T11 (Sprout Solo, 7 days, 2 pots, tank) and
P2-T12 (flow meters).

| # | Item | Qty | Unit (₩, inc VAT) | Line |
|---|---|---|---|---|
| B1 | 12 V DC **normally-closed** solenoid valve, 1/2" | 3 | 9,000 est | 27,000 |
| B2 | Low-side driver parts: logic-level N-MOSFETs, flyback diodes, pull-downs, shunts | — | 20,000 est | 20,000 |
| B3 | DFRobot Gravity MOSFET Power Controller (fast path) | 3 | 6,900 | 20,700 |
| B4 | Current-sense parts (INA180 / INA219 breakout) | 3 | 5,000 est | 15,000 |
| B5 | TPS3823-class watchdog + SOT-23-5 adapter | 5 | 2,000 est | 10,000 |
| B6 | 12 V 3 A PSU, 5.5×2.1 barrel | 2 | 15,000 est | 30,000 |
| B7 | 12 V diaphragm pump, self-priming, 1–3 L/min | 1 | 22,000 est | 22,000 |
| B8 | 10 L tank / jerry can with lid | 1 | 15,000 est | 15,000 |
| B9 | Submersible 0–5 kPa level sensor, 0.5–4.5 V | 1 | 25,000 est | 25,000 |
| B10 | Float switch (low level) | 2 | 5,000 est | 10,000 |
| B11 | Flow meters for P2-T12: YF-S201 control + YF-S401 + P4310 | 3 | see §5 | 35,700 |
| B12 | B.I.O-TECH FCH-m-POM 0.01–1.0 L/min (decision, see §5) | 1 | 180,000 est | 180,000 |
| B13 | 4 mm microtube 20 m, PC emitters 1/2/4 L/h ×20, stakes | — | 35,000 est | 35,000 |
| B14 | 120-mesh filter + 1.5 bar pressure regulator + backflow preventer | 1 set | 40,000 est | 40,000 |
| B15 | Barbs, tees, clamps, PTFE tape | — | 15,000 est | 15,000 |
| | **Subtotal (comfortable)** | | | **₩500,400 (~$368)** |

Minimum path: drop B3 and B12, 2 valves, 1 PSU, 1 float switch, lighter
plumbing → **₩244,000**. Dropping B12 is a real engineering decision, not a
saving — see §5.

---

### B1 — 12 V normally-closed solenoid valves

* **Serves:** HW-036, HW-050, HW-031; P2-T09, P2-T11.
* **Quantity 3, and why:** Stem-2 has two valve outputs, and DEVELOPMENT
  finding 2 (close verification, DEC-017) needs a **master** valve upstream to
  be exercised at all. Two zones + one master is the smallest set that can
  reproduce the stuck-valve case that the Terrarium scenario catches.
* **Primary:** AliExpress 1/2" plastic 12 V DC NC solenoid valve, $4–8 each est
  — [search: 12V DC solenoid valve normally closed](https://www.aliexpress.com/w/wholesale-12v-dc-solenoid-valve-normally-closed.html)
  **[link resolves; prices are JS-rendered so the figures above are estimates]**.
  1–3 weeks — order on day one.
* **Alternatives**

  | Option | Price | Choose this when… |
  |---|---|---|
  | KCC **KAB21-02-02-12V** brass 2-port, Eleparts | ₩33,090.91 ex VAT (₩36,400 inc) — **[search](https://www.eleparts.co.kr/goods/search?search_text=%EC%86%94%EB%A0%88%EB%85%B8%EC%9D%B4%EB%93%9C%20%EB%B0%B8%EB%B8%8C%2012V)**, read 2026-09-27 | you cannot wait for AliExpress, or you want an industrial valve with a datasheet so the HW-036 ≤ 500 mA coil budget is a fact rather than a guess. Four times the price; buy one of these plus two cheap ones. |
  | Coupang 정원용 전자밸브 / 12V 솔레노이드 | ₩12,000–25,000 est — [search](https://www.coupang.com/np/search?q=12V%20%EC%86%94%EB%A0%88%EB%85%B8%EC%9D%B4%EB%93%9C%20%EB%B0%B8%EB%B8%8C) **[unverified]** | you need a valve tomorrow. Listings rarely state coil current or NC/NO reliably — measure the coil resistance on arrival. |
  | CROUZET valves at Eleparts | ₩259,000–363,272 ex VAT, out of stock **[search]** | never, for a prototype. Listed only so you recognise them and skip them. |

* **Watch out for**
  * **NC vs NO.** HW-036 and HW-033 both depend on *normally closed*: with the
    board unpowered or in reset, water must not flow. A normally-open valve
    inverts the whole safety argument. Many listings say only "2 way" — confirm
    NC explicitly, then confirm it physically with 12 V off.
  * **Latching / bistable valves.** Battery-powered garden timers use 3–6 V
    latching valves that need a reversed-polarity **pulse**, not continuous
    drive. A low-side N-MOSFET cannot operate one, and the spec's
    outputs-off-by-default guarantee (HW-033) does not hold for a latching valve
    because it stays where it was. Reject anything described as latching,
    bistable or "pulse".
  * **24 V AC.** Most hardware-store irrigation solenoids are 24 V AC. They will
    not work and the board has no mains/AC path by design (HW-030).
  * **Inrush.** A 12 V/500 mA coil draws 2–3× that for the first few ms, and
    coil resistance falls as it warms. Size B6 for the worst case (2 valves +
    pump) and confirm the MOSFET's pulsed rating, not just its continuous one.
  * Check the coil resistance: ≥ 24 Ω for the HW-036 500 mA ceiling at 12 V.

### B2–B4 — Low-side driver and current sense

* **Serves:** HW-032, HW-033; P2-T09.
* **Primary (recommended):** build it on perfboard. Logic-level N-MOSFET
  (IRLZ44N for convenience, or AO3400 / IRLML6344 for the real BOM), 10 kΩ gate
  pull-down **to ground at the gate** (HW-033), SS34 or 1N4007 flyback across
  each coil, 0.1 Ω shunt + INA180 per output for HW-032. Parts from
  [Eleparts](https://www.eleparts.co.kr/goods/search?search_text=IRLZ44N)
  **[search]** or LCSC. ~₩20,000 total.
* **Alternatives**

  | Option | Price | Choose this when… |
  |---|---|---|
  | DFRobot **Gravity MOSFET Power Controller**, Mechasolution goodsNo 539634 | ₩6,270 inc VAT — **[search](https://mechasolution.com/goods/goods_search.php?keyword=MOSFET)**, read 2026-09-27 | you want the valve bench running this week and will build the real driver later. **Add your own flyback diode** and verify there is a gate pull-down before trusting HW-033. No current sense, so HW-032 stays unproven. |
  | Generic AliExpress "4-channel MOSFET module" | $2–4 est **[unverified]** | you want four channels cheaply for a Stem-6 mock-up. Same caveats as above, plus check which FET is fitted. |
  | Relay module | ₩3,000–8,000 est | **never here.** A relay board cannot do per-output current sense (HW-032), its coil-side default state is not what HW-033 describes, and the mechanical contacts hide the electrical faults you are trying to detect. |

* **Watch out for**
  * **The "IRF520 MOSFET module" fits a non-logic-level FET.** Its gate
    threshold can be as high as 4 V, so a 3.3 V C6 GPIO leaves it partly on: it
    heats, the valve buzzes, and the current-sense readings are nonsense. Use a
    logic-level part (`IRLZ`, `AO3400`, `IRLML`) only.
  * Without a gate pull-down the output state during reset, brown-out and
    flashing is undefined — which is precisely the failure HW-033 exists to
    prevent. Verify it with a meter, gate to ground, board unpowered.
  * Flyback diodes are not optional. The first valve turn-off without one can
    destroy the MOSFET and, on a breadboard, reset the C6.

### B5 — External hardware watchdog

* **Serves:** HW-034; P2-T09 ("firmware hang command → watchdog reset, outputs
  off < 2 s").
* **Quantity 5** — they are cheap, SOT-23-5, and you will destroy two learning
  to solder them to an adapter.
* **Primary:** TPS3823-33DBVR (or TPS3823A) from LCSC —
  [search: TPS3823](https://www.lcsc.com/search?q=TPS3823) **[search]**, $0.4–1.5
  each est. Also [Mouser Korea](https://www.mouser.kr/c/?q=TPS3823) **[unverified]**
  and [Eleparts](https://www.eleparts.co.kr/goods/search?search_text=TPS3823) **[search]**.
* **Alternatives:** MAX6369/MAX6746 family (more timeout options, more
  expensive) — choose when you want a selectable timeout on the bench rather
  than the TPS3823's fixed ~200 ms. A 555 or an ATtiny as a watchdog — choose
  never; the point of HW-034 is that the watchdog is *not* running your firmware.
* **Watch out for** the TPS3823 also asserts reset on brown-out, which is what
  you want; but its watchdog timeout is short (~200 ms typical), so the
  supervisor task must kick it reliably even during flash writes. Plan the kick
  interval before you solder it in, and remember P2-T09 says only the supervisor
  task may kick it.

### B7–B10 — Pump, tank, level sensing

* **Serves:** HW-054, HW-055; P2-T11 (Sprout Tank bench, 7 days), 10 §10.3
  ("pump never runs dry > 5 s").
* **Primary:** 12 V diaphragm self-priming pump 1–3 L/min from Coupang —
  [search: 12V 다이어프램 펌프](https://www.coupang.com/np/search?q=12V%20%EB%8B%A4%EC%9D%B4%EC%96%B4%ED%94%84%EB%9E%A8%20%ED%8E%8C%ED%8E%84) **[unverified]**,
  ₩15,000–30,000 est. 10 L jerry can from Coupang, ₩10,000–20,000 est.
  Submersible 0–5 kPa 0.5–4.5 V level transducer from AliExpress —
  [search](https://www.aliexpress.com/w/wholesale-0-5kpa-level-sensor-0.5-4.5V.html)
  **[link resolves; price estimate $12–20]**, 1–3 weeks.
* **Alternatives**

  | Option | Choose this when… |
  |---|---|
  | Float switch only (₩5,000 est, Coupang/AliExpress) | you want the cheapest path that still satisfies HW-054's "or float switch (low-level only)". You lose the continuous tank level that Heartwood uses for its tank-low gradient, and you lose the tank-weight flow inference in §5 — so this saves ₩20,000 and costs you a flow-measurement option. |
  | Eleparts 액체레벨센서 / 비접촉 수위센서 (₩11,000–75,900, **[search](https://www.eleparts.co.kr/goods/search?search_text=%EC%88%98%EC%9C%84%EC%84%BC%EC%84%9C)**) | you want a local, documented part in days rather than an AliExpress transducer in weeks. The 21.3 cm Adafruit liquid-level sensor at ₩75,900 is analogue-continuous and honest about its specs. |
  | Load cell under the tank (₩15,000 est for a 20 kg cell + HX711) | you want tank contents by **weight**. Strictly better than pressure for the low-flow problem (see §5), immune to foam and probe fouling, and it doubles as the P2-T06 / P5-T02 reference scale. Strongly worth adding. |

* **Watch out for**
  * Most cheap "level transmitters" are 4–20 mA or 0–10 V. HW-035 specifies a
    **0.5–4.5 V** analogue input. Read the output spec, not the title.
  * 0.5–4.5 V will not go straight into a C6 ADC pin (0–3.3 V, and the usable
    linear range is narrower). Plan a divider; that divider is part of the
    HW-035 input design, so get it on the bench now.
  * Pump current: many "12 V 5 L/min" pumps draw 2–4 A at stall, above HW-036's
    1.5 A pump ceiling. Read the rated current; prefer a pump whose datasheet
    states ≤ 1.5 A. Pumps with a built-in pressure switch cycle on and off at
    low flow, which will produce confusing flow-meter traces.

### B13–B14 — Plumbing

* **Serves:** HW-051, HW-052, HW-056; P2-T11, P2-T12.
* **Primary:** Coupang / a garden shop for 4 mm microtube, pressure-compensating
  emitters at 1, 2 and 4 L/h, stakes, a 120-mesh filter and a 1.5 bar regulator;
  AliExpress for a backflow preventer if the local ones are all 3/4" garden
  thread. [Coupang search: 점적관수 키트](https://www.coupang.com/np/search?q=%EC%A0%90%EC%A0%81%EA%B4%80%EC%88%98%20%ED%82%A4%ED%8A%B8) **[unverified]**.
* **Watch out for**
  * **Pressure-compensating emitters need pressure.** PC emitters typically
    regulate from ~1 bar. A gravity tank at 0.5 m head is 0.05 bar, so on the
    Sprout Tank bench PC emitters will simply not flow at their rated rate. Buy
    **both** PC and plain emitters: PC for the mains/pump line, plain for the
    gravity case. This directly affects the expected-flow figure that
    Heartwood's thresholds are scaled from (DEC-018).
  * Tube size mismatch: the low-flow meters in §5 have 6 mm or G1/8 ports, not
    4 mm microtube. Buy 6 mm tube and 6→4 mm reducers as well, or the meters
    cannot be plumbed at all.
  * A backflow preventer is mandatory on any mains connection (HW-051) and in
    Korea it must be a certified device — buy a proper one, do not improvise a
    check valve, even on the bench.

---

## 4. Stage C — Grove Hub (Raspberry Pi)

Needed for P1-T16b (measure on the target) and all hub-side work; HW-040,
HW-041, HW-042, HW-044, HW-045.

| # | Item | Qty | Unit (₩, inc VAT) | Line |
|---|---|---|---|---|
| C1 | Raspberry Pi 5, 8 GB | 1 | 250,000 | 250,000 |
| C2 | NVMe HAT (M.2 2280, PCIe) | 1 | 35,000 est | 35,000 |
| C3 | 256 GB NVMe SSD | 1 | 35,000 est | 35,000 |
| C4 | A2 microSD 64 GB (boot/recovery) | 1 | 15,000 est | 15,000 |
| C5 | Official 27 W USB-C PD supply | 1 | 19,000 | 19,000 |
| C6 | Active cooler | 1 | 9,000 est | 9,000 |
| C7 | Case | 1 | 13,000 est | 13,000 |
| C8 | RTC backup cell (HW-042) | 1 | 8,000 est | 8,000 |
| C9 | Ethernet cable, microSD reader | — | 10,000 est | 10,000 |
| C10 | *Optional:* UPS HAT (HW-043) | 1 | 55,000 est | 55,000 |
| | **Subtotal (comfortable, incl. C10)** | | | **₩449,000 (~$330)** |

Minimum path: Pi 5 8 GB at street price + microSD only + PSU + cooler →
**₩243,000**. Adequate for P1-T16b's RAM/CPU/boot-time numbers, but the SQLite
write load from Rings on a microSD will not represent the product.

### C1 — Raspberry Pi 5

* **Serves:** HW-040 ("pilot: Raspberry Pi 5 + NVMe"), HW-044, HW-045; P1-T16b.
* **Quantity 1.**
* **Prices found on 2026-09-27** — this part varies wildly by channel, so shop it:

  | Source | 4 GB | 8 GB | Notes |
  |---|---|---|---|
  | ICbanQ **[verified](https://www.icbanq.com/A02_product/totalSearchList.do?hdKeyword=%EB%9D%BC%EC%A6%88%EB%B2%A0%EB%A6%AC%ED%8C%8C%EC%9D%B4%205)** | ₩198,000 (same-day) | ₩293,000 (1–2 days) | 16 GB ₩513,000, 2 GB on 8-week lead |
  | Eleparts **[search](https://www.eleparts.co.kr/goods/search?search_text=Raspberry%20Pi%205)** | — | ₩291,000 | CM5 development kit ₩358,000, restocking |
  | DeviceMart | — | price not readable (JS) | product page **[verified resolves](https://www.devicemart.co.kr/goods/view?no=15215449)** |
  | Marketplaces (11st catalogue, RS Korea) | — | ₩178,170 / ₩245,340 **[from search results, not fetched]** | cheapest, but check it is the genuine board and has a warranty |

  Budget **₩250,000** and expect to pay between ₩180,000 and ₩293,000.
* **Alternatives**

  | Option | Choose this when… |
  |---|---|
  | 4 GB instead of 8 GB | only if you find it well under ₩150,000. At ICbanQ's ₩198,000 vs ₩293,000 the 8 GB is the better buy per GB, and the hub runs Vein, Cambium, Heartwood, Rings, Pollen and Graft concurrently — NFR headroom matters. |
  | **CM5 development kit**, ₩358,000 (Eleparts **[search]**) | you are starting the P2-T13 Grove Hub carrier design *now*. HW-040 makes CM5 the production target and the Pi 5 the pilot platform, so the CM5 is not needed until there is a carrier schematic. Defer. |
  | Pi 4 you already own | **use it now for P1-T16a**: `scripts/hub-smoke-test.sh` proves the arm64 package installs, the users and units are right, the services authenticate and pairing works — all architecture-portable, and the first run of that build outside CI. It needs 64-bit Raspberry Pi OS (`dpkg --print-architecture` must say `arm64`). Do **not** use it for P1-T16b's measurements: different SoC (BCM2711/A72, no RP1), no RTC (HW-042), and SD rather than eMMC/NVMe, so the numbers would be filed against hardware that will never ship. |

* **Watch out for** the Pi 5 needs a 5 V/5 A PD supply to enable full USB
  current; a generic 5 V/3 A phone charger will boot it but throttle USB and
  produce misleading power/stability results. `bcm2835_wdt` (HW-045) is present
  on the Pi 5 — confirm it enumerates before designing the systemd feed.

### C2–C4 — Storage

* **Serves:** HW-040; P1-T16b, and the Rings history store.
* **Primary:** NVMe HAT + 256 GB NVMe. **Choose this** because Rings writes
  continuously and microSD wear-out is the classic way a Pi-based appliance dies
  in the field; HW-040 names NVMe for the pilot.
* **Alternative:** A2 microSD only — choose this if C1 already blew the budget
  and you accept that P1-T16b's I/O numbers will be pessimistic and its endurance
  story untested. Buy the microSD regardless, as a recovery boot medium.
* **Watch out for** HAT/SSD compatibility: some NVMe drives (particularly QLC
  and certain Phison controllers) are known not to train on the Pi 5's single
  PCIe lane. Check the HAT vendor's tested-drive list before buying the SSD.

### C5–C8 — Power, cooling, RTC

* **Primary:** Mechasolution 5.1 V 5 A 27 W PD adapter ₩19,000 (goodsNo 608643)
  or 5 V 5 A 45 W with cable ₩16,500 (goodsNo 606831) —
  **[search](https://mechasolution.com/goods/goods_search.php?keyword=%EB%9D%BC%EC%A6%88%EB%B2%A0%EB%A6%AC%ED%8C%8C%EC%9D%B45)**,
  read 2026-09-27.
* **Serves:** HW-043 (USB-C PD), HW-042 (RTC with backup cell — the Pi 5 has an
  RTC and a battery connector, so this is a ₩8,000 cell, not a HAT).
* **Optional UPS (HW-043, S priority):** a Pi 5 UPS HAT, ₩40,000–60,000 est.
  **Choose it now** if you intend to test the "hub keeps running ≥ 15 min"
  requirement during Phase 2 rather than Phase 5; otherwise defer — the Nursery
  rig's power-cut fault injection (P5-T01) is where it earns its place.

### Grove radio

No purchase: HW-041's Grove radio is an ESP32-C6 on USB-serial, so use one of
the six Stage A boards. Budget ₩0, and remember it consumes one of the six.

---

## 5. Flow meters — the P2-T12 comparison

This is the one genuinely open hardware question. DEVELOPMENT finding 1: home
drip zones run **0.07–0.3 L/min**, and HW-053 asks for resolution down to
0.1 L/min (the spec text elsewhere frames the useful band as roughly
0.03–2 L/min). The ubiquitous hobby meter starts around 1 L/min and is
therefore useless for a single-pot zone.

### Candidates

| Candidate | Principle | Min flow | Max flow | Port | Pulses/L | Price | Availability | Verdict |
|---|---|---|---|---|---|---|---|---|
| **YF-S201** | Hall-effect turbine | ~1 L/min | 30 L/min | G1/2 | ~450 | ₩7,000 / $3 est **[unverified]** | AliExpress 1–3 wk; Coupang | **Buy 1 as a control.** Not a candidate — it exists in the test to demonstrate, with numbers, why it fails at 0.07–0.3 L/min. |
| **YF-S401** | Hall-effect turbine, small bore | 0.3 L/min (some datasheets claim ±2 % from 0.15 L/min) | 6 L/min | G1/8, 5–24 V, NPN | ~5,880 | $3–5 est; also [DFRobot](https://www.dfrobot.com/product-1531.html) **[from search results, not fetched]** | AliExpress 1–3 wk | **Buy.** Cheapest part that might reach the bottom of the band. The 5,880 pulses/L K-factor is the real advantage: even near its minimum you get usable pulse density in a 60 s window. |
| **한진데이타 P4310** "피팅타입 0.3–3 L 유량센서" | Hall-effect turbine, push-fit | 0.3 L/min | 3 L/min | one-touch fitting | not published | **₩19,700 ex VAT** — [verified](https://www.eleparts.co.kr/goods/view?no=5980083) | Eleparts, ~3 days | **Buy.** Local, in stock, and its stated range is exactly the interesting band. Best-value serious candidate. |
| **한진데이타 YM-401A (P0303-1)** rotor meter | Hall-effect rotor | not published | not published | not published | not published | **₩19,800 ex VAT** — [verified](https://www.eleparts.co.kr/goods/view?no=515354) | Eleparts, ~3 days | **Optional third buy.** Same price as the P4310 and locally available; worth adding only if you can get its range from the vendor first. |
| **Gems FT-110** | Hall-effect turbine, industrial | **0.5 L/min** (some part numbers 1.0) | 30 L/min | 1/4"–1/2" | 1,925–12,000 | $40–70 est | Mouser / RS Korea | **Skip.** Confirmed minimum flow is *worse* than the YF-S401 at ten times the price. Listed because it is the obvious "buy the proper one" instinct, and here that instinct is wrong. |
| **B.I.O-TECH FCH-m-POM** (also FCH-m-PP-narrow) | Precision low-flow turbine | **0.01 L/min** (PP-narrow: 0.015) | 1.0 L/min (PP-narrow 0.8) | 2 × 6 mm tube, NPN open collector, −20…80 °C | high (not published on the page) | quote; **€90–150 est** | B.I.O-TECH Germany / Conrad; 2–4 weeks + quote | **Buy one if the budget allows.** [verified spec page](https://www.btflowmeter.com/en/flow-meter-products/flow-meters-lowflow-flowmeters-low-flow-turbine-flow-meter-fuel-flow-meters-diesel-fuel-flow-meter-watermeters-paddlewheel-flow-meter-oil-flow-meter-oilflowmeter-waterflowmeter-water-meters-turbineflowmeter-oilflowmeter/low-flow-flowmeters-fch-m-pom-series-0002-8-lpm/fch-m-pom-10-lpm-97478038.html). This is the **only** candidate whose published minimum is below 0.07 L/min. Note the older FCH-M-PP-LC is [discontinued at Rapid](https://www.rapidonline.com/bio-tech-fch-m-pp-lc-aggressive-chemical-low-flow-flowmeter-50-0028) **[verified]**, so buy the current POM/PP part direct. |
| **Titan OG1** | Oval gear, positive displacement | 0.1 L/min on water (0.01 on 30 cSt oil) | 1.0 L/min | 1/4" | — | £250–400 est, quote | UK, quote | **Skip for the prototype**, record as the production fallback if the FCH turbine silts up. Positive displacement is inherently immune to the low-Reynolds stall that kills turbines at low flow. |
| **Sensirion SLF3S-xxxx / LD20** | Thermal microfluidic, I²C | ~0.0004 L/min | **0.04 L/min** | 1/8" / tube | digital | $60–200 est | Mouser Korea | **Unsuitable.** Maximum 0.04 L/min = 2.4 L/h covers one or two emitters, not a zone at 0.07–0.3 L/min. Listed so it is not rediscovered later. |
| **Tank level or weight integration** | Not a meter | no minimum | — | — | — | **₩0 extra** (B9/B10, or a ₩15,000 load cell) | already buying | **Recommended complement.** On tank sites, dispensed volume from a level or weight delta over a 2-minute run gives flow to roughly ±20 % with no minimum flow at all. It cannot see a stuck-open valve downstream of the tank while the pump is off. |
| **Pump run-time inference** | Not a meter | — | — | — | — | ₩0 | — | **Complement for Sprout Tank.** A diaphragm pump is near-positive-displacement, so volume ∝ on-time once calibrated. Detects a dry line and a blocked line, not a stuck-open downstream valve. |

### What to actually buy for P2-T12

**Buy three, plus a control:** YF-S201 (control), **YF-S401**, **P4310**, and —
if the quote comes in under about ₩250,000 — one **FCH-m-POM 0.01–1.0 L/min**.
Also plumb the tank-weight method in the same rig, since it costs nothing and is
the fallback.

Test method (already defined by P2-T12): 0.05, 0.1, 0.3 and 1 L/min against a
500 mL measuring cylinder and a stopwatch, five runs each, recording
**start-of-registration** (the flow at which the meter first produces stable
pulses) as well as accuracy. Start-of-registration, not the datasheet minimum,
is what `meter_min_lpm` must be set from.

### The honest expected outcome

It is likely that **nothing under roughly ₩50,000 resolves 0.07 L/min**, and the
spec already anticipates that: HW-053 says "zones below the meter's minimum run
without flow checks", and DEC-018 already scales thresholds from expected flow
and skips checks the meter cannot resolve.

So the probable decision from P2-T12 is: set `meter_min_lpm` to the measured
start-of-registration of the P4310 or YF-S401 — expect **0.25–0.4 L/min** — and
**formally disable flow checks for single-pot Sprout zones**, as the Phase 2
exit criterion explicitly permits. The compensating controls are already in the
design and do not depend on a meter: close verification (DEC-017), leak
detection (HW-020/021), the 20-minute absolute cap and the valve lease (FW-050s),
and daily budgets.

Buy the FCH-m-POM only if flow checks on Sprout zones are considered a
must-have for v1. At €90–150 per unit it roughly doubles the Sprout Tank
hardware cost target of ≤ $65 (§3.8), so it is far more likely to be a Garden
option than a Sprout part — which is itself a useful thing for P2-T12 to
conclude.

---

## 6. Stage D — measurement and lab gear

| # | Item | Qty | Unit (₩, inc VAT) | Line |
|---|---|---|---|---|
| D1 | Nordic Power Profiler Kit II (PPK2) | 1 | 181,800 | 181,800 |
| D2 | Bench PSU, 30 V 5 A, constant-current | 1 | 110,000 est | 110,000 |
| D3 | Multimeter, true-RMS, µA and 10 A ranges | 1 | 90,000 est | 90,000 |
| D4 | Kitchen scale, 0.1 g / 3 kg | 1 | 30,000 est | 30,000 |
| D5 | Parcel scale, 1 g / 15 kg (whole pots) | 1 | 25,000 est | 25,000 |
| D6 | 500 mL measuring cylinder, 2 L jug, stopwatch | — | 18,000 est | 18,000 |
| D7 | *Optional:* 8-channel USB logic analyser | 1 | 15,000 est | 15,000 |
| | **Subtotal (comfortable)** | | | **₩469,800 (~$345)** |

Minimum path: PPK2 + a cheap DMM + the 15 kg scale + the cylinder →
**₩238,000**. The PPK2 is not optional; see below.

### D1 — Power profiler

* **Serves:** HW-001, NFR-007; **P2-T02**, whose exit criterion is "Root average
  current measured ≤ 20 µA at 10-min interval".
* **Primary:** Nordic **PPK2**. Two channels to buy it:

  | Source | Price | Notes |
  |---|---|---|
  | Eleparts | **₩165,272.73 ex VAT** (₩181,800 inc) — [verified](https://www.eleparts.co.kr/goods/view?no=17597381) | domestic, ~3 days, invoice in KRW. Also a second listing, [no=18384476](https://www.eleparts.co.kr/goods/view?no=18384476) **[verified resolves, price not shown]**. |
  | adafruit.com #5048 | **$99.95 [verified](https://www.adafruit.com/product/5048)** | ~₩136,000 before international shipping and customs. Cheaper if you are already shipping an Adafruit order; roughly a wash once shipping is added, and 1–2 weeks slower. |

* **Alternatives**

  | Option | Price | Why over the primary / choose this when… |
  |---|---|---|
  | **Joulescope JS220** | ~$999 **[verified from the product page](https://www.joulescope.com/products/js220-joulescope-precision-energy-analyzer)** | choose it only if you also intend to characterise the transmit-burst waveform in detail (much better bandwidth and dynamic range, simultaneous voltage). Overkill for a ≤ 20 µA average measurement, and five times the price. |
  | INA219 / INA226 breakout + shunt | ₩5,000–10,000 est | choose it for the *awake* current only. **It cannot do the job:** resolving ~10 µA sleep current while also covering ~100 mA transmit bursts needs about five decades of dynamic range, which a single fixed shunt does not give. A P2-T02 number produced this way would not support the HW-001 12-month claim. |
  | DMM in µA mode | — | no. Burden voltage in the µA range on a cheap DMM will brown out the module, and a DMM cannot integrate a duty-cycled load into an average. |

* **Watch out for** see A2: the PPK2 will faithfully measure the DevKitC-1's
  USB bridge and LDO, not the ESP32-C6. Measure a bare module.

### D4–D5 — Scales

* **Serves:** P2-T06 (probe calibration against "a reference (weighing
  method)"), and later P5-T02's reference scale.
* **What resolution is actually needed:** for a ~1 kg potted plant, ±3 VWC
  points on ~700 mL of substrate is roughly ±20 g of water; a full wet–dry cycle
  moves several hundred grams. **1 g resolution at 15 kg is sufficient**, and a
  0.1 g/3 kg kitchen scale is a comfortable extra.
* **Watch out for** the instinct to buy a 0.01 g jeweller's scale. Those top out
  at 200–500 g and cannot take a pot at all. Do not pay for resolution you
  cannot use; do check the scale holds its reading (no auto-off after 30 s),
  because a wet–dry cycle is logged over days.

### D2–D3 — Bench PSU and multimeter

* **Serves:** all of Stage B. A current-limited bench supply is what stops a
  gate-drive mistake from destroying a valve coil or the C6, and it is how you
  measure valve inrush (B1 watch-out) safely.
* **Alternative:** skip the bench PSU and use the 12 V wall adapter (B6) →
  choose this only if you accept that the first driver error will probably cost
  you a MOSFET and possibly a board. ₩110,000 is cheap insurance here.

---

## 7. Stage E — Nursery HIL rig (deferred, P5-T01)

**Do not buy this yet.** P5-T01 depends on P2-T09 and P2-T12, so the rig's
flow meter and Stem are both undecided until Phase 2 closes. Listed so the money
is anticipated.

Per spec 10 §10.3, the rig needs: Grove Hub or Pi 5 · Stem-6 · 2 × 12 V NC
valves · master valve · the low-flow meter chosen in P2-T12 · pump + 10 L tank
with level sensor · 2 Root probes in pots of potting mix · 1 Guard on a tray ·
a relay to open a **bypass line** (simulated stuck valve) · a controllable water
spill onto the Guard pad. P5-T01 adds USB-controlled relays for fault injection
(bypass, spill pump, power cut to hub and Stem).

| Item | Est. cost | Note |
|---|---|---|
| Hub, Stem-6, valves, pump, tank, level sensor | ₩0 | reuse Stage B/C, or the P2-T13 prototype boards |
| 4–8 channel USB-controlled relay board | ₩20,000–40,000 est | fault injection |
| Extra master valve + bypass line plumbing | ₩40,000 est | the stuck-valve test |
| Spill pump + spill manifold over the Guard pad | ₩30,000 est | leak test |
| Drainage tray, pots, potting mix, plant stock | ₩60,000 est | |
| Reference scale on the rig | ₩0 | reuse D5 |
| Switchable power for hub and Stem | ₩40,000–80,000 est | **see watch-out** |
| Self-hosted GitHub Actions runner (spare mini PC or a second Pi) | ₩0–200,000 | P5-T02 nightly job |
| **Total** | **₩250,000–400,000 est** | excluding prototype PCBs |

**Watch out for** the power-cut fault injection. Switching **mains** with a
hobby relay board on a bench covered in water is the single most dangerous thing
in this whole plan. Cut power on the **low-voltage side** instead — switch the
Pi's 5 V input and the Stem's 12 V input — or use a commercial smart plug with a
local API. Do not build a mains relay board.

---

## 8. Decisions this list leaves open

1. **DEC-016 — `esp-hal` bare-metal vs `esp-idf-svc` fallback.** No board choice
   is blocked: both run on the same DevKitC-1. Two consequences, though. (a) Buy
   **N8 (8 MB) flash everywhere** — an `esp-idf-svc` image plus A/B OTA plus the
   storage partition may not fit N4, and this is cheap insurance for ~₩1,000 per
   board. (b) The decision cannot be made until the Stage D profiler and the
   Stage A bare modules are in hand, because P2-T02's exit criterion *is* the
   decision. So Stage D is on the critical path for a software decision.
2. **P2-T12 — pay for a real low-flow meter, or disable flow checks for Sprout?**
   ₩180,000 est for one FCH-m-POM versus accepting `meter_min_lpm ≈ 0.3` and
   relying on close verification (DEC-017) and leak detection. §5 recommends
   deciding *after* the cheap-meter test, not before. The kit cost targets in
   spec §3.8 make a €100 meter implausible for Sprout in any case.
3. **Pi 5 now, or CM5 now (HW-040)?** Recommended: Pi 5 now, CM5 when a carrier
   schematic exists in P2-T13. Buying the ₩358,000 CM5 kit early risks it
   sitting unused while its price falls.
4. **Bare modules now, or wait for P2-T13?** A2 buys four modules for ~₩40,000.
   They are needed for a meaningful P2-T02 regardless, so this is really a
   decision about whether to buy 4 or 10. Also decide **MINI-1 vs WROOM-1** and
   **PCB vs external antenna (`-1U`)** before the PCB layout, not after.
5. **Valve sourcing and the HW-036 current budget.** Cheap AliExpress plastic
   valves versus one documented industrial valve. Without at least one valve
   whose coil current is specified, the ≤ 500 mA figure in HW-036 stays a guess
   and the MOSFET and PSU sizing in P2-T13 is unfounded. Recommended: buy one
   documented valve and two cheap ones.
6. **Build Leaf+ in Phase 2 at all?** HW-011's SCD41 is S priority and is the
   most expensive single sensor in the project (₩25,600–37,500 bare at Eleparts,
   ₩84,545 ex VAT for the Adafruit breakout there, $49.95 direct). Deferring it
   keeps ~₩70,000 out of Stage A (line A17) and removes part of P2-T08's scope.
7. **Tank level: transducer or float switch (HW-054 allows either)?** Float-only
   is ₩20,000 cheaper and loses the continuous level that Heartwood's tank-low
   handling and the §5 volume-integration fallback both use. Consider a load
   cell instead — it serves three purposes at once.
8. **Guard sensing: pad or 1 m cable (HW-020)?** Buy one of each; the decision
   is really about which one a person can install in under 30 min (the pilot
   acceptance criterion), and that is answered by handling them.
9. **Probe potting (HW-002).** Whether to pot the bench probes at all. Unpotted
   probes will drift and eventually fail in a pot of wet substrate, which will
   look like a firmware bug during P2-T06. Budgeted in A16.
10. **Nursery power-cut method** — low-voltage switching or a smart plug (§7).
    Decide before P5-T01 buys anything.

---

## 9. Total budget

| Stage | Minimum viable | Comfortable |
|---|---|---|
| A — bench bring-up | ₩209,000 | ₩406,000 |
| B — valve/pump bench | ₩244,000 | ₩500,000 |
| C — hub | ₩243,000 | ₩449,000 |
| D — measurement | ₩238,000 | ₩470,000 |
| **A–D total** | **₩934,000 (~$687)** | **₩1,826,000 (~$1,343)** |
| E — Nursery rig (deferred) | — | ₩250,000–400,000 est |

**Minimum viable path** means: 4 dev boards instead of 6, no bare modules, 2
soil probes, one each of SHT45 and VEML7700, no SCD41, 2 valves, no
ready-made MOSFET module, two cheap flow meters and no precision meter, Pi 5
with microSD instead of NVMe, PPK2 plus a cheap meter and one scale. Every
Phase 2 exit criterion is still reachable except a defensible deep-sleep number
(needs the bare modules from A2) and a Sprout-zone flow check (needs §5's
decision).

**Comfortable path** adds spares, the Leaf+ CO₂ sensor, the precision low-flow
meter, NVMe storage, a bench PSU and a decent multimeter. The ₩892,000
difference is mostly three lines: the FCH-m-POM meter (₩180,000), the bench
PSU + multimeter (₩200,000) and the NVMe storage (₩70,000).

**Suggested order of spending:** Stage A locally + the AliExpress items on day
one; Stage D's PPK2 in the same week (it gates DEC-016); Stage C when P1-T15
lands; the rest of Stage B as P2-T09 starts; the precision flow meter only after
the cheap meters have been measured.

---

## 10. How to keep this current

* Prices and stock were read on **2026-09-27** and go stale within weeks.
  Re-check every line before ordering; treat the figures here as budgeting
  numbers, not quotes.
* When something is actually ordered, record the retailer, the price paid and the
  date in this file, and change the label from *est.* to the real figure. That
  turns this from a shopping list into the prototype BOM that P2-T13 needs.
* When P2-T12 concludes, replace §5's "expected outcome" with the measured
  start-of-registration for each meter, add the decision to
  `docs/DECISIONS.md`, and update `meter_min_lpm` and HW-053.
* When DEC-016 is settled by P2-T02, delete open decision 1 and record the
  measured awake time and average current in `docs/DEVELOPMENT.md` as P2-T02
  requires.
* Retailer URL patterns used here, in case a link rots: Eleparts
  `/goods/search?search_text=…` and `/goods/view?no=…`; DeviceMart
  `/goods/search?keyword=…` (results load by script) and `/goods/view?no=…`;
  Mechasolution `/goods/goods_search.php?keyword=…` and
  `/goods/goods_view.php?goodsNo=…`; ICbanQ
  `/A02_product/totalSearchList.do?hdKeyword=…`. Coupang and Naver 쇼핑 block
  automated fetching, so their links here are search URLs that must be opened in
  a browser.
