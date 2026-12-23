//! nvcurve root helper — pkexec target for the NVIDIA tab.
//! Port of apps/nvcurve/root_helper.py; same JSON protocol:
//!   stdin  {"op": "<name>", ...op fields at top level...}
//!   stdout {"ok": bool, "message"|"error": str}
//!
//! Everything runs in-process on one NvAPI session. Unlike the Python
//! version nothing is delegated to `python3 -m nvcurve` subprocesses, so
//! there is no interpreter, PYTHONPATH or child environment to harden.

use nvcurve::atomicio::{ensure_dir, write_bytes, write_json};
use nvcurve::config::{Config, PERSISTENT_CONFIG_FILE};
use nvcurve::hal::limits;
use nvcurve::profiles::apply::run_autoload;
use nvcurve::profiles::native::{is_canonical_profile_name, ProfileData};
use nvcurve::{logging, ops, unlock};
use serde_json::{json, Map, Value};
use std::io::Read;
use std::path::{Path, PathBuf};

const PROFILES_DIR: &str = "/etc/nvcurve/profiles";
const RESULT_DIR: &str = "/run/nvcurve-gui";
const READ_RESULT: &str = "nvcurve_read.json";
const APPLY_RESULT: &str = "nvcurve_apply_result.json";
const RESET_RESULT: &str = "nvcurve_reset_result.json";

const MAX_PROFILE_BYTES: usize = 256 * 1024;
const MAX_STDIN_BYTES: usize = 1024 * 1024;
const MAX_CURVE_POINTS: i64 = 255; // == CT_POINTS

type Obj = Map<String, Value>;
type OpResult = Result<String, String>;

// ── helpers ─────────────────────────────────────────────────────────────────

fn config() -> Config {
    let mut cfg = Config::load(Path::new(PERSISTENT_CONFIG_FILE));
    // Writes always land in PROFILES_DIR; apply must read the same place.
    cfg.profile_dir = PROFILES_DIR.into();
    cfg
}

fn profile_file(name: &str) -> PathBuf { Path::new(PROFILES_DIR).join(format!("{name}.json")) }

fn name_param<'a>(p: &'a Obj, key: &str) -> Result<&'a str, String> {
    p.get(key).and_then(Value::as_str).filter(|n| is_canonical_profile_name(n))
        .ok_or_else(|| "Invalid profile name".to_string())
}

/// Result files for the unprivileged GUI: root-owned 0755 dir that must not
/// be a symlink; the file is replaced atomically (never opened through a
/// pre-planted link).
fn write_result(file: &str, v: &Value, request: &Obj) {
    // Correlate the atomic result with the caller, not filesystem wall-clock time.
    let mut result = v.clone();
    if let Some(id) = request.get("request_id").and_then(Value::as_str)
        .filter(|id| id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')) {
        result["request_id"] = json!(id);
    }
    let dir = Path::new(RESULT_DIR);
    if let Ok(md) = std::fs::symlink_metadata(dir) {
        if !md.is_dir() { log::warn!("{RESULT_DIR} is not a directory — result not written"); return; }
    }
    if ensure_dir(dir, 0o755).is_err() { return; }
    if let Err(e) = write_json(&dir.join(file), &result, 0o644) { log::warn!("result write failed: {e}"); }
}

fn refresh_result(file: &str, request: &Obj) {
    let Ok(gpu) = gpu_param(request) else { return };
    if let Ok(mut v) = ops::read_curve_retry(gpu, 2) { v["gpu_index"] = json!(gpu); write_result(file, &v, request); }
}

/// Target GPU: `gpu_index` (NVAPI index, as `nvcurve gpus` lists it); absent = GPU 0.
fn gpu_param(p: &Obj) -> Result<usize, String> {
    match p.get("gpu_index") {
        None => Ok(0),
        Some(v) => v.as_u64().filter(|&i| i < 64).map(|i| i as usize)
            .ok_or_else(|| "gpu_index must be an integer 0..63".to_string()),
    }
}

/// NVML index of the requested GPU (PCI-bus matched; fails closed when ambiguous).
fn nvml_param(p: &Obj) -> Result<u32, String> {
    let gpu = gpu_param(p)?;
    nvcurve::hal::gpu::init_nvapi().map_err(|e| e.to_string())?;
    nvcurve::hal::gpu::nvml_index(gpu)
}

