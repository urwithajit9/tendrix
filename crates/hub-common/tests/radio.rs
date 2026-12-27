//! The Grove radio's serial link, hub side (FW-071, PRO-042).
//!
//! The radio is the only path by which a battery node's reading reaches the
//! hub, and a Guard's readings decide whether Heartwood may open a valve
//! (SAF-026). So what this driver lets through, and in whose name, is pinned
//! down here: a frame the radio did not write cleanly, or one that claims to
//! be from a device other than the peer it came from, is dropped.

#![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use prost::Message;
use tendrix_genome::v1;
use tendrix_hub_common::radio::{cobs_encode, republish, CobsDecoder, Dropped, BAUD, MAX_FRAME};
use tendrix_hub_common::topics::Topics;

fn topics() -> Topics {
    Topics::new("home").expect("valid site")
}

fn telemetry(device_id: &str) -> v1::Telemetry {
    v1::Telemetry {
        at: 1_765_000_000,
        device_id: device_id.to_owned(),
        battery_mv: 2_950,
        rssi_dbm: 0,
        reading: Some(v1::telemetry::Reading::Leak(v1::LeakReading {
            sensor: Some(v1::SensorId { value: 51 }),
            wet: true,
        })),
    }
}

fn frame(device_id: &str, rssi_dbm: i32, payload: Vec<u8>) -> Vec<u8> {
    v1::RadioFrame {
        device_id: device_id.to_owned(),
        rssi_dbm,
        payload,
    }
    .encode_to_vec()
}

fn decode_all(dec: &mut CobsDecoder, bytes: &[u8]) -> Vec<Result<Vec<u8>, Dropped>> {
    bytes.iter().filter_map(|&b| dec.push(b)).collect()
}

#[test]
fn the_link_runs_at_the_specs_rate() {
    assert_eq!(BAUD, 921_600, "PRO-042");
}

#[test]
fn cobs_round_trips_every_kind_of_frame() {
    let long: Vec<u8> = (0..=600u16).map(|i| (i % 7) as u8).collect();
    let cases: [&[u8]; 7] = [
        &[],
        &[0],
        &[0, 0],
        &[1, 2, 3],
        &[0, 1, 0, 2, 0],
        &[0xFF; 300],
        &long[..MAX_FRAME],
    ];
    for data in cases {
        let wire = cobs_encode(data);
        assert_eq!(wire.last(), Some(&0), "a frame must end with its delimiter");
        assert!(
            !wire[..wire.len() - 1].contains(&0),
            "a zero inside the frame would split it: {data:?}"
        );
        let mut dec = CobsDecoder::new();
        let got = decode_all(&mut dec, &wire);
        if data.is_empty() {
            assert!(got.is_empty(), "an empty frame is line noise, not a frame");
        } else {
            assert_eq!(got, vec![Ok(data.to_vec())], "{data:?}");
        }
    }
}

#[test]
fn back_to_back_frames_are_separated() {
    let mut wire = cobs_encode(&[1, 2]);
    wire.extend(cobs_encode(&[3, 0, 4]));
    let got = decode_all(&mut CobsDecoder::new(), &wire);
    assert_eq!(got, vec![Ok(vec![1, 2]), Ok(vec![3, 0, 4])]);
}

#[test]
fn a_frame_joined_mid_way_is_dropped_and_the_next_one_is_read() {
    // The hub opened the port while the radio was half-way through a frame.
    let first = cobs_encode(&[9, 9, 9, 9, 9]);
    let mut wire = first[3..].to_vec();
    wire.extend(cobs_encode(&[7]));
    let got = decode_all(&mut CobsDecoder::new(), &wire);
    assert_eq!(got.last(), Some(&Ok(vec![7])), "lost sync for good");
    assert!(
        got.iter().filter(|r| r.is_ok()).count() == 1,
        "half a frame was passed on as a frame: {got:?}"
    );
}

