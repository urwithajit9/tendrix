# Tendrix
## Feasibility Analysis: Development, Hardware Selection & Deployment

*Companion document to the Tendrix Proposal. All costs are indicative mid-2026 estimates in USD. Verify them with suppliers before budgeting, because component prices and availability change often.*

---

## 1. Summary & Verdict

**Overall verdict: Feasible, with a staged approach.** Almost every Tendrix capability can be built from mature, widely available components and open-source software. The main risks are not in whether the technology exists. They are in field reliability, AI accuracy expectations, rooftop durability, and support cost per customer.

| Area | Feasibility | Maturity | Key Concern |
| :--- | :--- | :--- | :--- |
| Soil and climate sensing | High | Mature | Low-cost soil sensors drift and corrode; calibration matters |
| Irrigation control (valves, pumps) | High | Mature | Leak safety and fail-safe design |
| Connectivity (Wi-Fi, Zigbee/Thread, LoRa) | High | Mature | Rooftop Wi-Fi coverage; choosing one protocol per tier |
| Local hub and automation rules | High | Mature | Must work fully offline |
| Cloud, mobile and web apps | High | Mature | Ongoing hosting and maintenance cost |
| Weather-aware scheduling | High | Mature | Forecast APIs are cheap or free; local sensors improve accuracy |
| AI plant health (leaf discoloration, wilting) | Medium | Emerging | Needs real field data; lab datasets do not transfer well |
| AI pest detection from fixed cameras | Low–Medium | Experimental | Small pests (spider mites, thrips) are hard to see without close-up images |
| Commercial greenhouse climate control | Medium | Mature (but specialized) | Integration with existing HVAC; safety and liability |

**Recommendation:** Build a Minimum Viable Product (MVP) covering sensing, irrigation, leak protection, and the apps, with no fixed-camera AI. Launch the Starter and Home tiers first, pilot the Rooftop tier in parallel, and add AI health features and the Commercial tier once real-world data exists.

---

## 2. Build vs. Buy Strategy

Building everything from scratch is slow and expensive. The most feasible path is a hybrid: develop the parts that differentiate Tendrix, and reuse proven components and open standards for everything else.

| Component | Recommendation | Reason |
| :--- | :--- | :--- |
| Starter/Home sensor nodes | **Build** (custom PCB on a pre-certified module) | Low unit cost, own design, controls user experience |
| Rooftop/Commercial sensor nodes | **Buy** certified LoRaWAN sensors (e.g., Seeed SenseCAP, Dragino, Milesight) and integrate | Outdoor ratings and radio certification already done |
| Valves, pumps, flow meters | **Buy** standard irrigation parts | Commodity items; plumbing compatibility matters more than novelty |
| Hub hardware | **Buy** a compute module and build a custom carrier board or enclosure later | Proven Linux platforms reduce risk |
| Hub software | **Build** on open-source foundations (MQTT, ChirpStack for LoRaWAN) | Core product value; avoids reinventing messaging |
| Smart-home integration | **Adopt** Matter and a Home Assistant integration | Users can reuse existing plugs and lights |
| Weather data | **Buy/Use** existing APIs (e.g., Open-Meteo, OpenWeather) | Cheap and reliable |
| AI models | **Build** on open model architectures, train on own collected data | Public datasets are not enough for real conditions |
| Mobile/web apps | **Build** | Core product experience |

---

## 3. Hardware Selection

### 3.1 Microcontrollers (Sensor & Actuator Nodes)

| Option | Radio | Best For | Indicative Cost (module) | Notes |
| :--- | :--- | :--- | :--- | :--- |
| **Espressif ESP32-C6** | Wi-Fi 6, BLE, Zigbee/Thread | Starter and Home nodes | $3–5 | **Recommended default.** One chip covers Wi-Fi, Zigbee and Thread/Matter; large ecosystem |
| Espressif ESP32-S3 | Wi-Fi, BLE | Camera nodes, displays | $3–6 | Has camera interface and vector instructions for light on-device AI |
| Nordic nRF52840 / nRF54 series | BLE, Thread, Zigbee | Battery nodes needing long life | $4–8 | Excellent low-power performance |
| STM32WL / Semtech LR1121-based modules (e.g., RAK3172) | LoRa / LoRaWAN | Custom rooftop nodes | $6–12 | Long range, very low power |

**Choice:** ESP32-C6 for indoor and home nodes, and certified LoRaWAN modules (such as RAK3172) or off-the-shelf LoRaWAN sensors for rooftop and large sites. Always use **pre-certified radio modules** to reduce certification cost and time.