fn is_int(v: &Value) -> Option<i64> { v.as_i64().filter(|_| v.is_i64() || v.is_u64()) }

/// Schema for profile_data (port of _validate_profile_data).
fn validate_profile_data(d: &Obj) -> Result<(), String> {
    const BOUNDS: &[(&str, i64, i64)] = &[
        // Plausibility only: power limit and memory offset are re-checked against the
        // driver's live range at apply time (safety::validate_limits).
        ("mem_offset_mhz", -10_000, 10_000), ("power_limit_w", 1, 1_000),
        ("mem_locked_min_mhz", 1, nvcurve::safety::MAX_MEM_CLOCK_MHZ), ("mem_locked_max_mhz", 1, nvcurve::safety::MAX_MEM_CLOCK_MHZ),
        ("gpu_clock_cap_mhz", 210, 4_000), ("gpu_clock_comp_mhz", 0, nvcurve::safety::MAX_CLOCK_COMP_MHZ),
        ("flatten_from", 0, MAX_CURVE_POINTS - 1), ("flatten_mhz", 1, 10_000),
    ];
    for (k, v) in d {
        if v.is_null() { continue; }
        match k.as_str() {
            "name" | "gpu_name" => if !v.as_str().is_some_and(|s| s.len() <= 256) {
                return Err(format!("field {k:?} must be a str of at most 256 bytes"));
            },
            "curve_deltas" => if !v.is_object() { return Err(format!("field {k:?} must be dict")); },
            _ => match BOUNDS.iter().find(|b| b.0 == k) {
                Some(&(_, lo, hi)) => {
                    let n = is_int(v).ok_or_else(|| format!("field {k:?} must be an integer"))?;
                    if !(lo..=hi).contains(&n) {
                        return Err(format!("field {k:?} value {n} outside plausible range ({lo}..{hi})"));
                    }
                }
                None => return Err(format!("unknown profile field: {k:?}")),
            },
        }
    }
    if let Some(n) = d.get("name").and_then(Value::as_str) {
        if !is_canonical_profile_name(n) { return Err("profile_data 'name' field has an invalid name".into()); }
    }
    if let Some(Value::Object(deltas)) = d.get("curve_deltas") {
        // The helper's own overclock cap, independent of the GUI: root-owned config, never
        // above the driver's +1000 MHz.
        let up = config().max_delta_khz.min(nvcurve::nvapi::MAX_DELTA_KHZ);
        if deltas.len() as i64 > MAX_CURVE_POINTS {
            return Err(format!("curve_deltas has too many entries (max {MAX_CURVE_POINTS})"));
        }
        for (pk, dv) in deltas {
            let digits = pk.strip_prefix('-').unwrap_or(pk);
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return Err(format!("curve_deltas key {pk:?} is not an integer string"));
            }
            match pk.parse::<i64>() {
                Ok(i) if (0..MAX_CURVE_POINTS).contains(&i) => {}
                _ => return Err(format!("curve_deltas point index {pk} out of range")),
            }
            let dl = is_int(dv).ok_or_else(|| format!("curve_deltas value for point {pk} must be an integer"))?;
            if !(nvcurve::nvapi::MIN_DELTA_KHZ..=up).contains(&dl) {
                return Err(format!("curve_deltas delta for point {pk} ({dl} kHz) is outside {}..{up} kHz \
                                    (overclock cap: max_delta_khz in {})", nvcurve::nvapi::MIN_DELTA_KHZ,
                                   nvcurve::config::PERSISTENT_CONFIG_FILE));
            }
        }
    }
    if let (Some(lo), Some(hi)) = (d.get("mem_locked_min_mhz").and_then(is_int), d.get("mem_locked_max_mhz").and_then(is_int)) {
        if lo > hi {
            return Err(format!("mem_locked_min_mhz ({lo}) is greater than mem_locked_max_mhz ({hi})"));
        }
    }
    Ok(())
}

// ── ops ─────────────────────────────────────────────────────────────────────

