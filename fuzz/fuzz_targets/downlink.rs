//! SEC-010, HUB-053: what reaches the hub from Canopy's broker.
#![no_main]

use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use prost::Message;
use tendrix_command::{Signer, WINDOW_S};
use tendrix_genome::v1 as pb;
use tendrix_pollen::downlink::{Downlink, Refused};
use tendrix_pollen::weather::Weather;

const NOW: u64 = 1_792_000_000;
static CANOPY: LazyLock<Signer> = LazyLock::new(|| Signer::from_seed(&[42; 32]));

fuzz_target!(|data: &[u8]| {
    let mut hub = Downlink::new(&CANOPY.public_key_hex()).expect("a key");

    // Whoever controls the broker, without Canopy's key: never accepted.
    assert!(hub.accept(data, NOW).is_err());
    let _ = Downlink::command_id(data);
    let _ = Weather::default().accept(data, NOW);

    // The same bytes as a command Canopy did sign, so that what lies behind
    // the signature is reached too.
    let Some((&target, command)) = data.split_first() else {
        return;
    };
    let target = i32::from(target % 5);
    let not_after = NOW + WINDOW_S;
    let message = pb::SignedCommand {
        command_id: "fuzz".to_owned(),
        command: command.to_vec(),
        not_after,
        sig: CANOPY.sign(target, "fuzz", command, not_after).to_vec(),
        target,
    };
    if hub.accept(&message.encode_to_vec(), NOW).is_ok() {
        // Accepted once, and only as it was signed.
        assert_eq!(
            hub.accept(&message.encode_to_vec(), NOW),
            Err(Refused::AlreadySeen)
        );
        let elsewhere = pb::SignedCommand {
            target: target % 3 + 1,
            ..message
        };
        let mut other = Downlink::new(&CANOPY.public_key_hex()).expect("a key");
        assert_eq!(
            other.accept(&elsewhere.encode_to_vec(), NOW),
            Err(Refused::Signature)
        );
    }
});