### 3.2 Sensors

| Measurement | Budget Option | Recommended Option | Professional Option | Notes |
| :--- | :--- | :--- | :--- | :--- |
| **Soil moisture** | Generic capacitive v1.2 probe (~$1–3) | Sealed capacitive probe with temperature, RS-485/Modbus (~$20–60) | METER TEROS 10/12 (~$150–300+) | Avoid resistive probes (corrode fast). Budget capacitive probes need conformal coating and sealing of exposed electronics |
| **Soil EC / pH** | — | 3-in-1 or 7-in-1 RS-485 soil probe (~$40–120) | Lab-grade probes | EC is useful for fertilizer management; soil pH probes drift and need calibration, so offer as optional |
| **Air temp & humidity** | Sensirion SHT31 (~$2–4) | **Sensirion SHT45** (~$4–8) | — | Use a radiation shield outdoors, or readings in sun will be badly wrong |
| **Light** | BH1750 lux (~$1) | **Vishay VEML7700** lux (~$2–4) | Apogee PAR sensor (~$200+) | Lux is fine for most home use; PAR mainly for commercial growers |
| **CO₂ (indoor)** | — | **Sensirion SCD41** (~$25–40) | — | Useful for grow rooms and ventilation control |
| **Leak** | Two-probe conductive pad (<$1) | Rope/cable leak sensor (~$5–15) | — | Very high value for low cost; include in every indoor kit |
| **Tank/water level** | Float switch (~$2) | Submersible pressure transducer (~$20–40) | Ultrasonic/radar level sensor | Float switch for low/empty alerts; pressure sensor for percentage level |
| **Water flow** | Hall-effect flow meter YF-S201 type (~$3–8) | Brass hall-effect meter (~$10–25) | Pulse-output utility meter | Detects stuck-open valves and burst lines |
| **Rain** | Tipping-bucket gauge (~$15–40) | Weather station module with rain and wind | Ultrasonic weather station (~$300+) | Needed for Rooftop tier |
| **Wind** | Cup anemometer (~$20–50) | Integrated weather sensor | Ultrasonic anemometer | Triggers shade retraction and wind alerts |

### 3.3 Actuators & Water Control

| Component | Recommendation | Indicative Cost | Notes |
| :--- | :--- | :--- | :--- |
| **Solenoid valve (mains powered)** | 24 VAC normally-closed irrigation valve (Rain Bird, Hunter, or equivalent) or 12 VDC normally-closed | $15–40 | **Normally closed is mandatory** so valves shut when power fails |
| **Solenoid valve (battery)** | DC latching valve | $15–35 | Uses power only when switching; must include a "close on low battery" safety routine |
| **Motorized ball valve** | 12 V motorized ball valve with fail-close | $20–50 | Good for main shut-off; higher flow; reliable |
| **Small pump** | 12 V diaphragm pump (indoor/tank-fed) | $10–30 | Must have dry-run protection (level sensor check before running) |
| **Drip / misting kit** | Standard 16 mm drip line, pressure-compensating emitters, misting nozzles | $20–100 per zone | Include a filter and pressure regulator |
| **Backflow preventer** | Certified backflow device on mains connection | $20–150 | **Required by plumbing code in most regions** when connecting irrigation to drinking water |
| **Relays / smart plugs** | Matter-certified smart plugs for lights, fans, humidifiers | $10–25 each | Avoid building custom mains-voltage devices early on (certification cost and safety risk) |
| **Shade/vent motors** | Tubular motors or linear actuators with limit switches | $50–300 | Commercial/rooftop tier only; needs mechanical installer |

### 3.4 Hub / Gateway

| Option | Indicative Cost | Best For | Notes |
| :--- | :--- | :--- | :--- |
| **Raspberry Pi 5 (4–8 GB)** + NVMe/eMMC storage | $80–150 with case and power | Prototype, Home tier | Use SSD/eMMC, not SD cards (SD cards fail under constant writes) |
| **Raspberry Pi Compute Module 5** on custom carrier board | $60–120 + board | Production hub | Allows a compact, branded, certified product |
| **Industrial LoRaWAN gateway** (e.g., RAKwireless WisGate, Milesight UG series) | $150–500 | Rooftop/Commercial | Outdoor versions with PoE available; can forward to the Tendrix hub |
| **LoRa concentrator add-on** (SX1302-based) | $70–150 | Custom hub with LoRa | Lets one hub cover a whole rooftop |
| Battery backup (UPS HAT or small UPS) | $30–80 | All tiers | Keeps the hub and safety rules alive during short outages |