fn op_read_gpu_curve(p: &Obj) -> OpResult {
    let gpu = gpu_param(p)?;
    let mut v = ops::read_curve_retry(gpu, 2).map_err(|e| format!("Failed to read V/F curve: {e}"))?;
    v["gpu_index"] = json!(gpu);
    write_result(READ_RESULT, &v, p);
    Ok("Curve read successfully.".into())
}

// Optional preflight for the GUI's edited curve. Legacy named profiles keep their
// existing hardware validation path. This is layout/name identity, not a UUID.
fn check_expected_curve(p: &Obj, observed: &Value) -> Result<(), String> {
    let (Some(name), Some(points)) = (p.get("expected_gpu").and_then(Value::as_str), p.get("expected_points").and_then(Value::as_array)) else {
        return Err("Incomplete curve identity".into());
    };
    if name.is_empty() || points.is_empty() || points.len() > MAX_CURVE_POINTS as usize || observed["gpu"].as_str() != Some(name) {
        return Err("GPU or curve identity changed; read the curve again".into());
    }
    let rows = observed["vf_curve"].as_array().ok_or("Missing live curve")?;
    let live: Vec<Value> = rows.iter().filter(|r| r["domain"] == "gpu")
        .map(|r| json!([r["index"], r["volt_uV"]])).collect();
    if &live != points { return Err("GPU voltage layout changed; read the curve again".into()); }
    Ok(())
}

/// What the last apply on each GPU set besides the curve (`ops::trial_extras`), noted when it was
/// applied: a trial's revert undoes that, whatever the profile file says by then.
fn trial_file(gpu: usize) -> PathBuf { Path::new(RESULT_DIR).join(format!("nvcurve_trial_extras_{gpu}.json")) }

fn note_trial_extras(gpu: usize, profile: Option<&ProfileData>) {
    let (mem_lock, power) = ops::trial_extras(profile);
    let file = trial_file(gpu);
    let written = ensure_dir(Path::new(RESULT_DIR), 0o755)
        .and_then(|()| write_json(&file, &json!({"mem_lock": mem_lock, "power": power}), 0o644));
    // The note of an earlier apply must not stand in for this one.
    if written.is_err() { let _ = std::fs::remove_file(&file); }
}

/// Missing or unreadable: (true, true), everything goes back (the revert must not fail on it).
fn read_trial_extras(gpu: usize) -> (bool, bool) {
    nvcurve::atomicio::read_regular(&trial_file(gpu), 4096).ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| Some((v["mem_lock"].as_bool()?, v["power"].as_bool()?)))
        .unwrap_or((true, true))
}

fn op_apply_gpu_offsets(p: &Obj) -> OpResult {
    let name = name_param(p, "profile_name")?;
    let data = p.get("profile_data").and_then(Value::as_object).ok_or("profile_data must be an object")?;
    let text = serde_json::to_string_pretty(data).map_err(|e| e.to_string())?;
    if text.len() > MAX_PROFILE_BYTES { return Err("profile_data too large".into()); }
    validate_profile_data(data).map_err(|e| format!("Invalid profile_data: {e}"))?;
    if let Some(embedded) = data.get("name").and_then(Value::as_str) {
        if embedded != name {
            return Err(format!("profile_data 'name' ({embedded:?}) does not match profile_name ({name:?})"));
        }
    }
    let expected_gpu = p.get("expected_gpu").and_then(Value::as_str).ok_or("Missing expected GPU")?;
    let expected_points = p.get("expected_points").ok_or("Missing expected points")?;
    let expected_device = p.get("expected_device").filter(|v| v.is_object()).ok_or("Missing verified GPU identity; update GUI and read curve again")?;
    let gpu = gpu_param(p)?;
    let observed = ops::read_curve_retry(gpu, 2)?;
    check_expected_curve(p, &observed)?;
    if &observed["device_identity"] != expected_device { return Err("GPU device identity changed; read curve again".into()); }
    let profile = ProfileData::from_value(Value::Object(data.clone()), name)?;
    let mut out = nvcurve::profiles::apply::apply_profile_checked(gpu,&profile,&config(),Some((expected_gpu,expected_points,expected_device)))?;
    if !out.errors.is_empty() { return Err(out.errors.join("; ")); }
    note_trial_extras(gpu, Some(&profile));
    // Stored only now: a refused or rolled back draft must not replace the last one that was applied.
    if let Err(e) = ensure_dir(Path::new(PROFILES_DIR), 0o755).and_then(|()| write_bytes(&profile_file(name), text.as_bytes(), 0o644)) {
        out.warnings.push(format!("the applied curve could not be stored as {name}: {e}"));
    }
    let mut msg = format!("Profile '{name}' applied and verified.");
    for warning in out.warnings { msg.push('\n'); msg.push_str(&warning); }
    if let Ok(mut v) = ops::read_curve_retry(gpu, 2) {
        v["gpu_index"] = json!(gpu);
        // Receipt belongs to the actual checked apply, not the earlier Validate button.
        v["apply_plan"] = json!({"schema":1,"device_identity":expected_device,
            "points":out.point_plan,"scope":"gpu_point_plan_only"});
        write_result(APPLY_RESULT, &v, p);
    }
    Ok(msg)
}