#[test]
fn an_overlong_frame_is_dropped_without_growing_without_bound() {
    let mut dec = CobsDecoder::new();
    let mut got = Vec::new();
    for _ in 0..(MAX_FRAME * 4) {
        got.extend(dec.push(1));
    }
    assert!(got.is_empty(), "a frame was produced before its delimiter");
    assert!(
        // COBS adds three bytes to the longest frame.
        dec.buffered() <= MAX_FRAME + 3,
        "held {} bytes",
        dec.buffered()
    );
    assert_eq!(dec.push(0), Some(Err(Dropped::TooLong)));
    // And the decoder is usable again.
    assert_eq!(decode_all(&mut dec, &cobs_encode(&[5])), vec![Ok(vec![5])]);
}

#[test]
fn a_node_reading_is_republished_on_its_own_telemetry_topic() {
    let t = telemetry("guard-3f9a");
    let (topic, bytes) =
        republish(&topics(), &frame("guard-3f9a", -71, t.encode_to_vec())).expect("passed on");
    assert_eq!(topic, topics().device_telemetry("guard-3f9a"));
    let out = v1::Telemetry::decode(bytes.as_slice()).expect("Genome");
    assert_eq!(out.rssi_dbm, -71, "the radio's RSSI was lost");
    assert_eq!(
        v1::Telemetry { rssi_dbm: 0, ..out },
        t,
        "the reading changed on its way through"
    );
}

#[test]
fn a_reading_in_another_devices_name_is_dropped() {
    // The frame's device is the paired peer the radio heard; the payload's is
    // whatever the node wrote. A Guard is load-bearing (SAF-026): one device
    // must not be able to keep another's heartbeat alive.
    let t = telemetry("guard-0001");
    assert_eq!(
        republish(&topics(), &frame("root-3f9a", -60, t.encode_to_vec())),
        Err(Dropped::NotItsOwn)
    );
}

#[test]
fn a_device_id_that_would_widen_a_topic_is_dropped() {
    for id in ["guard/x", "+", "#", "a b", ""] {
        let t = telemetry(id);
        assert_eq!(
            republish(&topics(), &frame(id, -60, t.encode_to_vec())),
            Err(Dropped::BadDeviceId),
            "{id:?}"
        );
    }
}

#[test]
fn a_payload_that_is_not_telemetry_is_dropped() {
    assert_eq!(
        republish(&topics(), &frame("guard-3f9a", -60, vec![0xFF, 0xFF, 0xFF])),
        Err(Dropped::NotTelemetry)
    );
}

#[test]
fn a_frame_that_is_not_a_radio_frame_is_dropped() {
    assert_eq!(
        republish(&topics(), &[0xFF, 0xFF, 0xFF]),
        Err(Dropped::NotRadioFrame)
    );
}

#[test]
fn fields_this_build_does_not_know_survive_the_hub() {
    // A node newer than the hub may send a field the hub cannot decode;
    // re-encoding would silently drop it before Rings and Canopy see it.
    let mut payload = telemetry("leaf-77").encode_to_vec();
    payload.extend([0xF8, 0x3F, 0x2A]); // field 1023, varint 42
    let (_, bytes) =
        republish(&topics(), &frame("leaf-77", -50, payload.clone())).expect("passed on");
    assert!(
        bytes.starts_with(&payload),
        "the node's bytes were rewritten, not passed on"
    );
}

/// Found by fuzzing: the limit is on the decoded frame, and was applied to the
/// encoded one, which is up to three bytes longer.
#[test]
fn the_longest_frame_allowed_is_accepted_and_one_byte_more_is_not() {
    let decode = |len: usize| {
        let mut decoder = CobsDecoder::new();
        cobs_encode(&vec![7; len])
            .into_iter()
            .find_map(|b| decoder.push(b))
    };
    assert_eq!(decode(MAX_FRAME), Some(Ok(vec![7; MAX_FRAME])));
    assert_eq!(decode(MAX_FRAME + 1), Some(Err(Dropped::TooLong)));
}