**Starter tier alternative:** For the smallest kits, skip the separate hub. An ESP32-C6 node with built-in rules and a cloud connection is enough, and keeps the entry price low. Add a hub only at the Home tier and above.

### 3.5 Cameras & Edge AI

| Option | Indicative Cost | Notes |
| :--- | :--- | :--- |
| ESP32-S3 camera module | $10–20 | Cheap time-lapse images; low image quality; no on-device diagnosis |
| Raspberry Pi Camera Module 3 | $25–35 | Good quality with autofocus; pairs with Pi-based hub |
| Weatherproof IP camera with RTSP | $40–120 | Easiest for rooftops; choose models allowing local-only access |
| **Raspberry Pi AI Kit / AI HAT+ (Hailo accelerator)** | $70–130 | Runs detection models on site without sending images to the cloud |
| Google Coral USB accelerator | $60–80 | Older but workable alternative |
| **Phone camera (in-app photo check)** | $0 hardware | **Most feasible early AI option**; close-up photos are far better for disease/pest detection than fixed cameras |

### 3.6 Power

| Scenario | Recommendation |
| :--- | :--- |
| Indoor sensor nodes | 2× AA lithium or USB-C power; target 1–2 years battery life with 10–15 minute reporting |
| Outdoor battery nodes | Lithium thionyl chloride (Li-SOCl₂) cells for long life in heat and cold, or 18650 Li-ion with solar top-up |
| Rooftop pumps and valves | 24 VAC transformer from a weatherproof outlet, or 12 V solar kit (20–100 W panel + LiFePO₄ battery) |
| Hub | Mains power with small UPS |

**Note:** Standard Li-ion cells must not be charged below 0 °C. For freezing rooftops, use LiFePO₄ batteries with low-temperature charge protection, or Li-SOCl₂ primary cells.

### 3.7 Enclosures

* Indoor: compact ABS/PC enclosures, designed to sit in soil or on planter rims.
* Outdoor: IP65 minimum, IP67 for anything that could be submerged, UV-stabilized plastic (ASA or UV-rated PC), cable glands, and a vent membrane to prevent condensation.
* Sensor probes: fully potted (sealed in resin) electronics at the soil line; this is where most cheap sensors fail.

---

## 4. Indicative Bill of Materials per Tier

Hardware costs only, excluding installation, packaging, margin, and subscription. Costs assume small-to-medium production volumes (hundreds to low thousands of units).

| Tier | Typical Contents | Indicative Hardware Cost | Suggested Retail Range |
| :--- | :--- | :--- | :--- |
| **Starter** | 1 smart node (ESP32-C6), 2 capacitive soil probes, 1 SHT45, 1 leak pad, 1 small pump or valve, drip kit | $35–70 | $90–180 |
| **Home** | Hub (CM5-based), 4–6 zone nodes, 6–12 soil probes, 2–3 climate sensors, 3–4 valves, flow meter, leak sensors, 2 smart plugs, drip kit, optional camera | $300–700 | $700–1,500 |
| **Rooftop / Community** | Hub + LoRaWAN gateway, 10–20 LoRaWAN soil/climate sensors, weather sensor (rain + wind), 6–12 valves with manifold, main shut-off valve, flow meter, backflow preventer, tank level sensor, solar or 24 VAC power, 1–2 IP cameras | $1,800–5,000 | $4,000–12,000 + installation |
| **Commercial / Large** | Multiple gateways, 30–100+ sensors, full valve manifolds, vent/shade/heater controls, AI cameras with edge accelerator, industrial enclosures | $8,000–40,000+ | Project-based quotation |

**Recurring cost to the business per connected site:** roughly $0.50–3 per month for cloud hosting, data storage, notifications, and weather API for Starter/Home sites, rising for sites that upload camera images. This supports an optional subscription (e.g., $3–10/month for Home, higher for Commercial) for AI features, long-term history, and multi-site management. **Core monitoring and control should work without a subscription**; users strongly resist hardware that stops working when a subscription ends.

---

## 5. Software Stack