fn op_apply_named_profile(p: &Obj) -> OpResult {
    let name = name_param(p, "name")?;
    if !profile_file(name).is_file() { return Err(format!("Profile not found: {name}")); }
    let gpu = gpu_param(p)?;
    let msg = ops::apply_profile_verified(gpu, name, &config(), 3).map_err(|e| format!("Apply failed: {e}"))?;
    note_trial_extras(gpu, nvcurve::profiles::native::load_profile(&profile_file(name)).ok().as_ref());
    refresh_result(APPLY_RESULT, p);
    Ok(msg)
}

thread_local! {
    /// Per-component reset outcome, merged into the reply by `run` (the GUI clears only the settings
    /// whose release was verified).
    static COMPONENTS: std::cell::RefCell<Option<Value>> = const { std::cell::RefCell::new(None) };
}

fn report_result(r: ops::ResetReport) -> OpResult {
    COMPONENTS.with(|c| *c.borrow_mut() = Some(Value::Object(r.components.clone())));
    let mut msg = r.done.join("; ");
    if !r.ok() { return Err(format!("{}{}{}", msg, if msg.is_empty() { "" } else { "\n" }, r.errs.join("; "))); }
    if msg.is_empty() { msg = "Already at stock.".into(); }
    Ok(msg)
}

fn op_reset_gpu_curve(p: &Obj) -> OpResult {
    // The GUI's trial timer ends a trial with origin "trial": that one also undoes the VRAM offset,
    // VRAM lock and power limit the trial's profile set (noted at its apply), not only the curve and core cap.
    let gpu = gpu_param(p)?;
    let result = if p.get("origin").and_then(Value::as_str) == Some("trial") {
        report_result(ops::reset_trial_verified(gpu, read_trial_extras(gpu)))
    } else {
        ops::reset_gpu_curve_verified(gpu)
    };
    refresh_result(RESET_RESULT, p);
    result
}

fn op_set_vram_memlock(p: &Obj) -> OpResult {
    let (Some(lo), Some(hi)) = (p.get("min_mhz").and_then(is_int), p.get("max_mhz").and_then(is_int)) else {
        return Err("min_mhz/max_mhz must be integers".into());
    };
    let idx = nvml_param(p)?;
    if lo <= 0 || hi <= 0 || lo > hi || hi > nvcurve::safety::mem_clock_ceiling(idx) {
        return Err("Invalid min_mhz/max_mhz range".into());
    }
    limits::set_mem_locked_clocks(lo as u32, hi as u32, idx)?;
    Ok(match limits::get_current_mem_clock(idx) {
        Some(actual) if actual as i64 != hi => format!(
            "Requested lock: {lo}–{hi} MHz — driver resolved to {actual} MHz (nearest supported stock clock)."),
        _ => format!("Memory clock locked to {lo}–{hi} MHz."),
    })
}

/// Core clock cap. min defaults to the lowest clock (0 lets the driver pick),
/// so the GPU still idles down; only the top is held.
fn op_set_gpu_clocklock(p: &Obj) -> OpResult {
    let Some(hi) = p.get("max_mhz").and_then(is_int) else { return Err("max_mhz must be an integer".into()) };
    let lo = p.get("min_mhz").and_then(is_int).unwrap_or(0);
    if !(210..=4000).contains(&hi) || lo < 0 || lo > hi {
        return Err("max_mhz must be 210–4000 and min_mhz 0–max_mhz".into());
    }
    limits::set_gpu_locked_clocks(lo as u32, hi as u32, nvml_param(p)?)?;
    Ok(format!("GPU core clock capped at {hi} MHz (until unlocked, reboot or driver reload)."))
}

