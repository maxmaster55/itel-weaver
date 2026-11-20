//! Pure call-state logic of the hosted build; no firmware calls, so the
//! host tests (tests/call_state.rs) can run it. Stock facts: docs/calls-and-sms.md.
use wp_shell::platform::CallPhase;

/// Stock's own state of its current call (ccapp.c call context).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StockCall {
    None,
    Outgoing,
    Active,
    Incoming,
    /// Held or waiting: a second call, which WeaverOS does not drive.
    Other,
}

/// Decode the value of stock's call-state getter (`FW_CC_CALL_STATE`).
pub fn stock_call_of(raw: u32) -> StockCall {
    match raw {
        0 => StockCall::None,
        2 => StockCall::Outgoing,
        3 => StockCall::Active,
        4 => StockCall::Incoming,
        _ => StockCall::Other,
    }
}

/// What WeaverOS should believe about the call, given what it believes now,
/// what stock says, and for how long stock has said "no call" (ms). Signals
/// drive the phase; this catches a missed or misread signal and a dial that
/// stock refused, so the call screen can never be stuck or blind.
/// `grace_ms`: how long "no call" is tolerated while WeaverOS thinks there
/// is one (a dial takes a moment to reach stock's call table).
pub fn reconcile_call(phase: CallPhase, stock: StockCall, none_for_ms: u32, grace_ms: u32) -> CallPhase {
    use CallPhase as P;
    match (phase, stock) {
        // Only a ringing call is adopted: it has a screen to show. A call
        // stock started on its own has none here, and is left to stock.
        (P::Idle, StockCall::Incoming) => P::Incoming,
        (P::Idle, _) => P::Idle,
        (P::Dialing | P::Alerting | P::Incoming, StockCall::Active) => P::Active,
        (_, StockCall::None) if none_for_ms >= grace_ms => P::Idle,
        (p, _) => p,
    }
}

/// The SIM to use: the first slot stock calls usable, else slot 0.
pub fn pick_sim(ok: [bool; 2]) -> u32 {
    if !ok[0] && ok[1] {
        1
    } else {
        0
    }
}

/// Whether stock's call app rings for this APP_MN_SETUP_IND (0xA165). It
/// does only when call_form (u32 at +0x80) is 1 or 2, and it releases the
/// call itself when call_type (u32 at +0x78) is 2 (dispatcher 0x880e467c,
/// CC_CallSetupInd 0x880e7274). WeaverOS must agree, or it would show a
/// call that stock cannot answer. A signal too short to tell does ring:
/// the check against stock's call table corrects it either way.
pub fn setup_ind_rings(raw: &[u8]) -> bool {
    if raw.len() < 132 {
        return true;
    }
    let u32_at = |o: usize| u32::from_le_bytes([raw[o], raw[o + 1], raw[o + 2], raw[o + 3]]);
    u32_at(0x78) != 2 && matches!(u32_at(0x80), 1 | 2)
}
