# Tendrix
## Scalable Automation & Monitoring for Indoor, Balcony, and Rooftop Gardens

---

## 1. Executive Summary

Urban and indoor gardening has grown from a hobby into a serious part of how people live, work, and do business. Homes grow herbs and houseplants, offices maintain living walls, restaurants and cafes build planted interiors, and building owners turn unused rooftops into vegetable beds, green roofs, and social spaces. Whatever the size, these gardens share the same problem: plants need consistent, attentive care, and most caretakers cannot be there every day.

Manual care works while a garden is small and the owner has time. As plant count, variety, and area grow, it becomes labor-intensive and error-prone. Watering is either too much or too little, a hot weekend on an exposed rooftop can undo months of growth, and pests or fungal problems are often noticed only after they have spread.

**Tendrix** is a modular platform that combines low-cost sensors, controllable irrigation and climate equipment, optional AI camera monitoring, and a simple mobile and web interface. It is designed to start small (a single balcony planter or shelf of houseplants) and scale up to multi-zone rooftop farms or large planted interiors without replacing the core system. Owners choose how much control to hand over, from alerts-only monitoring to fully automated operation, and can change that choice per zone at any time.

The result is healthier plants, less time spent on routine care, lower water and energy use, and fewer costly losses, while the gardener stays in control of the decisions that matter.

---

## 2. Who Tendrix Is For

Tendrix is built around four deployment tiers. All tiers use the same app, the same sensor family, and the same software, so a user can move up a tier by adding hardware rather than starting over.

| Tier | Typical Setting | Approximate Size | Typical Setup |
| :--- | :--- | :--- | :--- |
| **Starter** | Houseplants, herb shelf, single balcony planter, small grow tent | 1–10 plants / up to ~5 m² | 1–3 plug-in or battery sensors, 1 smart valve or pump, Wi-Fi, mobile app |
| **Home** | Whole-home plant collection, balcony garden, small terrace, indoor grow room | ~5–50 m², 2–6 zones | Sensors per zone, drip or mist lines, smart plugs for grow lights and fans, optional camera |
| **Rooftop / Community** | Residential rooftop garden, shared building garden, school or community plot | ~50–500 m², 5–20 zones | Weather-hardened nodes, low-power radio (LoRa/Zigbee), gateway, tank and pump monitoring, wind and rain sensing |
| **Commercial / Large** | Cafe or restaurant interiors, office living walls, greenhouses, rooftop farms | 500 m² and above, 20+ zones | Full sensor mesh, multiple gateways, climate actuators (vents, shade, heating), AI cameras, multi-user roles, reporting |

---

## 3. Project Goals & Scope

### Project Goals

1. **Reduce routine care time.** Automate watering, misting, lighting, and ventilation so that daily manual tasks shrink to checking the app and handling exceptions. A realistic target is a 50–70% reduction in routine care time for gardens that currently rely on hand watering.
2. **Catch problems early.** Detect dry or waterlogged soil, heat and cold stress, poor airflow, and early signs of disease or pests before they cause visible damage or spread.
3. **Use water and energy efficiently.** Water only when and where plants need it, run lights and fans on need rather than fixed timers, and capture and use rainwater on rooftops where possible.
4. **Protect the property.** Detect leaks, overflowing trays, blocked drains, and pump failures, which matter as much indoors and on rooftops as plant health does.
5. **Stay unobtrusive.** Keep hardware compact, quiet, and easy to hide or blend into planters, shelves, and landscaping.
6. **Keep the user in control.** Every automated action can be previewed, paused, or overridden, and the system keeps working safely if the internet goes down.

### Project Scope

* **Hardware layer:** Soil sensors (moisture, temperature, and optionally EC/pH), ambient climate nodes (temperature, humidity, light, CO₂ for indoor spaces), leak and water-level sensors, rooftop weather sensors (rain, wind), smart valves, pumps, relays and smart plugs, and optional AI cameras.
* **Control and intelligence layer:** A local hub or gateway that runs rules and schedules on site, plus optional cloud services for weather-based forecasting, long-term analytics, and plant health image analysis.
* **Interface layer:** A mobile app (iOS/Android) for alerts, quick controls, and zone status, and a web dashboard for configuration, plant profiles, history, and reporting.
* **Knowledge layer:** A plant profile library with sensible default thresholds for common houseplants, herbs, vegetables, fruit trees, and ornamentals, which users can adjust or extend.

### Out of Scope (for the initial release)

* Structural engineering assessment of rooftops (Tendrix will require and reference one, not provide it).
* Fully robotic tasks such as pruning or harvesting.
* Replacement of licensed building HVAC or fire systems.

---

