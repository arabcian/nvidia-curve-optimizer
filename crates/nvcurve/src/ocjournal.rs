//! Curve journal: which curve each NVIDIA GPU ran from when, per boot. One line per successful curve write:
//!
//!   /var/lib/nvcurve/oc-journal.jsonl   (root-owned, world-readable, JSON lines)
//!   {"t": epoch s, "boot": boot_id, "kind": "gpu_curve", "gpu": NvAPI index, "state": "reset" | "profile:NAME" | …,
//!    "values"?: what was written, "fp"?: 8 hex digits}
//!
//! "values" and "fp" (a fingerprint of the values) tell two curves with the same name apart. A reboot or driver
//! reload puts the stock curve back. Root only, never fatal: a failed write is ignored.

use crate::nvapi::Gpu;
use serde_json::{json, Map, Value};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

pub const FILE: &str = "/var/lib/nvcurve/oc-journal.jsonl";
const MAX_BYTES: u64 = 256 * 1024;
const KEEP_BYTES: usize = 128 * 1024;

/// FNV-1a 64 of the compact JSON (serde_json's map is sorted, so equal values give equal text), 8 hex digits.
pub fn fingerprint(values: &Value) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in values.to_string().bytes() { h ^= u64::from(b); h = h.wrapping_mul(0x0100_0000_01b3); }
    format!("{:08x}", (h >> 32) as u32 ^ h as u32)
}

pub fn record(gpu_index: usize, state: &str) { record_values(gpu_index, state, None) }

/// With the profile that was applied: its fingerprint always, the values themselves up to 8 KiB.
pub fn record_values(gpu_index: usize, state: &str, values: Option<&Value>) {
    if unsafe { libc::geteuid() } != 0 || crate::unlock::secure_dir(crate::bootguard::GUARD_DIR).is_err() { return; }
    let path = Path::new(FILE);
    // Rotation: keep the newest half (whole lines) once the file passes MAX_BYTES.
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file() && m.len() > MAX_BYTES) {
        if let Ok(old) = crate::atomicio::read_regular(path, 4 * MAX_BYTES) {
            let old = old.as_bytes();
            let cut = old.len().saturating_sub(KEEP_BYTES);
            let start = old[cut..].iter().position(|b| *b == b'\n').map_or(old.len(), |i| cut + i + 1);
            let _ = crate::atomicio::write_bytes(path, &old[start..], 0o644);
        }
    }
    let mut line = json!({
        "t": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0),
        "boot": crate::bootguard::boot_id(), "kind": "gpu_curve", "gpu": gpu_index, "state": state,
    });
    if let Some(v) = values.filter(|v| !v.is_null()) {
        line["fp"] = json!(fingerprint(v));
        if v.to_string().len() <= 8192 { line["values"] = v.clone(); }
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).mode(0o644)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC).open(path) {
        let _ = writeln!(f, "{line}");
    }
}

/// What a journal line keeps of a profile: the settings, not its name or dates.
pub fn values(profile: &Value) -> Value {
    let mut v = profile.clone();
    if let Some(o) = v.as_object_mut() { o.remove("name"); o.remove("saved_at"); o.remove("created"); }
    v
}

/// A saved profile that was just applied.
pub fn record_profile(gpu_index: usize, name: &str, path: &Path) {
    let saved = crate::atomicio::read_regular(path, crate::profiles::native::MAX_PROFILE_BYTES).ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok());
    record_values(gpu_index, &format!("profile:{name}"), saved.as_ref().map(values).as_ref());
}

/// The offsets the GPU holds now, for writes that are not a profile.
pub fn record_live(gpu_index: usize, gpu: Gpu, state: &str) {
    let Ok(offsets) = crate::hal::vfcurve::read_clock_offsets(gpu) else { return record(gpu_index, state) };
    let deltas: Map<String, Value> = offsets.iter().enumerate().filter(|(_, &d)| d != 0)
        .map(|(i, &d)| (i.to_string(), d.into())).collect();
    if deltas.is_empty() { return record(gpu_index, "reset"); }
    record_values(gpu_index, state, Some(&json!({"curve_deltas": deltas})));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fingerprint_tells_values_apart() {
        let a = serde_json::json!({"0.0.1": -20, "0.0.0": -25});
        let b = serde_json::json!({"0.0.0": -25, "0.0.1": -20});
        let c = serde_json::json!({"0.0.0": -25, "0.0.1": -15});
        assert_eq!(fingerprint(&a), fingerprint(&b));
        assert_ne!(fingerprint(&a), fingerprint(&c));
        assert_eq!(fingerprint(&a).len(), 8);
    }
}
