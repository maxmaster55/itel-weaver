//! The Agent's chats over devlink (devsvc.rs routes, devlink MCP tools
//! agent_chats, agent_ask, agent_retry, agent_delete): what the screen
//! shows, and the same actions.

use super::store::{self, Req};
use serde_json::{json, Map, Value};
use std::path::Path;

fn chat(r: &Req) -> Value {
    json!({
        "id": r.id,
        "state": r.st.chip(),
        "text": r.text,
        "voice_s": r.voice,
        "line": r.line(),
        "why": r.why,
        "raw": r.raw,
        "agent": r.msg,
        "understood_en": r.heard,
        "understood_ar": r.heard_ar,
        "app": r.app,
        "link": r.link,
        "updated": r.upd,
        "can_retry": r.can_retry(),
        "closes_issue": store::issue_to_close(r),
    })
}

/// One route: Ok(the answer) or Err((HTTP code, why)).
pub fn route(data: &Path, host: bool, route: &str, a: &Map<String, Value>) -> Result<Value, (u16, String)> {
    store::init(data, &super::apps_dir_for(data, host));
    let id = || a.get("id").and_then(|v| v.as_str()).map(str::to_string).ok_or((400, "id=<chat id from GET /agent>".to_string()));
    match route {
        "GET /agent" => {
            let (_, reqs) = store::snapshot();
            let conf = store::conf();
            Ok(json!({ "set_up": conf.is_ok(), "problem": conf.err().unwrap_or_default(), "busy": store::busy(), "chats": reqs.iter().map(chat).collect::<Vec<_>>() }))
        }
        "POST /agent/ask" => {
            let text = a.get("text").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
            if text.is_empty() {
                return Err((400, "text=<what to build>".into()));
            }
            let id = store::submit(&text, None).map_err(|e| (409, e))?;
            Ok(json!({ "id": id, "state": "sending" }))
        }
        "POST /agent/retry" => {
            store::retry(&id()?).map_err(|e| (409, e))?;
            Ok(json!({ "ok": true }))
        }
        "POST /agent/delete" => {
            if a.get("all").and_then(|v| v.as_bool()) == Some(true) {
                let n = store::clear();
                return Ok(json!({ "deleted": "all", "closing_issues": n }));
            }
            let n = store::delete(&id()?).map_err(|e| (404, e))?;
            Ok(json!({ "deleted": true, "closing_issue": n }))
        }
        _ => Err((404, "no such agent route".into())),
    }
}
