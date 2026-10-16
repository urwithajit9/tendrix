# Making Tendrix hardware

How a Tendrix board goes from a schematic to a box of working units, what
each step costs, and what changes when it happens in Seoul rather than
Shenzhen.

Written for somebody who has never had a circuit board made. Every term
that needs explaining is explained where it first appears, in a quoted
note like this:

> **Term** — what it means, and why you care.

Skip to §7 if you only want the plan.

> **Honesty about the numbers.** The cost ranges below come from published
> prices for international services, which are reliable, and from vendor
> marketing for Korean ones, which is not. **No Korean vendor has been
> asked for a quote yet.** §9 is the RFQ to send; until it comes back, the
> Korean figures are placeholders with the right number of digits and the
> wrong digits.

---

## 1. The four things you are buying

People say "get a board made" as if it were one purchase. It is four, and
they can be bought from four different places.

| | What it is | Who does it |
|---|---|---|
| **1. Design** | Turning the circuit into files | You, or an EE contractor |
| **2. Fabrication** | Making the bare board | A PCB fab |
| **3. Components** | Buying the chips and parts | You, the assembler, or a distributor |
| **4. Assembly** | Soldering the parts to the board | An assembly house |

> **PCB** — printed circuit board. The green (or blue, or black) rectangle.
> It is a sandwich of fibreglass and copper: the fibreglass holds things in
> place, and the copper, etched into thin lines, carries the signals. On
> its own it does nothing — it is the wiring, not the circuit.

> **Fab** — short for fabricator, the factory that makes bare boards. A fab
> does not solder anything on. What arrives is a board with holes and shiny
> pads and no components.

> **Assembly / PCBA** — printed circuit board *assembly*, the board with
> parts soldered on. "Turnkey assembly" means one vendor does steps 2, 3
> and 4 and ships you something that works.

**Buying all three from one vendor ("turnkey") is almost always right for a
first run**, because the failures at the boundaries — a part the assembler
cannot source, a footprint that does not match the part you bought — are
the expensive ones, and one vendor cannot blame another.

---

## 2. What you have to send them

This is the part that surprises people: a board is specified by a handful
of files, and that is the whole order.

> **Schematic** — the circuit as a diagram: this chip's pin 3 connects to
> that resistor connects to ground. It says *what connects to what* and
> nothing about where anything physically sits. Drawn in a tool like KiCad
> (free, open source, what the plan assumes).

> **Layout** — the physical arrangement: where each component sits on the
> rectangle and what path each copper line takes. Derived from the
> schematic, and the part that takes the skill.

> **Gerber files** — the output of the layout, one file per layer, in a
> format from 1980 that the whole industry still uses. This is what the fab
> actually reads. You do not write them by hand; the layout tool exports
> them.

> **BOM** — bill of materials. A spreadsheet: for every component, what it
> is, how many, and a part number a distributor recognises. "10 kΩ resistor"
> is not a BOM line; `Yageo RC0603FR-0710KL` is.

> **CPL / pick-and-place file** — for every component, its X/Y position and
> rotation on the board. Tells the assembly robot where to put things.

> **Layer** — a sheet of copper in the sandwich. A 2-layer board has copper
> on top and bottom; a 4-layer board has two more buried inside, usually
> dedicated to power and ground. More layers cost more and make a crowded
> or fast board much easier to route. **Tendrix's sensor boards are 2-layer
> work; the hub carrier is 4-layer.**

So the order is: Gerbers + BOM + CPL, plus a few choices (quantity, board
thickness, solder mask colour, surface finish).

> **Solder mask** — the coloured lacquer over the copper, with openings
> where parts are soldered. Its job is stopping solder from bridging
> between adjacent pads. The colour is free; green is the default because
> it is easiest to inspect.

> **Surface finish** — what the exposed copper pads are plated with so they
> do not oxidise before being soldered. **HASL** (hot air solder levelling)
> is cheapest and slightly uneven. **ENIG** (gold over nickel) is flat,
> keeps for years, and costs a few dollars more per board. For anything
> with fine-pitch parts or a long shelf life, pay for ENIG.

