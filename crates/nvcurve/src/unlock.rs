//! Unlock PIN: the gate in front of the root writes that put a new value on the hardware.
//!
//! At polkit security level 1 an administrator at the machine runs the root helper without a password. Any
//! program running as that user could do the same, so the helper refuses those writes unless the request comes
//! from an app window the user unlocked with a 4-digit PIN.
//!
//!   * The PIN is set with the administrator password (a helper of its own, polkit auth_admin).
//!     Stored as a salted, iterated SHA-256 in PIN_FILE (root, 0600): unprivileged code never sees it.
//!   * "unlock" checks it and records the process that ran pkexec — the GUI — with its start time in
//!     UNLOCK_FILE. That record is the grant: it lasts until the GUI exits or locks.
//!   * `require` accepts a request only if the process that ran pkexec is the recorded one. Another program
//!     cannot borrow the grant, not even one the GUI started (a tool found on the user's PATH could be anyone's).
//!   * Wrong PINs: from the 5th failure on, each further try waits 1, 2, 4 … minutes; after MAX_FAILURES the PIN
//!     is disabled until it is set again with the administrator password. The counter survives a reboot.
//!   * Profiles already stored under /etc/nvcurve/profiles are applied without it: storing one needed it.
//!   * Not through pkexec (a root shell, sudo): nothing to gate.

use serde_json::{json, Value};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};

pub const PIN_FILE: &str = "/etc/nvcurve/pin.json";
const PIN_DIR: &str = "/etc/nvcurve";
const STATE_FILE: &str = "/var/lib/nvcurve/pin-state.json";
const STATE_DIR: &str = "/var/lib/nvcurve";
const UNLOCK_FILE: &str = "/run/nvcurve-gui/unlock.json";
const RUN_DIR: &str = "/run/nvcurve-gui";
const LOCK_FILE: &str = "/run/nvcurve-gui/unlock.lock";
const ROUNDS: u32 = 20_000;
/// Free tries before the waits start.
const FREE_FAILURES: u32 = 4;
/// Wrong PINs in a row after which the PIN is disabled (10 of 10 000 PINs: a 0.1 % chance to guess).
pub const MAX_FAILURES: u32 = 10;

/// One PIN operation at a time, waited for up to 30 s.
fn state_lock() -> Result<std::fs::File, String> {
    secure_dir(RUN_DIR)?;
    let f = std::fs::OpenOptions::new().create(true).read(true).write(true).mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC).open(LOCK_FILE)
        .map_err(|e| format!("{LOCK_FILE}: {e}"))?;
    for _ in 0..300 {
        if unsafe { libc::flock(std::os::unix::io::AsRawFd::as_raw_fd(&f), libc::LOCK_EX | libc::LOCK_NB) } == 0 { return Ok(f); }
        let e = std::io::Error::last_os_error();
        if !matches!(e.raw_os_error(), Some(libc::EWOULDBLOCK) | Some(libc::EINTR)) { return Err(format!("{LOCK_FILE}: {e}")); }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Err("another PIN operation is still running (waited 30 s)".into())
}

/// Creates (or verifies) a root-owned, non-symlink directory that is not group/other-writable.
pub(crate) fn secure_dir(p: &str) -> Result<(), String> {
    match std::fs::DirBuilder::new().mode(0o755).create(p) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(format!("{p}: {e}")),
    }
    let m = std::fs::symlink_metadata(p).map_err(|e| format!("{p}: {e}"))?;
    if !m.is_dir() || m.uid() != 0 || m.mode() & 0o022 != 0 {
        return Err(format!("{p} is not a root-owned private directory; refusing to use it"));
    }
    Ok(())
}

/// Start time of `pid` (/proc/<pid>/stat field 22). With the pid it identifies one process for its whole life.
fn proc_start_time(pid: i32) -> Option<u64> {
    if pid <= 1 { return None; }
    let s = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // comm (field 2) may contain spaces and ')': fields after the last ')'.
    s[s.rfind(')')? + 1..].split_whitespace().nth(19)?.parse().ok()
}

fn now() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) }

pub fn pin_ok(pin: &str) -> bool { pin.len() == 4 && pin.bytes().all(|b| b.is_ascii_digit()) }

fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }

/// Salted, iterated SHA-256 of the PIN.
pub fn digest(salt: &[u8], pin: &str, rounds: u32) -> [u8; 32] {
    let mut h = crate::sha256::sha256(&[salt, pin.as_bytes()].concat());
    for _ in 1..rounds { h = crate::sha256::sha256(&[&h[..], salt].concat()); }
    h
}

/// Constant-time comparison (the stored digest is root-only, but there is no reason to leak timing).
fn same(a: &[u8], b: &[u8]) -> bool { a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0 }

