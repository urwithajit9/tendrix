# Almanac sources (PRD-016, P5-T03)

Where each built-in profile in `src/almanac.rs` comes from. **Status: drafted,
not yet reviewed by a horticulturist.** Read on 24 December 2026 in the North
Carolina Extension Gardener Plant Toolbox (NC State University).

## What is sourced and what is not

No source gives moisture as the number a probe reports. The Toolbox says
"consistently moist" or "let it dry between waterings"; the VWC range is our
translation of those words, so **every moisture range needs the review**, and
later a pot on a scale (P2-T06):

| The source says | VWC % |
|---|---|
| Dry out completely | 8–20 |
| Dry between waterings | 10–25 |
| Dry to medium, drought tolerant | 15–30 |
| Let it dry, but not a succulent | 20–35 |
| Moist, let the surface dry | 25–40 |
| Consistently moist, not soggy | 30–45 |
| Does not tolerate drying | 35–50 |

Temperature and humidity are shown to people and decide no watering. Their
basis is in the last two columns (for temperature: minimum / maximum):

* **S**: the source states it. Temperatures are converted from °F. "Medium"
  humidity is 40–70 %; "high" starts at 50 % or 60 %.
* **Z**: from the coldest USDA zone listed, raised by about 11 °C (two zones)
  because roots in a pot are not insulated by the ground, then rounded up.
* **E**: our estimate. The source does not say.

**Substrate:** peat- or bark-based potting mix. Coarse cactus mix holds less
water, garden soil more, so the same percentage means something else in them.
Plants in bark chips (most orchids) or water are left out on purpose: a
capacitive probe has no proper contact there and would water on a wrong number.

## Added in P5-T03

