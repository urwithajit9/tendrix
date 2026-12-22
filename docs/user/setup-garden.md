# Set up Garden

For 8 to 60 pots in 2 to 8 zones, with a Grove Hub. About 30 minutes once the
plumbing is in place.

**Read [Safety](safety.md) first.** If you connect to a tap and are not used to
plumbing, have a plumber do that part.

## 1. Plan the zones

Plants in a zone share one valve and one Root. Group them by how much water
they need, and keep outdoor and indoor plants apart: outdoor zones wait for
forecast rain.

## 2. Lay the water path, with the power off

**Tap:** tap → backflow preventer → filter and regulator → master valve → flow
meter → zone valves → drip tube.

**Tank:** tank → filter → pump → zone valves → drip tube. Fit the level sensor
in the tank, and keep the tank lower than the pots.

Open the tap slowly the first time and check every joint before you go on.

## 3. Place the sensors

| Sensor | Where |
|---|---|
| Root | One in each zone, in the pot that dries first, halfway between stem and rim |
| Guard | One in each tray area, at the lowest point, and one by the valves or pump |
| Leaf | Out of direct sun and rain, at plant height |

## 4. Set up the hub

**With the app [planned]:** choose **Add hub**, scan the code on the hub, enter
the Wi-Fi password, then name the site and set its location for the weather.

**By hand, today** (for people comfortable with Linux):

1. Install the hub package on a Raspberry Pi: `sudo apt install ./tendrix-hub_<version>_arm64.deb`
2. Create `/etc/tendrix/site.toml` and `/etc/tendrix/heartwood.toml` from the
   examples. The hub will not start without `site.toml`. Set `utc_offset_s`
   with care: a wrong value waters at the wrong time of day.
3. Check that everything is running: `sudo trowel status`
4. Create a token for Home Assistant or another client: `sudo trowel pair`

The hub does not need the internet. Joining Canopy adds remote access, weather
and phone notifications.

## 5. Add the devices [planned]

In the app choose **Add device**, then hold the device's button for 5 seconds.
Its light turns blue. You have 2 minutes for each device.

## 6. Measure each zone

With a flow meter, run `sudo trowel flow-test <zone>` for each zone. It runs the
zone for a short time, measures the flow and stores it, so that Tendrix can
later recognise a blocked or burst line.

Some drip zones flow too slowly for the meter. They work, but without flow
checks.

## 7. Test before you trust it

1. Run each zone and look at **every** dripper.
2. Put a few drops of water on each Guard in turn. Each must beep and cause a
   lockout. Dry it and clear the lockout.
3. While a zone is running, unplug the hub. The valve must close within 2
   minutes. Plug the hub in again.
4. Look at the trays an hour later.

If any of these fails, close the tap or unplug the pump and see
[Troubleshooting](troubleshooting.md).
