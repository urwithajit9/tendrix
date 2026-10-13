//! `trowel status` — what the hub thinks is going on (HUB-070).
//!
//! The first thing anyone runs when a garden is not behaving, so it has to
//! answer the questions that actually get asked: is it locked out, which
//! devices have stopped answering, when did each zone last report, and how
//! wet is the soil.
//!
//! Everything here comes from **retained** MQTT topics and the hub's own
//! databases, so `status` is accurate the moment it connects and needs no
//! API token — which matters, because `trowel pair` is what creates the first
//! one.
//!
//! One rule, the same as hub-api's: **not knowing is not the same as safe.**
//! If Heartwood has published no safety state, the report says "unknown"
//! rather than printing a reassuring absence of lockout.

use std::fmt::Write as _;
use std::time::Duration;

use tendrix_cambium_svc::Store;
use tendrix_hub_api::dto::{Device, Safety};
use tendrix_hub_api::live::Live;
use tendrix_hub_common::bus::{Bus, Qos};
use tendrix_hub_common::Topics;
use tendrix_seed::time::Ts;
use tendrix_seed::zone::{ZoneConfig, ZoneState};

/// How long to wait for the retained messages to arrive. They are sent
/// immediately on subscribe, so this is a ceiling rather than a delay.
pub const COLLECT: Duration = Duration::from_millis(750);

/// A zone, as `status` reports it.
#[derive(Debug, Clone)]
pub struct ZoneLine {
    pub config: ZoneConfig,
    pub state: ZoneState,
}

#[derive(Debug, Clone)]
pub struct Status {
    pub site: String,
    pub at: Ts,
    pub safety: Safety,
    /// `false` when Heartwood has published nothing: shown as unknown, never
    /// as safe.
    pub safety_known: bool,
    pub devices: Vec<Device>,
    pub zones: Vec<ZoneLine>,
    pub hold_until: Option<Ts>,
    pub away: bool,
}

/// Connects, listens for the retained state, and reports.
///
/// # Errors
/// If the broker cannot be reached or the store cannot be read.
pub async fn gather(bus: &Bus, topics: &Topics, store: &Store, now: Ts) -> anyhow::Result<Status> {
    let mut inbox = bus
        .subscribe_many(
            &[
                topics.safety_state(),
                topics.any_zone_state(),
                topics.any_device_info(),
            ],
            Qos::AtLeastOnce,
        )
        .await?;

    let mut live = Live::new();
    // Retained messages arrive at once; this drains them rather than waiting
    // out the full window when they have all landed.
    let deadline = tokio::time::Instant::now() + COLLECT;
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        if left.is_zero() {
            break;
        }
        match tokio::time::timeout(left, inbox.recv()).await {
            Ok(Some(msg)) => live.apply(topics, &msg.topic, &msg.payload),
            Ok(None) | Err(_) => break,
        }
    }

    let configs = store.zones().await?;
    let mut zones = Vec::with_capacity(configs.len());
    for config in configs {
        let state = match live.zone_state(config.id) {
            Some(s) => s.clone(),
            None => store.state(config.id).await?.unwrap_or_default(),
        };
        zones.push(ZoneLine { config, state });
    }

    let safety = live.safety();
    Ok(Status {
        site: topics.prefix().to_owned(),
        at: now,
        safety_known: safety.at.is_some(),
        safety,
        devices: live.devices(now.0),
        zones,
        hold_until: store.hold().await?,
        away: store.away().await?,
    })
}

impl core::fmt::Display for Status {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let mut s = String::new();
        let _ = writeln!(s, "{}", self.site);

        // Safety first, and loudest: it is the only line that changes what
        // the person should do next.
        if !self.safety_known {
            let _ = writeln!(
                s,
                "\n  SAFETY    unknown — Heartwood has published nothing. Is it running?"
            );
        } else if let Some(alarm) = &self.safety.locked_out {
            let _ = writeln!(s, "\n  LOCKED OUT  {alarm:?}");
            let _ = writeln!(
                s,
                "              check the garden, then clear it from the app (SAF-021)"
            );
        } else {
            let _ = writeln!(s, "\n  safety    ok");
        }
        let _ = writeln!(
            s,
            "  supply    {}",
            if self.safety.supply_on { "on" } else { "off" }
        );
        if !self.safety.open_valves.is_empty() {
            let _ = writeln!(s, "  watering  valves {:?}", self.safety.open_valves);
        }
        if !self.safety.faulted_valves.is_empty() {
            let _ = writeln!(s, "  faulted   valves {:?}", self.safety.faulted_valves);
        }
        if !self.safety.wet_sensors.is_empty() {
            let _ = writeln!(s, "  wet       sensors {:?}", self.safety.wet_sensors);
        }
        if let Some(until) = self.hold_until {
            let _ = writeln!(
                s,
                "  hold      {}",
                if until.0 == 0 {
                    "until resumed".to_owned()
                } else {
                    format!("until {}", until.0)
                }
            );
        }
        if self.away {
            let _ = writeln!(s, "  away      yes");
        }

        let _ = writeln!(s, "\n  devices");
        if self.devices.is_empty() {
            let _ = writeln!(s, "    (none have reported)");
        }
        for d in &self.devices {
            let age = d
                .last_seen
                .map(|t| self.at.0.saturating_sub(t))
                .map_or_else(|| "never".to_owned(), |a| format!("{a}s ago"));
            let battery = d
                .battery_mv
                .map_or_else(String::new, |mv| format!("  {mv} mV"));
            let rssi = d
                .rssi_dbm
                .map_or_else(String::new, |r| format!("  {r} dBm"));
            let _ = writeln!(
                s,
                "    {:<12} {:<8} {:<7} {age}{battery}{rssi}",
                d.id,
                d.kind,
                if d.online { "online" } else { "OFFLINE" },
            );
        }

        let _ = writeln!(s, "\n  zones");
        if self.zones.is_empty() {
            let _ = writeln!(s, "    (none configured — nothing will be watered)");
        }
        for z in &self.zones {
            let moisture = z.state.moisture.map_or_else(
                || "  no reading".to_owned(),
                |m| {
                    let age = self.at.0.saturating_sub(m.at.0);
                    let stale = if age > z.config.stale_after_s {
                        " STALE"
                    } else {
                        ""
                    };
                    format!("{:>5.1} %  {age}s ago{stale}", m.pct)
                },
            );
            let _ = writeln!(
                s,
                "    {:<3} {:<14} {:<6} {moisture}{}",
                z.config.id.0,
                z.config.name,
                format!("{:?}", z.config.mode).to_lowercase(),
                if z.state.watering_now {
                    "  WATERING"
                } else {
                    ""
                },
            );
        }
        write!(f, "{s}")
    }
}
