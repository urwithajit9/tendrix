# Troubleshooting

**If water is running and should not be:** close the tap or unplug the pump
first. Find out why afterwards.

## Messages

The app's final wording may differ.

| Message | What it means | What to do |
|---|---|---|
| **Leak detected** | A Guard is wet. Everything is off and locked out | Follow [When a Guard beeps](safety.md#when-a-guard-beeps) |
| **Unexpected flow** | Water is flowing with every valve closed: a stuck valve or a burst line. Locked out | Close the tap. Look for a wet line or a valve that does not close. Clear the lockout when it is fixed |
| **Safety state lost** | The hub could not read its saved safety state, so it started locked out | Check the garden for leaks, then clear the lockout. If it happens again, replace the hub's storage |
| **No flow** | A valve is open but no water arrives. That valve stays off | Check the tap, the filter and for a kinked tube, then confirm it is fixed |
| **Tank low** | Too little water for the pump | Refill the tank |
| **Tank level unknown** | No level reading for an hour. The pump will not run | Check the level sensor's cable |
| **Leak sensor offline** | A Guard has not reported for about 3 hours | Replace its cells, or move it closer. If all Guards are offline, watering stops |
| **Valve controller not answering** | The Stem is off or out of Wi-Fi range. Its valves have closed | Check its power, then the Wi-Fi |
| **Soil sensor not reporting** | A Root has gone quiet | Replace its cells. In Auto, Tendrix waters on a small safety schedule until it returns |
| **Daily limit reached** | The zone has had all the water it may have today | Check that water reaches the pots. Then check the Root: a probe in an air gap always reads dry |
| **Too wet** | The soil is well above the plant's range | Let it dry. Check that the pot drains |
| **Too cold to water** | The frost guard is on | Nothing. It ends when the air warms up |

## Symptoms

**A zone is dry but is not being watered.** Check in this order: is there a
lockout or a Hold? Is the zone in Watch, or in Ask with a suggestion waiting? Is
it outside the watering hours? Is rain forecast (outdoor zones)? Has it reached
its daily limit?

**One pot is dry and the others are fine.** Its dripper is blocked or has
fallen out. Clean or replace it.

**The moisture reading never changes.** Push the probe deeper and press the
soil against it. If it still does not change, replace the cells.

**Plants look unhappy although the reading is in range.** The range is a
starting point and depends on your soil. Move it a few points at a time and
wait a few days between changes.

**The internet is down.** Watering and leak protection go on. Remote access,
new forecasts and phone notifications return with the connection.

## Garden hub commands

| Command | Shows |
|---|---|
| `sudo trowel status` | Services, devices, zones and any lockout |
| `sudo trowel logs --since 24h` | What happened in the last day |
| `sudo trowel bundle` | Makes a file for support, with passwords and keys removed |

## The lights on a battery sensor

| Light | Meaning |
|---|---|
| Green blink | Reading sent |
| Amber | Cannot reach the hub or Stem: move it closer |
| Blue | Ready to pair |
| Red | Fault: replace the cells, then contact support |

A short press sends a reading now. Holding the button for 5 seconds starts
pairing. **Holding it for 15 seconds erases the device's settings.**
