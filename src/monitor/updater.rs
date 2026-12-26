use crate::helpers::auth::MonitorCaller;
use crate::mcp::registry::AppContext;
use crate::monitor::updater_verify::{
    extract_binary_safe, is_allowed_release_url, is_newer_semver, is_valid_repo_slug,
    parse_sha256sums, verify_ed25519_signature, verify_sha256_bytes,
};
use crate::policy::Policy;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_ARCHIVE_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    size: u64,
    browser_download_url: String,
}

#[derive(Debug, Serialize)]
pub struct UpdateCheckInfo {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub update_enabled: bool,
    pub signature_required: bool,
    pub has_signature_asset: bool,
    pub has_rollback: bool,
    pub target: String,
    pub asset_name: Option<String>,
    pub asset_size: u64,
    pub release_url: String,
    pub release_notes: String,
}

#[derive(Debug, Serialize)]
pub struct UpdateApplyResult {
    pub updated_to: String,
    pub verified_signature: bool,
    pub verified_sha256: bool,
    pub backup_path: String,
    pub message: String,
}

pub fn current_target() -> (&'static str, &'static str, bool) {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    { ("x86_64-unknown-linux-gnu", "noctis-mcp-gw", false) }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    { ("aarch64-apple-darwin", "noctis-mcp-gw", false) }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    { ("x86_64-pc-windows-msvc", "noctis-mcp-gw.exe", true) }
    #[cfg(not(any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "windows", target_arch = "x86_64")
    )))]
    { ("unsupported", "noctis-mcp-gw", false) }
}

pub fn rollback_path(exe: &Path) -> PathBuf {
    let mut s = exe.as_os_str().to_os_string();
    s.push(".prev");
    PathBuf::from(s)
}

pub async fn check_update(policy: &Policy) -> Result<UpdateCheckInfo, String> {
    let rel = fetch_latest_release(&policy.update_repo).await?;
    let (target, _, is_zip) = current_target();
    let ext = if is_zip { "zip" } else { "tar.gz" };
    let want = format!("noctis-mcp-gw-{}-{target}.{ext}", rel.tag_name);
    let asset = rel.assets.iter().find(|a| a.name == want);
    let has_sig = rel.assets.iter().any(|a| a.name == "SHA256SUMS.sig");
    let has_rb = std::env::current_exe().map(|e| rollback_path(&e).exists()).unwrap_or(false);
    let cur = env!("CARGO_PKG_VERSION").to_string();

    Ok(UpdateCheckInfo {
        update_available: is_newer_semver(&cur, &rel.tag_name),
        current_version: cur,
        latest_version: rel.tag_name,
        update_enabled: policy.update_enabled,
        signature_required: policy.update_public_key_hex.is_some(),
        has_signature_asset: has_sig,
        has_rollback: has_rb,
        target: target.into(),
        asset_name: asset.map(|a| a.name.clone()),
        asset_size: asset.map(|a| a.size).unwrap_or(0),
        release_url: rel.html_url,
        release_notes: rel.body.chars().take(4000).collect(),
    })
}

pub async fn apply_update(
    ctx: &AppContext,
    caller: &MonitorCaller,
) -> Result<UpdateApplyResult, String> {
    caller.require_admin("self_update")?;
    if !ctx.policy.update_enabled {
        return Err("self-update dinonaktifkan di policy.json (set update_enabled: true)".into());
    }
    let pub_hex = ctx.policy.update_public_key_hex.as_deref().ok_or_else(|| {
        "self-update ditolak (fail-closed): update_public_key_hex wajib diisi di policy.json saat update_enabled=true".to_string()
    })?;
    let rel = fetch_latest_release(&ctx.policy.update_repo).await?;
    let (target, bin_name, is_zip) = current_target();
    if target == "unsupported" {
        return Err("arsitektur OS ini belum memiliki binary rilis resmi".into());
    }
    let ext = if is_zip { "zip" } else { "tar.gz" };
    let want = format!("noctis-mcp-gw-{}-{target}.{ext}", rel.tag_name);
    let asset = rel.assets.iter().find(|a| a.name == want)
        .ok_or_else(|| format!("aset '{want}' tidak ditemukan di rilis {}", rel.tag_name))?;
    let sums_asset = rel.assets.iter().find(|a| a.name == "SHA256SUMS")
        .ok_or_else(|| "SHA256SUMS tidak ditemukan di rilis; update dibatalkan".to_string())?;

    let client = build_http_client()?;
    let sums_bytes = download_bytes(&client, &sums_asset.browser_download_url, 256 * 1024).await?;
    let sig_asset = rel.assets.iter().find(|a| a.name == "SHA256SUMS.sig")
        .ok_or_else(|| "SHA256SUMS.sig wajib ada untuk verifikasi tanda tangan Ed25519".to_string())?;
    let sig_bytes = download_bytes(&client, &sig_asset.browser_download_url, 4096).await?;
    verify_ed25519_signature(pub_hex, &sums_bytes, &sig_bytes)?;
    let verified_sig = true;

    let sums_text = String::from_utf8(sums_bytes).map_err(|_| "SHA256SUMS bukan UTF-8".to_string())?;
    let expected_sha = parse_sha256sums(&sums_text, &asset.name)?;
    let archive_bytes = download_bytes(&client, &asset.browser_download_url, MAX_ARCHIVE_BYTES).await?;
    verify_sha256_bytes(&archive_bytes, &expected_sha)?;

    let exe = std::env::current_exe().map_err(|e| format!("gagal baca path binary aktif: {e}"))?;
    let stage_dir = make_stage_dir(&exe)?;
    let staged_bin = stage_dir.join(bin_name);
    extract_binary_safe(&archive_bytes, is_zip, bin_name, &staged_bin)?;
    set_executable(&staged_bin);

    let smoke = Command::new(&staged_bin).arg("--help").output()
        .map_err(|e| format!("smoke test binary baru gagal dijalankan: {e}"))?;
    if !smoke.status.success() {
        let _ = std::fs::remove_dir_all(&stage_dir);
        return Err("smoke test binary baru (--help) mengembalikan exit code gagal".into());
    }
    let backup = rollback_path(&exe);
    let _ = std::fs::copy(&exe, &backup);
    swap_binary(&staged_bin, &exe)?;
    let _ = std::fs::remove_dir_all(&stage_dir);
    ctx.audit.record_ctx("self_update", Some(&caller.agent_id), None, &json!({ "to": rel.tag_name, "verified_sig": verified_sig }), true, 0, "binary berhasil diperbarui melalui dashboard");
    Ok(UpdateApplyResult {
        updated_to: rel.tag_name,
        verified_signature: verified_sig,
        verified_sha256: true,
        backup_path: backup.display().to_string(),
        message: "Binary baru terpasang & lolos smoke test. Restart daemon untuk memakai versi baru.".into(),
    })
}