| Key | Name | Source | What it says | Temp. | RH |
|---|---|---|---|---|---|
| `mint` | Mint | [Toolbox](https://plants.ces.ncsu.edu/plants/mentha-spicata/) | moist soil, does not do well in dry soils; zone 4a | Z / E | E |
| `parsley` | Parsley | [Toolbox](https://plants.ces.ncsu.edu/plants/petroselinum-crispum/) | consistently moist, well-drained; bring in before temperatures reach the 20s °F; better in cool summers | S / E | E |
| `coriander` | Coriander (cilantro) | [Toolbox](https://plants.ces.ncsu.edu/plants/coriandrum-sativum/) | medium moist, well-drained | E | E |
| `chives` | Chives | [Toolbox](https://plants.ces.ncsu.edu/plants/allium-schoenoprasum/) | moist to occasionally dry, drought resistant; zone 4a | Z / E | E |
| `thyme` | Thyme | [Toolbox](https://plants.ces.ncsu.edu/plants/thymus-vulgaris/) | dry, sandy or rocky soil, drought tolerant; zone 5a | Z / E | E |
| `oregano` | Oregano | [Toolbox](https://plants.ces.ncsu.edu/plants/origanum-vulgare/) | dry to medium moisture, tolerates heat and drought; zone 4a | Z / E | E |
| `sage` | Sage | [Toolbox](https://plants.ces.ncsu.edu/plants/salvia-officinalis/) | medium to dry, tolerates drought; zone 4a | Z / E | E |
| `chilli` | Chilli & sweet pepper | [Toolbox](https://plants.ces.ncsu.edu/plants/capsicum-annuum/) | consistently and evenly moist, heat tolerant, frost-tender | E | E |
| `cucumber` | Cucumber | [Toolbox](https://plants.ces.ncsu.edu/plants/cucumis-sativus/) | high water needs, consistent moisture; needs warmth | E | E |
| `spinach` | Spinach | [Toolbox](https://plants.ces.ncsu.edu/plants/spinacia-oleracea/) | moist, rich; survives down to 20 °F | S / E | E |
| `blueberry` | Blueberry | [Toolbox](https://plants.ces.ncsu.edu/plants/vaccinium-corymbosum/) | moist, occasionally dry, naturally in bogs and swamps; zone 3a; needs acid soil (pH 5) | Z / E | E |
| `hydrangea` | Hydrangea | [Toolbox](https://plants.ces.ncsu.edu/plants/hydrangea-macrophylla/) | good drainage, occasionally wet soil is fine; zone 6a | Z / E | E |
| `hibiscus` | Hibiscus (Chinese) | [Toolbox](https://plants.ces.ncsu.edu/plants/hibiscus-rosa-sinensis/) | roots kept moist, high humidity, protect from frost; zone 9a | Z / E | S |
| `zz_plant` | ZZ plant | [Toolbox](https://plants.ces.ncsu.edu/plants/zamioculcas-zamiifolia/) | water only when the soil has dried out completely; bring in below 60 °F | S / E | E |
| `snake_plant` | Snake plant | [Toolbox](https://plants.ces.ncsu.edu/plants/dracaena-trifasciata/) | let the soil dry between waterings, do not overwater; tolerates low humidity and about 50 °F | S / E | S |
| `aloe` | Aloe vera | [Toolbox](https://plants.ces.ncsu.edu/plants/aloe-vera/) | let the soil dry completely; zone 10a | Z / E | E |
| `jade_plant` | Jade plant | [Toolbox](https://plants.ces.ncsu.edu/plants/crassula-ovata/) | water in moderation when dry; average to cool rooms; zone 11a | E | E |
| `ponytail_palm` | Ponytail palm | [Toolbox](https://plants.ces.ncsu.edu/plants/beaucarnea-recurvata/) | water deeply, then let it dry out; hardy to 50 °F; copes with heated air | S / E | S |
| `rubber_plant` | Rubber plant | [Toolbox](https://plants.ces.ncsu.edu/plants/ficus-elastica/) | dry soil, avoid overwatering; medium humidity; above 55 °F | S / E | S |
| `peace_lily` | Peace lily | [Toolbox](https://plants.ces.ncsu.edu/plants/spathiphyllum/) | moist, not soggy, may dry between waterings; 68–85 °F, growth slows at 40–60 °F; low humidity browns the leaf tips | S | S |
| `spider_plant` | Spider plant | [Toolbox](https://plants.ces.ncsu.edu/plants/chlorophytum-comosum/) | moist soil, tolerates dry; medium humidity; above 45 °F | S / E | S |
| `philodendron` | Heartleaf philodendron | [Toolbox](https://plants.ces.ncsu.edu/plants/philodendron-hederaceum/) | slightly moist; medium humidity, tolerates dry air; average indoor temperatures | E | S |
| `fiddle_leaf_fig` | Fiddle-leaf fig | [Toolbox](https://plants.ces.ncsu.edu/plants/ficus-lyrata/) | moist, well-drained, sensitive to overwatering; medium humidity; above 55 °F | S / E | S |
| `calathea` | Calathea | [Toolbox](https://plants.ces.ncsu.edu/plants/goeppertia/) | moist, not soggy; high humidity; 65–75 °F | S | S |
| `corn_plant` | Corn plant (Dracaena) | [Toolbox](https://plants.ces.ncsu.edu/plants/dracaena-fragrans/) | moist in the growing season; low humidity browns the tips; above 50 °F, thrives at 70–80 °F | S | E |
| `african_violet` | African violet | [Toolbox](https://plants.ces.ncsu.edu/plants/streptocarpus-ionanthus/) | moist, let the surface dry before watering; high humidity; 60–80 °F; overwatering is the main problem | S | S |
| `english_ivy` | English ivy | [Toolbox](https://plants.ces.ncsu.edu/plants/hedera-helix/) | good drainage, moist; zone 4a; invasive in parts of North America, keep it potted | Z / E | E |
| `anthurium` | Anthurium | [Toolbox](https://plants.ces.ncsu.edu/plants/anthurium-andraeanum/) | moist, water when the top inch is dry; 65–80 °F; 60–80 % humidity | S | S |
| `areca_palm` | Areca palm | [Toolbox](https://plants.ces.ncsu.edu/plants/dypsis-lutescens/) | moist, not soggy, in the growing season; high humidity; warm to average room | E | S |

## The first eleven

Written before this file. The values are unchanged; the source is what the
reviewer should compare them with.

| Key | Name | Source | What it says |
|---|---|---|---|
| `basil` | Basil | [Toolbox](https://plants.ces.ncsu.edu/plants/ocimum-basilicum/) | moist, well-drained |
| `tomato` | Tomato | [Toolbox](https://plants.ces.ncsu.edu/plants/solanum-lycopersicum/) | moist, consistently watered; prefers 70–75 °F |
| `lettuce` | Lettuce | [Toolbox](https://plants.ces.ncsu.edu/plants/lactuca-sativa/) | consistently moist; bolts at 70–80 °F |
| `lavender` | Lavender | [Toolbox](https://plants.ces.ncsu.edu/plants/lavandula-angustifolia/) | perfectly drained, on the dry side; zone 5a |
| `rosemary` | Rosemary | [Toolbox](https://plants.ces.ncsu.edu/plants/salvia-rosmarinus/) | dry to medium, overwatering is the most common cause of death; zone 8a |
| `citrus` | Citrus (potted) | [Toolbox](https://plants.ces.ncsu.edu/plants/citrus/) | not allowed to dry out; humid; not frost-hardy |
| `strawberry` | Strawberry | [Toolbox](https://plants.ces.ncsu.edu/plants/fragaria-x-ananassa/) | moist, watered frequently; zone 5a |
| `monstera` | Monstera | [Toolbox](https://plants.ces.ncsu.edu/plants/monstera-deliciosa/) | let the top quarter to third dry; high humidity; 60–85 °F |
| `boston_fern` | Boston fern | [Toolbox](https://plants.ces.ncsu.edu/plants/nephrolepis-exaltata/) | never allowed to dry out; high humidity; 60–70 °F |
| `pothos` | Pothos | [Toolbox](https://plants.ces.ncsu.edu/plants/epipremnum-aureum/) | let it dry out between waterings; raise the humidity |
| `succulent` | Succulents & cacti | [Toolbox](https://plants.ces.ncsu.edu/plants/crassula-ovata/) | represented by the jade plant: water in moderation when dry |

For the reviewer: lavender and strawberry are in colder zones than their
minimum here suggests, and the Boston fern's source prefers 60–70 °F
(16–21 °C), narrower than our 13–29 °C.
