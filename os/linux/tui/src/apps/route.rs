//! What a card app may open in the core (ipc `Open`, `Cx::open`): the core
//! screens it cannot build itself, and other card apps. Core screens call
//! `Cx::open` the same way, so a target means one thing everywhere.
//!
//! | target | arg | opens |
//! |---|---|---|
//! | `dial` | digits to start with | the dialler |
//! | `call` | a number | the call screen, dialling it |
//! | `sms` | a number | the conversation with it |
//! | `calllog` | | the call log |
//! | `contacts` | | contacts |
//! | `alerts` | | notifications |
//! | `power` | | the power page |
//! | `lock` | | locks the phone |
//! | `app` | `<card id>[ <arg>]` | another card app (`apps::card`) |

use crate::app::{Cx, Nav};

pub fn open(cx: &mut Cx, target: &str, arg: &str) -> Nav {
    match target {
        "dial" => Nav::Push(Box::new(super::dial::Dial::new(arg.into()))),
        "call" if !arg.is_empty() => Nav::Push(Box::new(super::call::CallScreen::new(Some(arg.into())))),
        "sms" if !arg.is_empty() => Nav::Push(Box::new(super::msgs::Chat::new(arg.into()))),
        "calllog" => Nav::Push(Box::new(super::calllog::CallLog::new())),
        "contacts" => Nav::Push(Box::new(super::contacts::Contacts::new())),
        "alerts" => Nav::Push(Box::new(super::notifs::screen())),
        "power" => Nav::Push(Box::new(super::power::screen())),
        "lock" => {
            cx.locked = true;
            Nav::Stay
        }
        "app" => {
            let (id, rest) = arg.split_once(' ').unwrap_or((arg, ""));
            match super::card::info(id) {
                Some(info) => crate::launcher::open_with(cx, info, rest),
                None => {
                    eprintln!("wtui: open app {id:?}: no such card app");
                    Nav::Stay
                }
            }
        }
        _ => {
            eprintln!("wtui: open {target:?} {arg:?}: not a core target");
            Nav::Stay
        }
    }
}