| Layer | Recommended Technology | Notes |
| :--- | :--- | :--- |
| Node firmware | ESP-IDF (C/C++) or Zephyr RTOS | ESPHome is excellent for prototyping; production needs custom firmware with signed over-the-air (OTA) updates |
| Local messaging | MQTT (Eclipse Mosquitto) | Lightweight, standard, well supported |
| LoRaWAN network server | ChirpStack (open source) | Runs on the hub or gateway; no per-device fees |
| Hub OS | Linux (Raspberry Pi OS Lite or Yocto for production) with containerized services | Read-only root filesystem and A/B updates for reliability |
| Rules engine | Custom service (Python or Go) | Encodes safety rules, schedules, and plant profiles; must be thoroughly tested |
| Local storage | SQLite for config; time-series database (e.g., InfluxDB or TimescaleDB) for readings | Buffers data while offline |
| Cloud IoT backbone | AWS IoT Core, Azure IoT, or self-hosted EMQX | Managed services speed up development; self-hosted reduces cost at scale |
| Cloud backend & database | Python (FastAPI) or Node.js with PostgreSQL + TimescaleDB | Standard, well-understood stack |
| Mobile app | Flutter or React Native | One codebase for iOS and Android |
| Web dashboard | React or Vue with a charting library | Can share API and design components with mobile |
| Smart-home integration | Matter (via ESP32-C6 Thread/Wi-Fi) and a Home Assistant integration | Strong appeal for technical early adopters |
| Weather | Open-Meteo or OpenWeather API | Low cost; combine with local rain/wind sensors |
| AI training & serving | PyTorch; YOLO-family detection and EfficientNet/MobileNet-class classifiers; ONNX/Hailo export for edge | Train in cloud, deploy small models to edge or phone |

---

## 6. AI Feasibility (Detailed)

AI plant health is the most attractive feature and also the highest-risk one. Setting realistic expectations here protects the product's credibility.

| Capability | Feasibility | Why |
| :--- | :--- | :--- |
| Detect general stress (yellowing, browning, wilting) from fixed cameras | **Medium–High** | Color and shape changes are visible; comparing a plant with its own history works better than one-off diagnosis |
| Growth and canopy tracking (time-lapse, leaf area) | **High** | Well-established computer vision techniques |
| Identify specific diseases from close-up phone photos | **Medium** | Works for common diseases on common plants; accuracy drops for unusual species and poor lighting |
| Identify specific diseases from distant fixed cameras | **Low–Medium** | Not enough detail at typical distances |
| Detect small pests (spider mites, thrips, whitefly) from fixed cameras | **Low** | Pests are tiny and often on leaf undersides; yellow sticky traps photographed by a camera are a more reliable proxy |
| Identify plant species for profile setup | **High** | Mature models and APIs exist (e.g., Pl@ntNet, Plant.id) |

**Data challenge:** Public datasets such as PlantVillage use lab-style images of single leaves on plain backgrounds. Models trained only on them perform poorly on real, cluttered garden scenes. Tendrix will need its own labeled dataset from pilot sites and user-submitted (opt-in) photos, with plant experts reviewing labels.

**Recommended AI roadmap:**
1. **MVP:** Plant species identification (via API) and time-lapse images only.
2. **Version 1.5:** In-app phone-photo health check, trained on collected data, with confidence scores and "consult an expert" fallback.
3. **Version 2:** Fixed-camera stress detection that compares each plant against its own history; sticky-trap pest counting.
4. **Later:** Fine-grained disease and pest detection once enough labeled data exists.

---

## 7. Development Plan

### 7.1 Team (Core)

| Role | Headcount | Responsibility |
| :--- | :--- | :--- |
| Product manager / horticulture lead | 1 | Requirements, plant profiles, pilot coordination |
| Embedded / firmware engineer | 1–2 | Node firmware, OTA, low-power design |
| Hardware / electronics engineer | 1 | PCBs, sensor integration, enclosures, certification (can be contracted) |
| Backend / cloud engineer | 1 | Hub services, rules engine, cloud APIs |
| Mobile & web developer | 1–2 | App and dashboard |
| ML engineer | 0.5–1 (from month 6) | Data pipeline, models |
| QA / field test technician | 1 | Test rigs, pilot installs, long-duration testing |
| UX / industrial designer | 0.5 (contract) | App design, enclosure design |

Total: roughly 6–9 people for the core build.

### 7.2 Timeline