fn op_reset_gpu_clocklock(p: &Obj) -> OpResult {
    limits::reset_gpu_locked_clocks(nvml_param(p)?)?;
    Ok("GPU core clock unlocked (back to the V/F curve's own maximum).".into())
}

fn op_reset_all(p: &Obj) -> OpResult {
    let report = ops::reset_everything(gpu_param(p)?);
    refresh_result(RESET_RESULT, p);
    report_result(report)
}

fn op_nvreg_set(p: &Obj) -> OpResult {
    let changes = p.get("changes").and_then(Value::as_object).ok_or("changes must be an object")?;
    let n = nvcurve::nvreg::set_changes(changes)?;
    Ok(json!({"written": n, "changed": changes.len(), "file": nvcurve::nvreg::MANAGED_FILE}).to_string())
}

fn op_set_powermizer(p: &Obj) -> OpResult {
    let mode = p.get("mode").and_then(Value::as_str).ok_or("mode must be a string")?;
    if limits::power_mizer_mode_id(mode).is_none() { return Err(format!("unknown PowerMizer mode {mode:?}")); }
    limits::set_power_mizer(nvml_param(p)?, mode)?;
    Ok(format!("PowerMizer set to {mode}."))
}

/// Sensors that may need root on some drivers (register reads) — the GUI
/// reads them in-process first and only falls back to this.
fn op_read_sensors(p: &Obj) -> OpResult {
    Ok(ops::sensors_json(gpu_param(p)?).to_string())
}

fn op_reset_vram_memlock(p: &Obj) -> OpResult {
    limits::reset_mem_locked_clocks(nvml_param(p)?)?;
    Ok("Memory clock unlocked (returned to driver/P-state control).".into())
}

fn op_write_nvcurve_profile(p: &Obj) -> OpResult {
    let name = name_param(p, "name")?;
    let content = p.get("content").and_then(Value::as_str).ok_or("content must be a string")?;
    if content.len() > MAX_PROFILE_BYTES { return Err("content too large".into()); }
    let parsed: Value = serde_json::from_str(content).map_err(|e| format!("content is not valid JSON: {e}"))?;
    // Stricter than the Python helper (which only checked "is JSON"): the file
    // is later read and applied by root, so it gets the same schema check as
    // apply_gpu_offsets.
    let obj = parsed.as_object().ok_or("content must be a JSON object")?;
    validate_profile_data(obj).map_err(|e| format!("Invalid profile content: {e}"))?;
    ensure_dir(Path::new(PROFILES_DIR), 0o755).map_err(|e| format!("Could not prepare {PROFILES_DIR}: {e}"))?;
    let target = profile_file(name);
    if p.get("replace_existing").and_then(Value::as_bool) == Some(false) && target.exists() {
        return Err(format!("Profile already exists: {name}"));
    }
    write_json(&target, &parsed, 0o644).map_err(|e| format!("Could not write profile: {e}"))?;
    Ok(format!("Profile written: {}", target.display()))
}

fn op_delete_nvcurve_profile(p: &Obj) -> OpResult {
    let name = name_param(p, "name")?;
    let target = profile_file(name);
    if !target.is_file() { return Err(format!("Profile not found: {name}")); }
    std::fs::remove_file(&target).map_err(|e| format!("Could not delete profile: {e}"))?;
    let mut msg = format!("Profile '{name}' deleted.");
    match ops::clear_default_references(name) {
        Ok(true) => msg.push_str(" (it was the default profile — default cleared too.)"),
        Ok(false) => {}
        Err(e) => msg.push_str(&format!("\n⚠️ The default-profile setting could not be checked: {e}. If this was the default, the boot autoload will fail.")),
    }
    Ok(msg)
}

