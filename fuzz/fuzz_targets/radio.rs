//! SEC-010, PRO-042: the serial stream from the Grove radio, in COBS frames.
#![no_main]

use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use prost::Message;
use tendrix_genome::v1;
use tendrix_hub_common::radio::{cobs_encode, republish, CobsDecoder, MAX_FRAME};
use tendrix_hub_common::Topics;

static TOPICS: LazyLock<Topics> = LazyLock::new(|| Topics::new("fuzz").expect("a site id"));

/// Feeds bytes as the serial port would, and returns the frames in them.
fn frames(decoder: &mut CobsDecoder, bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for &b in bytes {
        out.extend(decoder.push(b).and_then(Result::ok));
        assert!(decoder.buffered() <= MAX_FRAME + 3);
    }
    out
}

fuzz_target!(|data: &[u8]| {
    let mut decoder = CobsDecoder::new();
    for frame in frames(&mut decoder, data) {
        let Ok((topic, bytes)) = republish(&TOPICS, &frame) else {
            continue;
        };
        // Only ever a device's own telemetry, in its own name.
        let sent = v1::Telemetry::decode(bytes.as_slice()).expect("what it published");
        assert_eq!(
            TOPICS.try_device_telemetry(&sent.device_id).ok(),
            Some(topic)
        );
    }

    // Whatever came before it, the next whole frame arrives as it was sent.
    if !data.is_empty() && data.len() <= MAX_FRAME {
        frames(&mut decoder, &[0]);
        assert_eq!(frames(&mut decoder, &cobs_encode(data)), [data]);
    }
    // And its payload is read, not only its framing.
    let _ = republish(&TOPICS, data);
});