---

## 3. How a board is actually made

Useful to know, because it explains every cost in §5.

**Fabrication.** A large panel of copper-clad fibreglass is drilled,
plated, coated with photoresist, exposed through a mask of your layout,
etched so only your copper traces remain, then solder-masked, silkscreened
and cut into individual boards.

> **Panel** — fabs work in big sheets, typically around 450 × 600 mm, and
> cut your boards out of it. **This is why small boards are nearly free and
> big ones are not**: you are renting panel area. It is also why ordering 5
> boards and 50 boards can cost almost the same — the setup dominates.

> **Silkscreen** — the white printing: component labels, the logo, the
> polarity marks. Costs nothing and saves hours during assembly and repair.
> Put reference designators on it.

**Assembly.** A stencil lays solder paste on every pad; a pick-and-place
machine sets the components down; the whole board goes through a reflow
oven that melts the paste; then it is inspected.

> **Stencil** — a thin steel sheet with a hole over every pad, used to
> squeegee solder paste onto the board. A one-off cost per design, roughly
> $25–50, and it is charged again if you change the layout.

> **SMT** — surface-mount technology. Components sit *on* the surface and
> are placed by machine. Almost everything modern is SMT.

> **THT** — through-hole technology. Components with legs that go *through*
> the board, usually soldered by hand or by a second wave-soldering pass.
> Connectors and screw terminals are often THT because they take physical
> force. **Every THT part adds manual labour and therefore cost** — worth
> knowing when choosing a connector.

> **Reflow** — the oven pass that melts the solder paste. The board goes
> through a controlled temperature curve; parts that cannot take ~250 °C
> have to be fitted afterwards by hand.

> **AOI** — automated optical inspection. A camera checks every joint
> against the design. Standard, usually included.

> **X-ray** — inspection for joints hidden underneath a chip, which a
> camera cannot see. Needed for **BGA** parts.

> **BGA** — ball grid array, a chip whose contacts are a grid of solder
> balls on its underside. Compact, and impossible to inspect or rework
> without specialist equipment. **Avoid BGA on a first design.** The
> ESP32-C6 modules Tendrix uses are not BGA, which is one reason to use a
> module.

---

## 4. The single most useful decision: module, not chip

> **Module** — a small pre-made board carrying the radio chip, its crystal,
> its antenna and the fiddly matching circuitry, with simple pads around
> the edge. You solder the whole module onto your board like one big
> component.

The ESP32-C6 is available as a bare chip or as a module (`ESP32-C6-MINI-1`).
The bare chip is a few dollars cheaper at volume. Use the module anyway,
for a first product, for three reasons:

1. **The antenna and RF matching are already designed and tested.** Getting
   a 2.4 GHz antenna right on your own board is a specialist job with
   specialist test equipment.
2. **The module is already radio-certified.** Certification applies to the
   module, and a product using a pre-certified module takes a much shorter
   path. Under DEC-014 Tendrix defers certification — but defer is not
   avoid, and this choice decides how painful it is later.
3. **It is a castellated part you can inspect.**

> **Castellated** — the half-holes along a module's edge, plated so solder
> wicks up them. They give a visible fillet, so AOI can check the joint and
> a person can rework it. The opposite of BGA.

> **KC certification** — Korea's mandatory radio and electrical approval,
> run by RRA. Anything sold in Korea with a radio in it needs it. Using a
> module that already holds KC approval is dramatically cheaper than
> certifying a board with a bare chip on it. (DEC-014 defers this; P7-T07
> is where it lands.)

---

## 5. What it costs

Four stages, because the cost per unit changes by an order of magnitude
between them.

> **NRE** — non-recurring engineering: the one-off costs for a design.
> Stencil, machine setup, programming the pick-and-place. Paid once per
> design per vendor, which is why 5 boards and 50 boards cost similarly.