| Phase | Duration | Output |
| :--- | :--- | :--- |
| **0. Discovery & prototype** | Months 1–2 | Off-the-shelf prototype (dev boards, ESPHome, Pi hub), requirements, user interviews |
| **1. MVP build** | Months 3–6 | Custom Starter/Home node PCB (v1), hub software, rules engine, mobile app (monitor, assisted, automatic modes), leak protection |
| **2. Pilot deployments** | Months 5–8 | 10–20 home sites and 2–3 rooftop sites; reliability data, user feedback |
| **3. Hardening & certification** | Months 7–10 | PCB v2, enclosure tooling, radio and safety certification, OTA pipeline, security review |
| **4. Launch (Starter & Home)** | Months 10–12 | Commercial release; Rooftop tier as supported pilots |
| **5. Expansion** | Months 12–24 | Rooftop tier general release, AI health features, Commercial tier projects |

A Starter/Home MVP within roughly 6 months and commercial launch in 10–12 months is realistic for a focused team. Commercial greenhouse climate control will take longer due to integration and liability requirements.

### 7.3 Indicative Development Budget (First 12 Months)

| Item | Indicative Range |
| :--- | :--- |
| Team (6–9 people, 12 months; varies strongly by country) | $450,000–1,200,000 |
| Prototyping, PCB runs, test equipment | $30,000–80,000 |
| Enclosure design and injection molding tooling | $20,000–80,000 |
| Radio and electrical certification (FCC, CE, KC, etc.) | $15,000–60,000 per product family and region set |
| Pilot hardware and installation | $20,000–60,000 |
| Cloud, tools, and software licenses | $10,000–30,000 |
| Contingency (15–20%) | Add to total |

**Cost-saving options:** use off-the-shelf LoRaWAN sensors for outdoor tiers, 3D-printed or off-the-shelf enclosures for pilots, pre-certified radio modules, and a single region for launch.

---

## 8. Deployment Feasibility

### 8.1 Installation by Tier

| Tier | Who Installs | Time | Skills Needed |
| :--- | :--- | :--- | :--- |
| Starter | User (DIY) | 15–45 minutes | None; app-guided setup |
| Home | User or handyman | Half day to 1 day | Basic drip irrigation, app setup |
| Rooftop / Community | Trained installer + plumber | 1–3 days | Plumbing (backflow, manifolds), low-voltage wiring, weatherproofing |
| Commercial / Large | Installation partner + electrician | 1–4 weeks | Electrical, HVAC integration, network setup, commissioning |

### 8.2 Site Requirements Checklist

* **Water:** Accessible tap or tank; water pressure check; backflow preventer on mains.
* **Power:** Outlet near the hub and valves; weatherproof outlet or solar plan for rooftops.
* **Connectivity:** Wi-Fi signal where the hub sits; LoRa for rooftop coverage when Wi-Fi does not reach. A 4G/LTE fallback modem is advisable for commercial sites.
* **Structure (rooftops):** Written confirmation of load capacity; no roof membrane penetrations; clear drains.
* **Permissions:** Building management or landlord approval for rooftop and shared spaces.

### 8.3 Maintenance & Support

| Task | Frequency | Who |
| :--- | :--- | :--- |
| Check app alerts and zone status | Daily/weekly (a few minutes) | User |
| Clean drip filters and misting nozzles | Every 1–3 months | User |
| Soil sensor check and recalibration | Every 6–12 months | User (app-guided) |
| Battery replacement | 1–3 years | User |
| Winter drain-down (freezing climates) | Yearly | User or installer |
| Firmware updates | Automatic | System |

Support cost is a major commercial risk. Guided self-diagnosis in the app (e.g., "Sensor 3 has not reported in 2 hours: check battery") is essential to keep support calls low.

---

## 9. Regulatory & Compliance

| Area | Requirement | Mitigation |
| :--- | :--- | :--- |
| Radio | FCC (US), CE/RED (EU), UKCA (UK), KC (Korea), and others per market | Use pre-certified modules; still requires end-product testing in most regions |
| Electrical safety | Safety standards for mains-powered devices (e.g., UL/IEC 62368-1) | Use low-voltage (12/24 V) devices with certified external power supplies; use certified third-party smart plugs for mains loads |
| Water / plumbing | Backflow prevention codes | Include or require certified backflow preventer; installer guidance |
| Environmental | RoHS, WEEE, battery regulations (e.g., EU Battery Regulation) | Compliant components and take-back program |
| Data privacy | GDPR (EU), PIPA (Korea), CCPA (California), etc. | Local-first camera processing, opt-in cloud images, data export/deletion |
| Cybersecurity | EU Cyber Resilience Act, UK PSTI, US Cyber Trust Mark (voluntary) | No default passwords, signed firmware, vulnerability disclosure policy, defined update support period |

---

## 10. Market & Economic Feasibility

