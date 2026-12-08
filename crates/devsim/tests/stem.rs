//! The simulated Stem keeps the firmware's command rules (PRO-021, DEC-029),
//! so a hub tested against it meets the same Stem it will meet on a board.

#![allow(clippy::expect_used)]

use prost::Message as _;
use tendrix_devsim::Devsim;
use tendrix_genome::v1;
use tendrix_hub_common::bus::Incoming;
use tendrix_hub_common::Topics;
use tendrix_terrarium::scenarios;

fn stem() -> Devsim {
    let sc = scenarios::by_key("balcony-summer").expect("scenario");
    Devsim::from_scenario(&sc, Topics::new("site").expect("site"), "stem-a", 1)
}

fn send(sim: &mut Devsim, seq: u64, open: bool) -> Option<v1::ValveAck> {
    let cmd = v1::ValveCommand {
        at: 0,
        seq,
        output: 1,
        open,
        lease_s: 90,
    };
    sim.on_valve_command(&Incoming {
        topic: sim.cmd_topic(),
        payload: cmd.encode_to_vec(),
    })
}

#[test]
fn a_stale_close_still_closes_and_is_acked() {
    let mut sim = stem();
    assert!(send(&mut sim, 5, true).is_some_and(|a| a.is_open));
    let ack = send(&mut sim, 3, false).expect("a close is always answered");
    assert!(!ack.is_open);
    assert!(!sim.output_open(1), "a late close left the valve open");
}

#[test]
fn a_stale_close_does_not_let_old_opens_back_in() {
    let mut sim = stem();
    send(&mut sim, 10, true);
    send(&mut sim, 3, false);
    assert!(
        send(&mut sim, 4, true).is_none(),
        "a replayed open was applied"
    );
    assert!(!sim.output_open(1));
}