fn random(n: usize) -> Result<Vec<u8>, String> {
    let mut v = vec![0u8; n];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut v)).map_err(|e| format!("/dev/urandom: {e}"))?;
    Ok(v)
}

/// Atomic root-owned write with mode 0600 (write_root_file makes 0644).
fn write_private(p: &str, body: &[u8]) -> Result<(), String> {
    let tmp = format!("{p}.{}.tmp", std::process::id());
    let _ = std::fs::remove_file(&tmp);
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC).open(&tmp).map_err(|e| format!("{tmp}: {e}"))?;
    let res = f.write_all(body).and_then(|_| f.set_permissions(std::fs::Permissions::from_mode(0o600))).and_then(|_| f.sync_all());
    drop(f);
    if let Err(e) = res.and_then(|_| std::fs::rename(&tmp, p)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{p}: {e}"));
    }
    // The rename itself survives a power cut only once the directory is synced (as in write_root_file).
    if let Some(dir) = std::path::Path::new(p).parent() {
        if let Ok(d) = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC).open(dir) { let _ = d.sync_all(); }
    }
    Ok(())
}

/// Reads a root-owned 0600 file (no symlink).
fn read_private(p: &str) -> Option<Value> {
    let limit = 4096;
    let f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC).open(p).ok()?;
    let m = f.metadata().ok()?;
    if !m.is_file() || m.uid() != 0 || m.mode() & 0o077 != 0 || m.len() > limit { return None; }
    let mut s = String::new();
    (&f).take(limit + 1).read_to_string(&mut s).ok()?;
    if s.len() as u64 > limit { return None; }
    serde_json::from_str(&s).ok()
}

#[derive(Default, Debug, PartialEq)]
pub struct Failures { pub count: u32, pub until: u64 }

impl Failures {
    fn load() -> Failures { Failures::from_value(&read_private(STATE_FILE).unwrap_or(Value::Null)) }
    fn from_value(v: &Value) -> Failures {
        Failures { count: v["failures"].as_u64().unwrap_or(0).min(u64::from(u32::MAX)) as u32, until: v["until"].as_u64().unwrap_or(0) }
    }
    fn save(&self) -> Result<(), String> {
        secure_dir(STATE_DIR)?;
        write_private(STATE_FILE, json!({"failures": self.count, "until": self.until}).to_string().as_bytes())
    }
    /// After one more wrong PIN at `t`: the count and the earliest time of the next try.
    pub fn failed(&self, t: u64) -> Failures {
        let count = self.count + 1;
        let wait = if count > FREE_FAILURES { 60u64 << (count - FREE_FAILURES - 1).min(6) } else { 0 };
        Failures { count, until: t + wait }
    }
    pub fn disabled(&self) -> bool { self.count >= MAX_FAILURES }
}

/// The process that ran pkexec (our parent) and the user pkexec authenticated. None when not run through pkexec.
fn pkexec_caller() -> Option<(i32, u32)> {
    let uid = std::env::var("PKEXEC_UID").ok()?.parse::<u32>().ok()?;
    Some((unsafe { libc::getppid() }, uid))
}

fn proc_ruid(pid: i32) -> Option<u32> {
    let s = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    s.lines().find_map(|l| l.strip_prefix("Uid:"))?.split_whitespace().next()?.parse().ok()
}

fn grant() -> Option<Value> { read_private(UNLOCK_FILE) }

/// True if the recorded process (pid + start time) is `pid` itself: the process that ran pkexec must be the
/// unlocked GUI. Its children (tools it starts, some found on the user's PATH) do not inherit the grant.
fn on_chain(pid: i32, granted: i32, start: u64) -> bool {
    pid > 1 && pid == granted && proc_start_time(pid) == Some(start)
}

fn locked_reply(why: &str) -> Value {
    json!({"ok": false, "locked": true, "pin_set": std::path::Path::new(PIN_FILE).exists(), "error": why})
}

/// The decision itself, without the system: `grant` is UNLOCK_FILE's content, `chain(pid, start)` tells whether that
/// process is the caller itself.
fn decide(pin_set: bool, grant: Option<&Value>, uid: u32, chain: impl Fn(i32, u64) -> bool) -> Result<(), &'static str> {
    if !pin_set { return Err("no unlock PIN is set: set one in the app (the lock button), then unlock to write new values"); }
    let Some(g) = grant else { return Err("the app is locked: unlock it with your PIN (the lock button) to write new values") };
    let (Some(gpid), Some(gstart), Some(guid)) = (g["pid"].as_i64(), g["start"].as_u64(), g["uid"].as_u64()) else {
        return Err("the app is locked: unlock it with your PIN");
    };
    if guid != u64::from(uid) || !chain(gpid as i32, gstart) {
        return Err("only the window that was unlocked with the PIN can write new values");
    }
    Ok(())
}