pub fn rollback_update(ctx: &AppContext, caller: &MonitorCaller) -> Result<String, String> {
    caller.require_admin("self_update_rollback")?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let backup = rollback_path(&exe);
    if !backup.exists() {
        return Err("backup rollback (.prev) tidak ditemukan".into());
    }
    swap_binary(&backup, &exe)?;
    ctx.audit.record_ctx("self_update_rollback", Some(&caller.agent_id), None, &json!({ "restored_from": backup.display().to_string() }), true, 0, "rollback binary selesai");
    Ok("Rollback berhasil; restart daemon untuk mengaktifkan versi sebelumnya.".into())
}

async fn fetch_latest_release(repo: &str) -> Result<GhRelease, String> {
    if !is_valid_repo_slug(repo) { return Err(format!("update_repo '{repo}' tidak valid")); }
    let url = format!("https://api.github.com/repos/{}/releases/latest", repo.trim());
    let resp = build_http_client()?.get(&url).send().await.map_err(|e| format!("gagal cek GitHub Releases: {e}"))?;
    if !resp.status().is_success() { return Err(format!("GitHub API mengembalikan status {}", resp.status())); }
    resp.json::<GhRelease>().await.map_err(|e| format!("parse JSON rilis gagal: {e}"))
}

fn build_http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(format!("noctis-mcp-gw/{}", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| format!("gagal inisialisasi HTTP client: {e}"))
}

async fn download_bytes(client: &reqwest::Client, url: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    if !is_allowed_release_url(url) { return Err(format!("URL unduhan ditolak (bukan domain GitHub Releases): {url}")); }
    let resp = client.get(url).send().await.map_err(|e| format!("gagal unduh {url}: {e}"))?;
    if !is_allowed_release_url(resp.url().as_str()) { return Err("redirect mengarah ke domain tidak diizinkan".into()); }
    if !resp.status().is_success() { return Err(format!("unduhan gagal dengan HTTP {}", resp.status())); }
    let bytes = resp.bytes().await.map_err(|e| format!("gagal baca body unduhan: {e}"))?;
    if bytes.len() > max_bytes { return Err(format!("ukuran unduhan ({}B) melebihi batas {}B", bytes.len(), max_bytes)); }
    Ok(bytes.to_vec())
}

fn make_stage_dir(exe: &Path) -> Result<PathBuf, String> {
    let parent = exe.parent().unwrap_or_else(|| Path::new("."));
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let dir = parent.join(format!(".noctis-update-{stamp}"));
    std::fs::create_dir_all(&dir).map_err(|e| format!("gagal buat staging dir: {e}"))?;
    #[cfg(unix)]
    { use std::os::unix::fs::PermissionsExt; let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)); }
    Ok(dir)
}

#[cfg(unix)]
fn set_executable(path: &Path) { use std::os::unix::fs::PermissionsExt; let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)); }
#[cfg(not(unix))]
fn set_executable(_path: &Path) {}

fn swap_binary(new_bin: &Path, target: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        let mut old = target.as_os_str().to_os_string();
        old.push(".old");
        let _ = std::fs::remove_file(&old);
        std::fs::rename(target, &old).map_err(|e| format!("gagal geser binary lama: {e}"))?;
    }
    std::fs::rename(new_bin, target).map_err(|e| format!("gagal pasang binary baru: {e}"))
}