> **MOQ** — minimum order quantity. Some parts only sell in reels of 3,000.
> Hitting an MOQ on a $0.02 part can mean buying $60 of it.

### Stage 1 — 5 boards, proving the design works

| | International turnkey | Seoul local |
|---|---|---|
| Bare boards, 2-layer, ~50 × 50 mm | $5–15 for 5 | ₩80,000–150,000 |
| Stencil | $25–40 | included–₩50,000 |
| Assembly setup (NRE) | $25–50 | ₩100,000–300,000 |
| Components, 5 sets | $40–90 | similar + local markup |
| **Per-design total** | **~$120–200** | **~₩400,000–700,000** |
| Lead time | 10–20 days incl. shipping | 3–7 days |

Five of each of Root, Guard, Stem and the hub carrier: **roughly $500–800
internationally, or ₩1.6–2.8 M locally.** For Seoul you are paying 3–4× to
have it in your hands in a week and to be able to drive to the factory.

> **Quick-turn** — vendors charging a premium for speed. The Korean figures
> above are quick-turn figures. The gap narrows on a standard lead time.

### Stage 2 — 50 boards, the pilot

NRE is already paid, so this is mostly parts and panel area.

* Per board, all in: **$8–20** depending on which board.
* A pilot's worth of all four designs: **$1,500–3,000**.
* This is the stage where **component MOQs start to dominate**: you may buy
  3,000 of a resistor to build 50 boards. Budget a few hundred dollars of
  parts you will not use for years.

### Stage 3 — 500, the first real production run

* Per board: **$6–14**.
* Panel efficiency starts to matter — a board 1 mm narrower can fit another
  column per panel.
* **Test fixtures become worth building** (see §6): hand-testing 500 boards
  is a week of somebody's life.
* Expect **$5,000–12,000** per design for the run, plus a few thousand of
  one-off test and jig cost.

### Stage 4 — 5,000, where §2's BOM estimate lives

This is where `MARKET_AND_COST.md` §2's "$333 per kit" comes from.

* Per board: **$4–10**.
* Injection-moulded enclosures become viable, and become the biggest
  one-off cost you have yet met.

> **Injection moulding** — plastic enclosures made by forcing molten
> plastic into a steel mould. The mould ("tooling") costs **$3,000–15,000
> per part** and takes 4–8 weeks. After that each enclosure is $1–3. Below
> about 1,000 units, 3D printing or an off-the-shelf box is cheaper.

**The thing to notice**: at 5,000 units the electronics are $4–10 and the
enclosure tooling is a five-figure cheque. Hardware costs do not scale the
way software costs do, and the money moves from parts to moulds, test rigs
and certification.

---

## 6. Testing, which is where first-timers lose money

A board that arrives is not a board that works. Plan for three levels.

> **DFM check** — design for manufacturability. The vendor reviews your
> files for things their process cannot make: traces too thin, holes too
> close, parts too near the edge. **Free, automatic at most vendors, and
> the single highest-value thing you will get.** Always read the report.

> **Flying probe / ICT** — electrical test of the bare board, checking that
> every connection that should exist does and no two that should not are
> joined. Cheap, catches fabrication faults before you waste components on
> a bad board. Worth paying for from stage 2 onward.

> **Functional test** — powering the board up and checking it actually
> does its job. Nobody provides this; **you write it.** For Tendrix that is
> a jig that powers a Root, flashes firmware, reads the probe against a
> known reference, checks the radio transmits, and prints pass or fail.

P2-T13 already says 🤖 can write the bring-up firmware. Say that explicitly
to the vendor: **you will supply a test program and the pass criteria**, and
ask whether they will run it. Many Korean assemblers will, as a line item.

> **Firmware programming / provisioning** — getting software onto the chip
> during manufacture, plus anything unique per unit: a serial number, a
> device key, a setup code. Tendrix needs all three (PRO-050's setup codes
> are per device). **Think about this before the layout**, because it
> decides whether the board needs programming pads, a header, or a
> test-point pattern a bed-of-nails jig can reach.