## 4. Common Pain Points & Tendrix Solutions

| Pain Point | Impact | Tendrix Solution |
| :--- | :--- | :--- |
| **1. Inconsistent watering** | Overwatering causes root rot and fungus gnats; underwatering causes wilting and stunted growth. Both are the most common reasons indoor and container plants die. | **Moisture-triggered irrigation:** Soil sensors in each zone trigger drip lines, self-watering reservoirs, or misters only when moisture drops below the plant's target range, with daily maximums to prevent overwatering. |
| **2. Owners are away** | Holidays, business trips, and busy weeks leave plants unattended. On rooftops, a single hot, windy day can dry out containers completely. | **Remote monitoring and control:** Live zone status, push alerts, and one-tap watering from anywhere. Vacation mode tightens thresholds and increases check frequency. |
| **3. Uneven microclimates** | Light, heat, and humidity vary widely between a sunny window and a dark corner, or between a sheltered rooftop wall and an exposed edge. One schedule does not fit all plants. | **Zone-based control:** Each zone has its own sensors, plant profile, and schedule, so ferns, succulents, and tomatoes can each be treated correctly in the same space. |
| **4. Rooftop exposure** | Rooftops face stronger sun, higher wind, faster evaporation, heat reflected from surfaces, and sudden storms. Containers dry out quickly and plants suffer heat stress. | **Weather-aware automation:** Local rain and wind sensors plus weather forecasts let the system pre-water before heatwaves, skip watering before rain, close shade cloth, and send alerts to secure loose items before strong winds. |
| **5. Water damage indoors and on roofs** | Leaking fittings, overflowing saucers, or blocked roof drains can damage floors, ceilings, and waterproofing, often costing far more than the plants. | **Leak and drainage protection:** Leak sensors under planters and near valves, water-level sensors in tanks and drains, automatic valve shut-off on leak detection, and flow monitoring to spot stuck-open valves. |
| **6. Poor indoor growing conditions** | Low light, dry heated air, stale air, and high humidity near walls lead to weak growth, pests, or mold. | **Indoor climate control:** Smart plugs and relays run grow lights by daily light need, humidifiers by humidity target, and fans by temperature or humidity, with alerts if conditions risk mold on walls or furniture. |
| **7. Late detection of pests and disease** | Spider mites, aphids, mealybugs, and mildew spread quickly in dense plantings before they are noticed. | **AI plant health monitoring (optional):** Scheduled camera scans or phone-photo checks flag discoloration, spotting, wilting, and visible pests, with suggested next steps. |
| **8. Scaling up is hard** | Tools that suit ten plants rarely work for five hundred, so growing gardens often end up with a patchwork of timers and apps. | **One modular platform:** The same app and sensor family work from a single planter to a full rooftop farm; users add zones and gateways as the garden grows. |

---

## 5. System Architecture

```
+-----------------------------------------------------------------------+
|                        SENSORS & ACTUATORS                            |
|  Soil: moisture / temp / EC   Air: temp / humidity / light / CO2      |
|  Water: leak / tank level / flow   Weather: rain / wind (rooftop)     |
|  Actuators: valves, pumps, smart plugs, fans, shade motors, cameras   |
+-----------------------------------------------------------------------+
                  |  Wi-Fi (small)  |  Zigbee / LoRa (large, outdoor)
                  v
+-----------------------------------------------------------------------+
|                     LOCAL HUB / GATEWAY (on site)                     |
|   - Runs schedules and safety rules even without internet             |
|   - Leak shut-off, max-watering limits, frost/heat protection         |
|   - Buffers data during outages and syncs when back online            |
|   - Optional edge AI for camera image processing                      |
+-----------------------------------------------------------------------+
                  |  Encrypted connection
                  v
+-----------------------------------------------------------------------+
|                       CLOUD SERVICES (optional)                       |
|   - Weather forecast integration    - Plant health image analysis     |
|   - Long-term history & analytics   - Plant profile library           |
|   - Remote access & notifications   - Multi-site management           |
+-----------------------------------------------------------------------+
                  |
                  v
+-----------------------------------------------------------------------+
|                           USER INTERFACES                             |
|   Mobile App (iOS/Android)              Web Dashboard                 |
|   - Alerts and zone status              - Zone & plant setup          |
|   - One-tap watering & overrides        - History, trends, reports    |
|   - Photo-based plant check             - Users, roles, multi-site    |
+-----------------------------------------------------------------------+
```

### Design Principles

