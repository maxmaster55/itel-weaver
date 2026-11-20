//! What a setting does when it changes (Settings pages and devlink's
//! `POST /settings` alike): AT commands for the radio and call options,
//! the modem service for data, the display, the time zone.

use super::spawn;
use crate::app::Cx;
use crate::theme::Theme;

pub fn fx_look(cx: &mut Cx) {
    cx.t = Theme::from_conf(&cx.look);
    cx.apply_display();
}
pub fn fx_airplane(cx: &mut Cx) {
    let on = cx.prefs.airplane;
    cx.at(if on { "AT+CFUN=4" } else { "AT+CFUN=1" }, 15000);
    cx.say(if on { "Airplane mode: radio off" } else { "Radio on" });
}
pub fn fx_data(cx: &mut Cx) {
    let on = cx.prefs.data;
    cx.modem_conf("DATA", if on { "1" } else { "0" });
    if !cx.host {
        spawn(&format!("{} data {}", super::PHONED, if on { "on" } else { "off" }));
    }
    cx.say(if on { "Mobile data on" } else { "Mobile data off" });
}
pub fn fx_callwait(cx: &mut Cx) {
    let on = cx.prefs.call_wait as u8;
    cx.at(&format!("AT+CCWA=1,{on},1"), 20000);
}
pub fn fx_clir(cx: &mut Cx) {
    let n = cx.prefs.caller_id;
    cx.at(&format!("AT+CLIR={n}"), 5000);
}
pub fn fx_vol(cx: &mut Cx) {
    let v = cx.prefs.call_vol;
    cx.at(&format!("AT+CLVL={v}"), 5000);
}
pub fn fx_ring(cx: &mut Cx) {
    cx.snd.stop();
    cx.tone(crate::sound::SoundKind::Ringtone, cx.prefs.ring_tone);
}
pub fn fx_msg(cx: &mut Cx) {
    cx.snd.stop();
    cx.tone(crate::sound::SoundKind::Message, cx.prefs.msg_tone);
}
pub fn fx_tz(cx: &mut Cx) {
    cx.apply_tz();
    // the RTC holds local time: keep it in step with the new zone
    if !cx.host {
        crate::rtc::save();
    }
}
/// After devlink changed a setting (devsvc.rs): what the page would do.
pub fn apply_key(cx: &mut Cx, key: &str) {
    match key {
        "theme" | "brightness" | "keylight" | "saver" => fx_look(cx),
        "airplane" => fx_airplane(cx),
        "data" => fx_data(cx),
        "call_wait" => fx_callwait(cx),
        "caller_id" => fx_clir(cx),
        "call_vol" => fx_vol(cx),
        "tz_min" => fx_tz(cx),
        _ => {}
    }
}