/// The gate. Ok when not run through pkexec, or when the caller is the unlocked GUI. Err carries the reply
/// to send back.
pub fn require() -> Result<(), Value> {
    let Some((ppid, uid)) = pkexec_caller() else { return Ok(()) };
    let pin_set = std::path::Path::new(PIN_FILE).exists();
    decide(pin_set, grant().as_ref(), uid, |pid, start| on_chain(ppid, pid, start)).map_err(locked_reply)
}

/// {"op":"pin_status"}: whether a PIN is set, whether the caller holds the grant, the wait after wrong PINs.
pub fn status() -> Value {
    let f = Failures::load();
    let unlocked = match (pkexec_caller(), grant()) {
        (Some((ppid, uid)), Some(g)) => g["uid"].as_u64() == Some(u64::from(uid))
            && on_chain(ppid, g["pid"].as_i64().unwrap_or(0) as i32, g["start"].as_u64().unwrap_or(0)),
        _ => false,
    };
    json!({"ok": true, "pin_set": std::path::Path::new(PIN_FILE).exists(), "unlocked": unlocked,
           "failures": f.count, "max_failures": MAX_FAILURES,
           "disabled": f.disabled(), "wait_seconds": f.until.saturating_sub(now())})
}

/// {"op":"unlock","pin":"1234"} through pkexec: the process that ran pkexec gets the grant.
pub fn unlock(pin: &str) -> Value {
    let Some((ppid, uid)) = pkexec_caller() else { return json!({"ok": false, "error": "unlock is only available through pkexec"}) };
    if uid == 0 || proc_ruid(ppid) != Some(uid) { return json!({"ok": false, "error": "the caller does not belong to the authenticated user"}); }
    let Some(start) = proc_start_time(ppid) else { return json!({"ok": false, "error": "caller process not found"}) };
    let _l = match state_lock() { Ok(l) => l, Err(e) => return json!({"ok": false, "error": e}) };
    let f = Failures::load();
    if f.disabled() {
        return json!({"ok": false, "disabled": true, "error": format!("{MAX_FAILURES} wrong PINs: the PIN is disabled. Set a new one (administrator password).")});
    }
    let t = now();
    if f.until > t { return json!({"ok": false, "wait_seconds": f.until - t, "error": format!("too many wrong PINs: try again in {} s", f.until - t)}); }
    let Some(stored) = read_private(PIN_FILE) else { return json!({"ok": false, "pin_set": false, "error": "no unlock PIN is set"}) };
    let salt = stored["salt"].as_str().map(unhex).unwrap_or_default();
    let want = stored["hash"].as_str().map(unhex).unwrap_or_default();
    let rounds = stored["rounds"].as_u64().unwrap_or(u64::from(ROUNDS)).clamp(1, 1_000_000) as u32;
    // Counted before the PIN is compared: when the count cannot be stored, no guess is answered.
    let n = f.failed(t);
    if let Err(e) = n.save() { return json!({"ok": false, "error": format!("the PIN cannot be checked: {e}")}); }
    if !pin_ok(pin) || salt.is_empty() || !same(&digest(&salt, pin, rounds), &want) {
        let left = MAX_FAILURES.saturating_sub(n.count);
        return json!({"ok": false, "wrong_pin": true, "tries_left": left, "wait_seconds": n.until.saturating_sub(t),
                      "disabled": n.disabled(), "error": if n.disabled() { "wrong PIN: the PIN is now disabled".to_owned() } else { format!("wrong PIN ({left} tries left)") }});
    }
    let _ = Failures::default().save();
    if let Err(e) = secure_dir(RUN_DIR).and_then(|_| write_private(UNLOCK_FILE, json!({"pid": ppid, "start": start, "uid": uid, "t": t}).to_string().as_bytes())) {
        return json!({"ok": false, "error": e});
    }
    json!({"ok": true, "unlocked": true})
}

/// {"op":"lock"}: the caller gives up its grant. Anyone may lock; a grant held by another process is left
/// alone unless it is stale.
pub fn lock() -> Value {
    let _lock = match state_lock() { Ok(lock) => lock, Err(e) => return json!({"ok":false,"error":e}) };
    let Some(g) = grant() else { return json!({"ok": true, "locked": true}) };
    let (gpid, gstart) = (g["pid"].as_i64().unwrap_or(0) as i32, g["start"].as_u64().unwrap_or(0));
    let mine = pkexec_caller().is_some_and(|(ppid, _)| on_chain(ppid, gpid, gstart));
    let stale = proc_start_time(gpid) != Some(gstart);
    if stale || mine { let _ = std::fs::remove_file(UNLOCK_FILE); }
    json!({"ok": true, "locked": true})
}

