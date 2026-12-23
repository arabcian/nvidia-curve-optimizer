//! nvcurve-pin-helper: sets the unlock PIN (unlock.rs). Its polkit action asks for the administrator
//! password every time, at every security level; nvcurve-root-helper cannot set a PIN.
//!
//! stdin: {"op": "pin_set", "pin": "1234"}

use nvcurve::unlock;
use serde_json::{json, Value};
use std::io::Read;

fn run() -> Value {
    if unsafe { libc::geteuid() } != 0 { return json!({"ok": false, "error": "must run as root"}); }
    // pkexec passes the caller's umask through; no core dumps with the PIN in them.
    unsafe {
        libc::umask(0o022);
        let zero = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        libc::setrlimit(libc::RLIMIT_CORE, &zero);
        libc::alarm(60);
    }
    let mut text = String::new();
    if let Err(e) = std::io::stdin().lock().take(4096).read_to_string(&mut text) {
        return json!({"ok": false, "error": format!("failed to read stdin: {e}")});
    }
    match serde_json::from_str::<Value>(&text) {
        Ok(v) if v["op"] == "pin_set" => unlock::set_pin(v["pin"].as_str().unwrap_or("")),
        Ok(_) => json!({"ok": false, "error": "unknown op"}),
        Err(e) => json!({"ok": false, "error": format!("Invalid JSON on stdin: {e}")}),
    }
}

fn main() {
    let mut v = run();
    if let Some(o) = v.as_object_mut() { o.insert("helper_version".into(), json!(env!("CARGO_PKG_VERSION"))); }
    println!("{v}");
    std::process::exit(if v["ok"] == true { 0 } else { 1 });
}