* **Local-first safety.** Critical rules (leak shut-off, watering limits, frost and heat protection) run on the local hub, so a lost internet connection never leaves a valve open or plants unprotected.
* **Fail-safe defaults.** Valves close when unpowered. If a sensor stops reporting, its zone falls back to a conservative schedule and the user is alerted.
* **Right connectivity for the space.** Wi-Fi for small indoor setups, Zigbee for dense home installs, and LoRa for long-range, low-power rooftop and large-site coverage.
* **Flexible power.** Plug-in for indoor devices, long-life batteries for sensors, and small solar panels for rooftop nodes and pumps.
* **Open integration.** Support for common smart-home platforms (such as Home Assistant, Matter-compatible devices, Google Home, and Apple Home) so users can reuse existing smart plugs and routines.

---

## 6. Key Modules & Features

### Module A: Smart Irrigation & Misting

* **Monitor mode:** The system only watches and alerts. Example: *"Balcony Herbs: soil moisture at 18% (target 30–45%). Tap to water for 3 minutes."*
* **Assisted mode:** The system proposes an action and runs it after a single tap of approval.
* **Automatic mode:** The system waters based on soil moisture, plant profile, weather forecast, and time of day, within user-set daily limits.
* **Supported methods:** Drip lines, micro-sprinklers, misting nozzles, self-watering reservoirs, and small pumps for tank-fed or indoor setups without a tap.
* **Water sources:** Mains water, pumped tanks, and rainwater harvesting barrels, with tank level tracking and low-water alerts.
* **Smart scheduling:** Waters in early morning to reduce evaporation, skips when rain is forecast, and adds extra cycles ahead of heatwaves.

### Module B: Climate & Lighting Control

* **Indoor:** Grow light scheduling based on measured daily light, humidifier and dehumidifier control, and circulation fans to prevent stagnant air and mold.
* **Rooftop and outdoor:** Motorized shade cloth, windbreak alerts, frost warnings with suggestions to cover or move containers, and heat-stress pre-watering.
* **Greenhouse and large spaces:** Vent openers, heating and cooling equipment, and thermal or shade screens driven by indoor conditions and the forecast.

### Module C: Water & Property Protection

* Leak sensors under planters, trays, and valve manifolds with automatic main valve shut-off.
* Flow monitoring to detect burst lines or valves stuck open.
* Roof drain and tray overflow sensing, with alerts if water is not draining after rain or irrigation.
* Optional monitoring of ponds, fountains, and hydroponic reservoirs (water level, temperature, pH, EC) and pump health.

### Module D: AI Plant Health Assistant (Optional)

* **Fixed cameras** for larger or high-value plantings take scheduled images, ideally at the same time daily for consistent comparison.
* **Phone photo check** for small gardens: users photograph a plant, and the app suggests likely issues.
* **Detects** yellowing, browning and leaf spots, wilting, mildew, and visible pests such as spider mites, aphids, and mealybugs.
* **Tracks change over time**, highlighting plants that are declining even when no single image looks alarming.
* **Suggests next steps** (check watering, increase light, isolate plant, inspect leaf undersides) and clearly labels results as suggestions rather than diagnoses.

### Module E: Plant Profiles & Garden Planner

* A built-in library of common plants with default ranges for soil moisture, temperature, humidity, and light.
* Users assign plants to zones, and the system warns when plants with very different needs share a zone.
* Seasonal reminders for fertilizing, repotting, pruning, and pest checks.
* For edible gardens: planting calendars, harvest logs, and simple yield tracking.

### Module F: User Interfaces

1. **Mobile app (daily use):**
   * Home screen showing each zone as a color-coded card or floor/roof map: Green = OK, Yellow = needs attention, Red = urgent.
   * One-tap controls for watering, lights, fans, and shade, plus a pause-all button.
   * Clear, actionable notifications with sensible quiet hours and alert grouping to avoid notification fatigue.
   * Vacation mode and shared access for family members, neighbors, or staff.
2. **Web dashboard (setup and analysis):**
   * Zone, device, and plant profile setup, including map or photo-based layout.
   * Historical charts for moisture, climate, water use, and energy use.
   * Monthly garden health and resource reports.
   * Role-based access for larger sites (owner, manager, staff, viewer) and management of multiple locations.

---

## 7. Rooftop & Indoor Installation Considerations

Successful deployments depend as much on the site as on the technology. Tendrix installations should follow these guidelines.

### Rooftop Gardens

* **Structural load:** Wet soil, water tanks, and large containers are heavy. A qualified structural assessment should confirm load capacity before any major rooftop installation.
* **Waterproofing:** Irrigation lines, sensors, and mounts must not penetrate the roof membrane. Use weighted or freestanding mounts and root barriers.
* **Drainage:** Keep roof drains clear, and use drain monitoring to catch blockages.
* **Wind:** Secure hardware, cable runs, and shade structures against high winds. Mount solar panels and cameras to rated fixtures.
* **Weather resistance:** Use outdoor-rated (IP65 or higher) enclosures, UV-resistant cabling, and freeze-safe irrigation with a winter drain-down routine.
* **Access and safety:** Place hubs and main valves in accessible, safe locations away from roof edges.