> **Bed of nails** — a test fixture with spring-loaded pins that press onto
> test points when you clamp a board into it. The standard way to test and
> program at volume. It needs test points designed into the layout, which
> is free then and impossible later.

**The one-sentence version: decide how a board will be tested and
programmed while you are still drawing it.**

---

## 7. Seoul or import?

Both, at different stages. Being in Seoul is a real advantage and the
reason is not price.

### What Seoul buys you

* **Days, not weeks.** Local quick-turn is 3–7 days against 10–20 for an
  international order with shipping and customs.
* **You can visit.** On a first design this matters more than it sounds. An
  engineer who can point at your board and say "this footprint is wrong" is
  worth several review rounds by email.
* **No customs on the iteration loop.** Every international shipment is a
  customs declaration, a possible duty, and an unpredictable delay.
* **Korean distributors for Korean parts.** If any sensor is sourced
  locally, a local assembler already has an account.

### What importing buys you

* **Three to five times cheaper at small quantities.** The published
  international prices are genuinely that low.
* **Component breadth.** The large turnkey vendors stock tens of thousands
  of parts, which removes most sourcing delay.

### The sensible split

| Stage | Where | Why |
|---|---|---|
| 5 boards, first spin | **Seoul** | Iteration speed and a person to talk to beat $400 |
| 5 boards, second and third spins | **Seoul** | Same, and there will be a second and third |
| 50, pilot | **Either** | Lead time no longer critical; compare quotes properly |
| 500+ | **Quote both** | At this size the difference is thousands, and Korean vendors are competitive on volume |

> **Landed cost** — the price including shipping, insurance, customs duty
> and VAT, not the number on the invoice. Compare landed costs; a 40%
> cheaper board from abroad can be 15% cheaper by the time it is on your
> desk.

### Korean vendors to approach

From a 2026 vendor survey — **all of this is their own marketing, not
verified, and the lead times are self-reported.** Send the same RFQ to
several and compare what comes back.

| Vendor | Where | Claims |
|---|---|---|
| KMTS (Kwang Myung Tech Solution) | Seoul | 2–16 layer, SMT, AOI + X-ray, sourcing; 48 h urgent, 3–6 days standard, 22 days production |
| Flexon | Gyeonggi | small-batch focus; 4 days urgent, 20 days production |
| Pan-United Electronics | Ansan | small batch, 5–7 days prototypes |
| Kwangjin PCB | Busan | quick-turn, small batch, offers DFM help |
| Kumyoung SE | Paju | laser drilling, microvia; supplies phone OEMs |

For comparison quotes: **JLCPCB**, **PCBWay** and **Seeed Fusion** are the
usual international turnkey three, all with public pricing and 2–5 day
assembly before shipping.

---

## 8. A concrete first run

Assuming P2-T13's board set, and assuming the Solo-versus-hub question
(P7-T10) is settled first, because it changes what gets designed.

**Before contacting anyone**

1. Settle the topology question. Designing a hub carrier you then abandon
   is the most expensive mistake available here.
2. Freeze the schematics. A vendor quoting against files that then change
   will requote, and the stencil is charged again.
3. Choose connectors deliberately. Every through-hole part is manual
   labour; every different connector is another line in the BOM.
4. Add test points and a programming header to every board (§6).
5. Run the free DFM check at an international vendor *first*, even if you
   intend to order in Seoul. It costs nothing and catches the obvious.

**The run itself**

| | |
|---|---|
| Quantity | 5 of each: Root, Guard, Stem, hub carrier |
| Layers | 2 for the sensor boards, 4 for the carrier |
| Finish | ENIG |
| Assembly | Turnkey, vendor-sourced parts, top side only if possible |
| Test | Vendor AOI; functional test by you with the P2-T13 bring-up firmware |
| Budget | ₩1.6–2.8 M in Seoul, or $500–800 imported |
| Expect | **Two or three spins before a board is right.** Budget for three. |

