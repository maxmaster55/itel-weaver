//! Host-only tests of the call-state logic; no firmware imports.
#[path = "../src/call_state.rs"]
mod call_state;
use call_state::{pick_sim, reconcile_call, setup_ind_rings, stock_call_of, StockCall};
use wp_shell::platform::CallPhase as P;

const GRACE: u32 = 4000;

#[test]
fn stock_states_decode() {
    assert_eq!(stock_call_of(0), StockCall::None);
    assert_eq!(stock_call_of(2), StockCall::Outgoing);
    assert_eq!(stock_call_of(3), StockCall::Active);
    assert_eq!(stock_call_of(4), StockCall::Incoming);
    assert_eq!(stock_call_of(5), StockCall::Other);
    assert_eq!(stock_call_of(6), StockCall::Other);
}

#[test]
fn a_missed_incoming_signal_is_caught() {
    assert_eq!(reconcile_call(P::Idle, StockCall::Incoming, 0, GRACE), P::Incoming);
}

#[test]
fn a_missed_connect_signal_is_caught() {
    for p in [P::Dialing, P::Alerting, P::Incoming] {
        assert_eq!(reconcile_call(p, StockCall::Active, 0, GRACE), P::Active);
    }
}

#[test]
fn a_refused_dial_ends_after_the_grace_time() {
    assert_eq!(reconcile_call(P::Dialing, StockCall::None, 1000, GRACE), P::Dialing);
    assert_eq!(reconcile_call(P::Dialing, StockCall::None, GRACE, GRACE), P::Idle);
}

#[test]
fn a_missed_disconnect_signal_is_caught() {
    for p in [P::Alerting, P::Active, P::Incoming] {
        assert_eq!(reconcile_call(p, StockCall::None, GRACE, GRACE), P::Idle);
    }
}

#[test]
fn nothing_changes_when_both_agree() {
    assert_eq!(reconcile_call(P::Idle, StockCall::None, 99999, GRACE), P::Idle);
    assert_eq!(reconcile_call(P::Active, StockCall::Active, 0, GRACE), P::Active);
    assert_eq!(reconcile_call(P::Dialing, StockCall::Outgoing, 0, GRACE), P::Dialing);
    assert_eq!(reconcile_call(P::Alerting, StockCall::Outgoing, 0, GRACE), P::Alerting);
    assert_eq!(reconcile_call(P::Incoming, StockCall::Incoming, 0, GRACE), P::Incoming);
    // a second (held or waiting) call never ends or changes the first
    assert_eq!(reconcile_call(P::Active, StockCall::Other, 99999, GRACE), P::Active);
    assert_eq!(reconcile_call(P::Idle, StockCall::Other, 0, GRACE), P::Idle);
    // a call stock runs without us is not adopted (no screen for it)
    assert_eq!(reconcile_call(P::Idle, StockCall::Active, 0, GRACE), P::Idle);
    assert_eq!(reconcile_call(P::Idle, StockCall::Outgoing, 0, GRACE), P::Idle);
}

#[test]
fn the_ready_sim_is_used() {
    assert_eq!(pick_sim([true, false]), 0);
    assert_eq!(pick_sim([false, true]), 1);
    assert_eq!(pick_sim([true, true]), 0);
    assert_eq!(pick_sim([false, false]), 0);
}

#[test]
fn setup_ind_rings_only_when_stock_rings() {
    let mut sig = [0u8; 264];
    assert!(!setup_ind_rings(&sig)); // call_form 0: stock waits for another signal
    sig[0x80] = 1;
    assert!(setup_ind_rings(&sig));
    sig[0x80] = 2;
    assert!(setup_ind_rings(&sig));
    sig[0x78] = 2; // stock releases this call type itself
    assert!(!setup_ind_rings(&sig));
    sig[0x78] = 0;
    sig[0x80] = 3;
    assert!(!setup_ind_rings(&sig));
    assert!(setup_ind_rings(&sig[..100])); // too short to tell
}