### Indoor Gardens

* **Water safety:** Use trays and leak sensors under every irrigated planter, and route water lines away from electrical outlets.
* **Electrical safety:** Use grounded outlets and rated smart plugs for grow lights and pumps, and avoid overloaded power strips.
* **Humidity management:** Balance plant humidity needs against the risk of condensation and mold on walls, windows, and furniture.
* **Noise and appearance:** Choose quiet pumps and fans, and conceal tubing and sensors in planters and shelving.

---

## 8. Data Privacy & Security

* Camera images stay on the local hub by default. Cloud upload is opt-in, and cameras should be positioned to capture plants, not people.
* All communication between devices, hub, cloud, and apps is encrypted.
* User accounts support strong passwords and two-factor authentication.
* Users can export or delete their data at any time.
* Hub and device firmware receive regular security updates.

---

## 9. Implementation Roadmap

### Phase 1: Pilot Zone (Weeks 1–4)

* Install one soil sensor, one climate sensor, one leak sensor, and one smart valve or pump in a representative zone (for example, a herb planter or a single rooftop bed).
* Run in monitor mode for two weeks to learn the zone's real watering pattern, then switch to assisted mode.
* Validate the app, alerts, and manual watering.
* **Success check:** Accurate readings, reliable alerts, and no false leak or watering events.

### Phase 2: Multi-Zone Automation (Weeks 5–10)

* Expand to all main zones with plant profiles assigned.
* Enable automatic mode in zones where the pilot performed well.
* Add weather integration, leak shut-off, and (for rooftops) rain and wind sensing.
* **Success check:** Measurable reduction in manual watering time and stable moisture levels within target ranges.

### Phase 3: Health Monitoring & Optimization (Weeks 11–16)

* Add AI plant health monitoring through fixed cameras or phone-based checks.
* Add climate and lighting control where relevant.
* Review water and energy reports and tune thresholds.
* **Success check:** Early problem detections confirmed by the user, and lower water use compared to the baseline.

### Phase 4: Scale & Ongoing Operation

* Add new zones, gateways, or sites as the garden grows.
* Set up seasonal routines (winter drain-down, summer heat mode).
* Schedule regular maintenance: sensor recalibration, battery replacement, and filter and nozzle cleaning.

Smaller gardens (Starter and Home tiers) can typically complete Phases 1–3 in a single weekend, while larger rooftop and commercial sites should follow the full staged timeline.

---

## 10. Success Metrics

| Metric | How It Is Measured | Target |
| :--- | :--- | :--- |
| Routine care time | User-logged time before vs. after deployment | 50–70% reduction |
| Water use | Flow meter or pump run-time vs. baseline | 20–40% reduction |
| Plant losses | Plants lost per season vs. previous season | Significant reduction |
| Time to detect issues | Days from first alert to user-confirmed problem | Earlier than manual discovery |
| System reliability | Sensor uptime and alert delivery rate | 99%+ |
| Water incidents | Leaks or overflows causing property damage | Zero |

Targets depend on the garden's starting point and will be refined using baseline data collected during Phase 1.

---

## 11. Risks & Mitigations

| Risk | Mitigation |
| :--- | :--- |
| Sensor drift or failure leads to wrong watering | Calibration reminders, cross-checks between sensors, conservative fallback schedules, and offline-sensor alerts |
| Valve stuck open or leak | Normally closed valves, flow monitoring, leak sensors, and automatic main shut-off |
| Internet or cloud outage | Local-first hub keeps all schedules and safety rules running |
| Power outage | Battery-backed hub and sensors, and valves that close without power |
| Over-reliance on AI health results | Results are clearly labeled as suggestions with confidence levels, and users confirm before any treatment |
| Rooftop weather damage | Outdoor-rated hardware, secure mounting, wind alerts, and winter drain-down |
| Complexity for non-technical users | Guided setup, plant-profile defaults, starter kits, and optional professional installation for larger tiers |

---

## 12. Conclusion

Tendrix gives any gardener, from a single balcony planter to a full rooftop farm, the ability to see what their plants need and act on it automatically. By combining affordable sensors, safe local automation, weather awareness, and optional AI health monitoring in one scalable platform, it reduces daily effort, protects both plants and property, and uses water and energy more wisely. Starting with a single pilot zone keeps the initial investment low and lets the system prove its value before it grows with the garden.