**After they arrive**

The first board is powered up on a bench supply with a current limit, not
plugged into the wall. If it draws far more than expected, the limit saves
the board and tells you something is shorted.

> **Current limit** — a bench power supply setting that caps how much
> current it will deliver. Set it slightly above the expected draw. A
> design fault then shows as a supply that refuses to come up, rather than
> as smoke.

---

## 9. What to send a vendor

Copy this. Sending the same thing to every vendor is what makes the quotes
comparable — and asking for the split is what tells you *why* one is
cheaper.

```
Subject: RFQ — IoT sensor boards, prototype + pilot

We are an IoT hardware project in Seoul building a smart garden
system. We would like a quote for turnkey PCBA (fabrication,
component sourcing and assembly).

Attached: Gerbers, BOM, pick-and-place, assembly drawing.

Board A — "Root" soil sensor
  Size          ~40 x 50 mm, 2 layers, 1.6 mm, ENIG, green
  Components    ~25 SMT, 1 castellated module (ESP32-C6-MINI-1),
                2 through-hole connectors
  Quantities    quote 5, 50 and 500

[repeat per board]

Please quote separately:
  1. Bare board fabrication
  2. Stencil
  3. Assembly setup / NRE
  4. Component sourcing (and flag anything with an MOQ above our
     quantity, or a lead time over 2 weeks)
  5. SMT assembly labour
  6. Through-hole assembly labour
  7. Electrical test of bare boards
  8. Running a functional test program we supply

Also please tell us:
  - Lead time for each quantity, from approved files
  - Whether you provide a DFM report before production
  - Whether you can program firmware during assembly, and whether
    you can write a unique serial number per unit
  - Whether quoted prices include VAT
  - What you need from us to start
```

**Read the DFM report before approving anything**, even if it delays the
order by a day. It is the cheapest review you will ever get.

---

## 10. The things that bite first-timers

In rough order of how often they happen.

1. **A footprint that does not match the real part.** The layout says a
   part is 3 mm wide; the part you bought is 3.2 mm. Fifty boards, all
   unusable. *Check every footprint against the actual datasheet, and
   print the layout at 1:1 and lay the real parts on it.*

   > **Footprint** — the pattern of copper pads for one component. It must
   > match that exact part number. Two resistors of the same value in
   > different packages have different footprints.

2. **A part that is out of stock for sixteen weeks.** *Ask the vendor to
   flag long lead times in the quote, and design in a second source for
   anything critical.*
3. **Through-hole parts nobody costed.** They are manual labour and can
   quietly double assembly cost.
4. **No test points.** Free while drawing, impossible afterwards.
5. **Ordering before reading the DFM report.**
6. **Forgetting the enclosure.** A board that does not fit the box is as
   broken as one that does not power up. *Model both together before
   ordering either.*
7. **Assuming the first spin works.** It does not. Budget three.

---

## See also

* `docs/PROTOTYPE_HARDWARE.md` — what to buy for the bench, today
* `docs/MARKET_AND_COST.md` §2 — the volume BOM these numbers feed
* `docs/plan/phase-2-firmware.md` P2-T13 — the PCB task itself
* `docs/plan/phase-7-later.md` P7-T10, P7-T12 — the topology and CM5 carrier questions

## Sources

Gathered 2026-10-16. Korean vendor information is self-reported marketing
and is **not** a substitute for an RFQ.

* [Top PCB manufacturers in Korea 2026 — South Electronic](https://southelectronicpcb.com/top-pcb-manufacturers-in-korea-2026/)
* [PCB manufacturing in Korea — TopFast](https://www.topfastpcb.com/blog/pcb-manufacturing-korea/)
* [PCB board making suppliers in South Korea — Farway](https://www.farway.hk/technology/446.html)
* [JLCPCB](https://jlcpcb.com/) · [PCBWay assembly](https://www.pcbway.com/pcb-assembly.html) · [Seeed Fusion](https://www.seeedstudio.com/pcb-assembly.html)
