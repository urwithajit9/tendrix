//! The Grove radio's serial link, hub side (FW-071, PRO-042).
//!
//! The radio passes each ESP-NOW message to the hub as a COBS-framed
//! [`v1::RadioFrame`]; this turns those bytes into a publish on
//! `dev/<device_id>/telemetry`. It owns no port and no broker, so what it
//! lets through can be tested without either.
//!
//! **In whose name.** A Guard's frames are its heartbeat, and Heartwood will
//! not open a valve without one (SAF-026). The frame's `device_id` is the
//! paired peer the radio heard; the payload's is whatever the node wrote. A
//! payload in another device's name is dropped, so one device cannot keep
//! another's heartbeat alive.
//!
//! **Verbatim.** The node's bytes are passed on as they came, with the
//! radio's RSSI appended (in protobuf the last value of a field wins).
//! Re-encoding would drop any field a newer node sends and this build does
//! not know, before Rings or Canopy see it.

use prost::Message;
use tendrix_genome::v1;

use crate::topics::Topics;

/// PRO-042: the serial link's rate.
pub const BAUD: u32 = 921_600;

/// The longest decoded frame accepted. An ESP-NOW payload is at most 250
/// bytes; this leaves room for the frame around it, and bounds what a
/// radio that never sends a delimiter can make the hub hold.
pub const MAX_FRAME: usize = 512;

/// The same once COBS-encoded: one byte more for each 254, and one for the rest.
const MAX_ENCODED: usize = MAX_FRAME + MAX_FRAME / 254 + 1;

/// Why a frame was not passed on. Each is a reason to log, never to guess.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Dropped {
    #[error("frame longer than {MAX_FRAME} bytes")]
    TooLong,
    #[error("not valid COBS (joined mid-frame, or line noise)")]
    BadCobs,
    #[error("not a RadioFrame")]
    NotRadioFrame,
    #[error("device id not safe in a topic")]
    BadDeviceId,
    #[error("payload is not a Telemetry")]
    NotTelemetry,
    #[error("payload is in another device's name")]
    NotItsOwn,
}

/// COBS-encodes `data`, delimiter included.
#[must_use]
pub fn cobs_encode(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + data.len() / 254 + 2);
    let mut code_at = 0;
    out.push(0);
    let mut code = 1u8;
    for &b in data {
        if b == 0 {
            if let Some(c) = out.get_mut(code_at) {
                *c = code;
            }
            code_at = out.len();
            out.push(0);
            code = 1;
            continue;
        }
        out.push(b);
        code += 1;
        if code == 0xFF {
            if let Some(c) = out.get_mut(code_at) {
                *c = code;
            }
            code_at = out.len();
            out.push(0);
            code = 1;
        }
    }
    if let Some(c) = out.get_mut(code_at) {
        *c = code;
    }
    out.push(0);
    out
}

/// Reassembles COBS frames from the serial stream, one byte at a time.
#[derive(Debug, Default)]
pub struct CobsDecoder {
    buf: Vec<u8>,
    overflow: bool,
}

impl CobsDecoder {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// How many bytes are held for the frame in progress. Bounded, so a radio
    /// that never sends a delimiter cannot exhaust the hub's memory.
    #[must_use]
    pub fn buffered(&self) -> usize {
        self.buf.len()
    }

    /// Feeds one byte. At a delimiter, returns the decoded frame or why it
    /// was dropped. An empty frame is no frame: the radio sends a delimiter
    /// first so the hub can find the start of the next one.
    pub fn push(&mut self, byte: u8) -> Option<Result<Vec<u8>, Dropped>> {
        if byte != 0 {
            if self.buf.len() >= MAX_ENCODED {
                self.overflow = true;
            } else {
                self.buf.push(byte);
            }
            return None;
        }
        let raw = std::mem::take(&mut self.buf);
        if std::mem::take(&mut self.overflow) {
            return Some(Err(Dropped::TooLong));
        }
        match decode(&raw) {
            Ok(frame) if frame.is_empty() => None,
            other => Some(other),
        }
    }
}

fn decode(raw: &[u8]) -> Result<Vec<u8>, Dropped> {
    let mut out = Vec::with_capacity(raw.len());
    let mut rest = raw;
    while let Some((&code, tail)) = rest.split_first() {
        let n = usize::from(code) - 1;
        let block = tail.get(..n).ok_or(Dropped::BadCobs)?;
        out.extend_from_slice(block);
        rest = tail.get(n..).unwrap_or_default();
        if code != 0xFF && !rest.is_empty() {
            out.push(0);
        }
    }
    if out.len() > MAX_FRAME {
        return Err(Dropped::TooLong);
    }
    Ok(out)
}

/// One decoded frame to the topic and bytes to publish for it.
///
/// # Errors
/// [`Dropped`] says why the frame is not passed on.
pub fn republish(topics: &Topics, frame: &[u8]) -> Result<(String, Vec<u8>), Dropped> {
    let frame = v1::RadioFrame::decode(frame).map_err(|_| Dropped::NotRadioFrame)?;
    let topic = topics
        .try_device_telemetry(&frame.device_id)
        .map_err(|_| Dropped::BadDeviceId)?;
    let telemetry =
        v1::Telemetry::decode(frame.payload.as_slice()).map_err(|_| Dropped::NotTelemetry)?;
    if telemetry.device_id != frame.device_id {
        return Err(Dropped::NotItsOwn);
    }
    let mut bytes = frame.payload;
    v1::Telemetry {
        rssi_dbm: frame.rssi_dbm,
        ..v1::Telemetry::default()
    }
    .encode(&mut bytes)
    .map_err(|_| Dropped::TooLong)?;
    Ok((topic, bytes))
}