/// {"op":"pin_set","pin":"1234"} (the PIN helper, the administrator password every time): stores a new PIN,
/// clears the wrong-PIN counter and every grant.
pub fn set_pin(pin: &str) -> Value {
    if !pin_ok(pin) { return json!({"ok": false, "error": "the PIN must be exactly 4 digits"}); }
    let _l = match state_lock() { Ok(l) => l, Err(e) => return json!({"ok": false, "error": e}) };
    let salt = match random(16) { Ok(s) => s, Err(e) => return json!({"ok": false, "error": e}) };
    let body = json!({"salt": hex(&salt), "hash": hex(&digest(&salt, pin, ROUNDS)), "rounds": ROUNDS});
    if let Err(e) = secure_dir(PIN_DIR).and_then(|_| write_private(PIN_FILE, body.to_string().as_bytes())) {
        return json!({"ok": false, "error": e});
    }
    let _ = Failures::default().save();
    let _ = std::fs::remove_file(UNLOCK_FILE);
    json!({"ok": true, "message": "PIN set: unlock the app with it to write new values"})
}

fn unhex(s: &str) -> Vec<u8> {
    if s.len() % 2 != 0 || !s.is_ascii() { return Vec::new(); }
    (0..s.len()).step_by(2).map_while(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_shape() {
        assert!(pin_ok("0000") && pin_ok("9381"));
        for bad in ["", "123", "12345", "12a4", " 123", "١٢٣٤"] { assert!(!pin_ok(bad), "{bad}"); }
    }

    #[test]
    fn digest_depends_on_salt_pin_and_rounds() {
        let a = digest(b"salt", "1234", 10);
        assert_eq!(a, digest(b"salt", "1234", 10));
        assert_ne!(a, digest(b"salT", "1234", 10));
        assert_ne!(a, digest(b"salt", "1235", 10));
        assert_ne!(a, digest(b"salt", "1234", 11));
        assert_eq!(unhex(&hex(&a)), a.to_vec());
        assert!(same(&a, &a) && !same(&a, &a[..31]));
    }

    #[test]
    fn non_ascii_digest_text_is_invalid_not_a_panic() {
        assert!(unhex("aéb").is_empty());  // 4 bytes: the 2-byte pair would split é
    }

    #[test]
    fn huge_failure_count_stays_disabled() {
        let f = Failures::from_value(&json!({"failures": 4_294_967_296u64, "until": 7}));
        assert!(f.disabled(), "{f:?}");
        assert_eq!(Failures::from_value(&Value::Null), Failures::default());
    }

    #[test]
    fn waits_grow_and_the_pin_is_disabled() {
        let mut f = Failures::default();
        for _ in 0..FREE_FAILURES { f = f.failed(1000); assert_eq!(f.until, 1000); }
        f = f.failed(1000);
        assert_eq!(f.until, 1060);
        f = f.failed(2000);
        assert_eq!(f.until, 2120);
        while !f.disabled() { f = f.failed(5000); }
        assert_eq!(f.count, MAX_FAILURES);
    }

    #[test]
    fn grant_decisions() {
        let g = json!({"pid": 4242, "start": 99, "uid": 1000});
        let gui = |pid: i32, start: u64| pid == 4242 && start == 99;
        assert!(decide(true, Some(&g), 1000, gui).is_ok());
        assert!(decide(false, Some(&g), 1000, gui).is_err(), "no PIN set");
        assert!(decide(true, None, 1000, gui).is_err(), "not unlocked");
        assert!(decide(true, Some(&g), 1000, |_, _| false).is_err(), "another program, same user");
        assert!(decide(true, Some(&g), 1001, gui).is_err(), "another user");
        assert!(decide(true, Some(&json!({"pid": 4242})), 1000, gui).is_err(), "malformed grant");
    }

    #[test]
    fn not_through_pkexec_is_not_gated() {
        // The test process has no PKEXEC_UID: a root service or sudo run is not asked for the PIN.
        if std::env::var("PKEXEC_UID").is_err() { assert!(require().is_ok()); }
    }

    #[test]
    fn own_chain() {
        let me = std::process::id() as i32;
        let start = proc_start_time(me).unwrap();
        assert!(on_chain(me, me, start));
        assert!(!on_chain(me, me, start + 1));
        // A descendant of the unlocked process is not the unlocked process.
        let parent = unsafe { libc::getppid() };
        if let Some(ps) = proc_start_time(parent) { assert!(!on_chain(me, parent, ps)); }
    }
}