### 10.1 Competitive Landscape

| Segment | Examples | Gap Tendrix Addresses |
| :--- | :--- | :--- |
| Smart lawn/garden irrigation controllers | Rachio, Rain Bird, Hunter, Orbit B-hyve, Gardena smart system | Focus on lawns and outdoor zones; limited indoor, container, and rooftop support |
| Indoor plant sensors | Various Bluetooth/Wi-Fi plant sensors | Mostly monitor-only; limited automation or scaling |
| Indoor smart gardens | Countertop hydroponic units | Closed, single-unit systems; not for existing plants |
| Commercial greenhouse control | Priva, Ridder, Argus, and others | Powerful but expensive and complex for small and medium sites |
| DIY ecosystems | Home Assistant + ESPHome | Flexible but requires technical skill |

**Lesson from the market:** Several consumer plant-sensor products have been discontinued over the past decade, often because they offered monitoring without enough automation value, or depended on cloud services that were later shut down. Tendrix should emphasize real automation, strong local operation, and long-term support commitments.

**Differentiator:** One platform that scales from a single planter to a rooftop farm, combining indoor, container, and rooftop needs with leak protection and local-first reliability.

### 10.2 Customer Return on Investment

| Customer Type | Main Value | Payback Outlook |
| :--- | :--- | :--- |
| Home plant enthusiast | Fewer plant losses, time saved, peace of mind when away | Emotional and convenience value; direct financial payback is modest |
| Rooftop / community garden | Water savings (often 20–40%), fewer volunteer hours, crop protection in heatwaves | Typically 1–3 seasons |
| Cafe / restaurant / office with planted interior | Labor hours saved, fewer plant replacements (large specimen plants are costly), leak risk reduced | Often under 1–2 years where staff time is currently spent on plant care |
| Rooftop farm / greenhouse | Yield protection, labor savings, water and energy efficiency | Depends on crop value; strong case for high-value crops |

---

## 11. Risk Assessment

| Risk | Likelihood | Impact | Mitigation |
| :--- | :--- | :--- | :--- |
| Low-cost soil sensors drift or fail in the field | High | Medium | Potted probes, recalibration flow, cross-checking, premium sensor option |
| Water leak damages customer property | Low | Very High | Normally closed valves, leak sensors, flow monitoring, max run-time limits, product liability insurance |
| AI underperforms user expectations | High | Medium | Staged AI roadmap, confidence scores, clear "suggestion" labeling |
| Rooftop hardware fails from heat, UV, freezing | Medium | High | Outdoor-rated components, pilot testing through a full summer and winter |
| Component shortages or price increases | Medium | Medium | Second-source components, avoid single-vendor parts where possible |
| Certification delays | Medium | Medium | Pre-certified modules, early pre-compliance testing |
| High support cost per customer | Medium | High | In-app diagnostics, guided setup, installer partner network |
| Security vulnerability in connected devices | Medium | High | Signed OTA, encrypted communication, security audit before launch |
| Company or cloud shutdown strands users | Low | High (reputational) | Local-first design, documented local API, Home Assistant integration |

---

## 12. Go / No-Go Gates

| Gate | Timing | Criteria to Proceed |
| :--- | :--- | :--- |
| **Gate 1: Prototype** | End of Month 2 | Prototype reliably waters by moisture threshold; leak shut-off works; at least 15 target users interviewed confirm willingness to pay |
| **Gate 2: MVP** | End of Month 6 | Custom node achieves target battery life in testing; app completes full setup without support; no unsafe failure modes in test rig |
| **Gate 3: Pilot results** | End of Month 8 | 95%+ sensor uptime; zero leak incidents; measurable time and water savings; pilot user satisfaction high |
| **Gate 4: Launch** | End of Month 10 | Certification passed; unit cost within target; support processes ready |

---

## 13. Conclusion

Tendrix is technically and commercially feasible if it is built in stages. The sensing, irrigation, connectivity, and app layers rely on mature technology and can reach a solid MVP within about six months. The recommended hardware foundation is ESP32-C6 nodes, sealed capacitive soil probes, Sensirion climate sensors, normally closed valves, and a Raspberry Pi Compute Module 5 hub, with LoRaWAN for rooftops. AI plant health should be introduced gradually, starting with phone-photo checks and time-lapse tracking, because fixed-camera diagnosis needs real field data. Launching with the Starter and Home tiers, piloting the Rooftop tier early, and treating the Commercial tier as project-based work keeps both the financial and technical risk manageable.