fn op_set_default_gpu_profile(p: &Obj) -> OpResult {
    let clear = p.get("clear").and_then(Value::as_bool).unwrap_or(false);
    let name = if clear { None } else {
        let n = name_param(p, "name")?;
        if !profile_file(n).is_file() { return Err(format!("Profile not found: {n}")); }
        Some(n)
    };
    let gpu = gpu_param(p)?;
    ops::set_default_profile(gpu, name)?;
    Ok(match name {
        None => format!("Auto-load profile cleared for GPU {gpu}."),
        Some(n) => format!("Auto-load profile set to '{n}' for GPU {gpu}."),
    })
}

fn op_run_gpu_autoload(_: &Obj) -> OpResult {
    let code = run_autoload(&config());
    let text = logging::take_captured().join("\n");
    if code != 0 {
        return Err(if text.is_empty() { format!("autoload failed (code {code})") } else { text });
    }
    Ok(if text.is_empty() { "No default GPU profile configured.".into() } else { text })
}

fn dispatch(op: &str) -> Option<fn(&Obj) -> OpResult> {
    Some(match op {
        "read_gpu_curve" => op_read_gpu_curve,
        "apply_gpu_offsets" => op_apply_gpu_offsets,
        "apply_named_profile" => op_apply_named_profile,
        "reset_gpu_curve" => op_reset_gpu_curve,
        "reset_all" => op_reset_all,
        "set_powermizer" => op_set_powermizer,
        "read_sensors" => op_read_sensors,
        "nvreg_set" => op_nvreg_set,
        "set_vram_memlock" => op_set_vram_memlock,
        "reset_vram_memlock" => op_reset_vram_memlock,
        "set_gpu_clocklock" => op_set_gpu_clocklock,
        "reset_gpu_clocklock" => op_reset_gpu_clocklock,
        "write_nvcurve_profile" => op_write_nvcurve_profile,
        "delete_nvcurve_profile" => op_delete_nvcurve_profile,
        "set_default_gpu_profile" => op_set_default_gpu_profile,
        "run_gpu_autoload" => op_run_gpu_autoload,
        _ => return None,
    })
}

/// Ops that put a new value on the GPU or change what loads at boot: only from the window that was unlocked
/// with the PIN (nvcurve::unlock). Reads, resets, stored profiles by name and autoload are not.
const NEW_VALUE_OPS: &[&str] = &["apply_gpu_offsets", "set_powermizer", "set_vram_memlock", "set_gpu_clocklock",
                                 "write_nvcurve_profile", "set_default_gpu_profile", "delete_nvcurve_profile", "nvreg_set"];

fn run() -> Value {
    if unsafe { libc::geteuid() } != 0 {
        return json!({"ok": false, "error": "root_helper must run as root"});
    }
    // pkexec passes the caller's umask through; pin it once for every op.
    // No core dumps either a crash must not leave
    // root memory (NvAPI session state) in a file other tools might pick up.
    unsafe {
        libc::umask(0o022);
        let zero = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        libc::setrlimit(libc::RLIMIT_CORE, &zero);
        // Hard run-time bound: the GUI cannot kill a root helper.
        libc::alarm(180);
    }
    logging::init(log::Level::Info, true);

    let mut raw = Vec::new();
    if let Err(e) = std::io::stdin().lock().take(MAX_STDIN_BYTES as u64 + 1).read_to_end(&mut raw) {
        return json!({"ok": false, "error": format!("failed to read stdin: {e}")});
    }
    if raw.len() > MAX_STDIN_BYTES { return json!({"ok": false, "error": "stdin payload too large"}); }
    let text = match String::from_utf8(raw) {
        Ok(t) => t,
        Err(e) => return json!({"ok": false, "error": format!("stdin is not valid UTF-8: {e}")}),
    };
    let payload: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => return json!({"ok": false, "error": format!("Invalid JSON on stdin: {e}")}),
    };
    let Some(obj) = payload.as_object() else {
        return json!({"ok": false, "error": "Payload must be a JSON object"});
    };
    let op = obj.get("op").and_then(Value::as_str).unwrap_or("");
    // The unlock PIN (unlock.rs). Setting one is nvcurve-pin-helper's: always the administrator password.
    match op {
        "pin_status" => return unlock::status(),
        "unlock" => return unlock::unlock(obj.get("pin").and_then(Value::as_str).unwrap_or("")),
        "lock" => return unlock::lock(),
        _ => {}
    }
    let Some(handler) = dispatch(op) else {
        return json!({"ok": false, "error": format!("Unknown or disallowed op: {}", obj.get("op").cloned().unwrap_or(Value::Null))});
    };
    let new_value = NEW_VALUE_OPS.contains(&op);
    if new_value {
        if let Err(r) = unlock::require() { return r; }
    }
    // Raw sensor register reads take the same GPU write lock as the writes.
    let _lock = match ops::gpu_write_lock() {
        Ok(f) => f,
        Err(e) => return json!({"ok": false, "error": e}),
    };
    // Recheck the live window grant after waiting for the GPU.
    if new_value {
        if let Err(r) = unlock::require() { return r; }
    }
    COMPONENTS.with(|c| *c.borrow_mut() = None);
    let result = handler(obj);
    let components = COMPONENTS.with(|c| c.borrow_mut().take());
    let mut reply = match result {
        // Driver options answer with a JSON object that the dialog reads at top level.
        Ok(m) if op == "nvreg_set" => {
            let mut v: Value = serde_json::from_str(&m).unwrap_or_else(|_| json!({}));
            if let Some(o) = v.as_object_mut() { o.insert("ok".into(), json!(true)); }
            v
        }
        Ok(m) => {
            // Curve journal: which curve is in effect from now on. Resets write their own line.
            let gpu = gpu_param(obj).unwrap_or(0);
            match op {
                "apply_gpu_offsets" => nvcurve::ocjournal::record_values(gpu, "custom", obj.get("profile_data").map(nvcurve::ocjournal::values).as_ref()),
                "apply_named_profile" => if let Ok(name) = name_param(obj, "name") {
                    nvcurve::ocjournal::record_profile(gpu, name, &profile_file(name));
                },
                _ => {}
            }
            json!({"ok": true, "message": m})
        }
        Err(e) => json!({"ok": false, "error": e}),
    };
    if let Some(c) = components { reply["components"] = c; }
    reply
}

fn main() {
    let mut v = run();
    if let Some(o) = v.as_object_mut() { o.insert("helper_version".into(), json!(env!("CARGO_PKG_VERSION"))); }
    println!("{v}");
    std::process::exit(if v["ok"] == true { 0 } else { 1 });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn o(v: Value) -> Obj { v.as_object().unwrap().clone() }
    #[test]
    fn edited_curve_identity() {
        let observed = json!({"gpu":"A", "vf_curve":[{"domain":"gpu","index":3,"volt_uV":600000}]});
        assert!(check_expected_curve(&o(json!({"expected_gpu":"A","expected_points":[[3,600000]]})), &observed).is_ok());
        assert!(check_expected_curve(&o(json!({"expected_gpu":"B","expected_points":[[3,600000]]})), &observed).is_err());
        assert!(check_expected_curve(&o(json!({"expected_gpu":"A","expected_points":[[4,600000]]})), &observed).is_err());
    }
    #[test]
    fn gpu_index_param() {
        assert_eq!(gpu_param(&o(json!({}))), Ok(0));
        assert_eq!(gpu_param(&o(json!({"gpu_index": 1}))), Ok(1));
        for bad in [json!(-1), json!(64), json!(1.5), json!("1"), json!(null)] {
            assert!(gpu_param(&o(json!({"gpu_index": bad}))).is_err());
        }
    }
    #[test]
    fn schema() {
        assert!(validate_profile_data(&o(json!({"name":"A (b)","curve_deltas":{"0":-15000,"126":0},
            "mem_offset_mhz":500,"power_limit_w":175,"gpu_name":"RTX","mem_locked_min_mhz":null}))).is_ok());
        for bad in [
            json!({"evil": 1}),
            json!({"power_limit_w": true}),
            json!({"power_limit_w": 99999}),
            json!({"mem_offset_mhz": 1.5}),
            json!({"curve_deltas": {"x": 1}}),
            json!({"curve_deltas": {"600": 1}}),
            json!({"curve_deltas": {"-1": 1}}),
            json!({"curve_deltas": {"1": 3000000}}),
            json!({"curve_deltas": {"1": false}}),
            json!({"mem_locked_min_mhz": 9000, "mem_locked_max_mhz": 8000}),
            json!({"name": "../x"}),
        ] {
            assert!(validate_profile_data(&o(bad.clone())).is_err(), "{bad}");
        }
    }
}
