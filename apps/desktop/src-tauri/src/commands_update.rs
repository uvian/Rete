//! V1.1-A Thin Tauri IPC commands for LAN P2P signed auto-update and safe installer handoff.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::Ordering;

use lm_core::UpdateStatusSnapshot;
use tauri::{AppHandle, State};
use tracing::{error, info, warn};

use crate::state::DesktopAppState;

fn humanize_update_error(err: impl std::fmt::Display) -> String {
    let raw = err.to_string();
    let lower = raw.to_ascii_lowercase();
    if lower.contains("untrusted")
        || lower.contains("signature")
        || lower.contains("integrity")
        || lower.contains("mismatch")
    {
        return "安装包或更新清单未通过安全校验，已拦截".to_string();
    }
    if lower.contains("semver") || lower.contains("version") {
        return "更新清单中的版本号格式无效".to_string();
    }
    crate::errors::humanize_error_msg(raw)
}

#[tauri::command]
pub fn get_update_status(state: State<'_, DesktopAppState>) -> UpdateStatusSnapshot {
    state.core.update_status()
}

#[tauri::command]
pub async fn check_lan_updates(
    state: State<'_, DesktopAppState>,
) -> Result<UpdateStatusSnapshot, String> {
    state
        .core
        .check_lan_updates()
        .await
        .map_err(humanize_update_error)
}

#[tauri::command]
pub async fn import_signed_release(
    state: State<'_, DesktopAppState>,
    package_path: String,
    manifest_path: String,
) -> Result<UpdateStatusSnapshot, String> {
    let pkg = PathBuf::from(package_path.trim());
    let manifest = PathBuf::from(manifest_path.trim());

    #[cfg(target_os = "windows")]
    {
        let ext = pkg
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext != "exe" && ext != "msi" {
            return Err("请选择有效的 Windows 安装包文件（.exe 或 .msi）".to_string());
        }
    }

    state
        .core
        .import_signed_release(pkg, manifest)
        .await
        .map_err(humanize_update_error)?;
    Ok(state.core.update_status())
}

#[tauri::command]
pub async fn clear_shared_release(
    state: State<'_, DesktopAppState>,
) -> Result<UpdateStatusSnapshot, String> {
    state
        .core
        .clear_shared_release()
        .await
        .map_err(humanize_update_error)?;
    Ok(state.core.update_status())
}

#[tauri::command]
pub async fn download_available_update(
    state: State<'_, DesktopAppState>,
) -> Result<UpdateStatusSnapshot, String> {
    state
        .core
        .download_available_update()
        .await
        .map_err(humanize_update_error)?;
    Ok(state.core.update_status())
}

#[tauri::command]
pub fn cancel_update_download(state: State<'_, DesktopAppState>) -> UpdateStatusSnapshot {
    state.core.cancel_update_download();
    state.core.update_status()
}

/// Performs final dual verification on the downloaded installer, flushes SQLite WAL via
/// `PRAGMA wal_checkpoint(TRUNCATE)` and stops `lm-core` cleanly, launches the verified installer,
/// and exits the current desktop process.
#[tauri::command]
pub async fn apply_verified_update(
    app: AppHandle,
    state: State<'_, DesktopAppState>,
) -> Result<(), String> {
    let (manifest, package_path) = state
        .core
        .verify_ready_update_package()
        .await
        .map_err(humanize_update_error)?;

    if !package_path.is_file() {
        return Err("已下载的安装包文件不存在，请重新获取更新".to_string());
    }

    #[cfg(target_os = "windows")]
    {
        let ext = package_path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext != "exe" && ext != "msi" {
            return Err("不支持的安装包类型，已取消启动安装".to_string());
        }
    }

    info!(
        version = %manifest.version,
        path = %package_path.display(),
        "applying verified LAN update: flushing database and stopping core before launching installer"
    );

    if state
        .exiting
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Err("正在准备重启并安装更新，请稍候".to_string());
    }

    // 1. Release native host resources (pins, web-share, OCR, hotkeys) and prepare lm-core
    //    for exit (stops sockets + PRAGMA wal_checkpoint(TRUNCATE) so ldb files are never locked).
    state.shutdown_host_resources();
    if let Err(err) = state.core.prepare_for_exit().await {
        state.exiting.store(false, Ordering::Release);
        warn!(%err, "failed cleanly checkpointing database before update install");
        return Err("保存本地数据失败，请稍后重试重启更新".to_string());
    }

    // 2. Launch verified installer as a detached child process so it survives our exit.
    if let Err(err_msg) = launch_installer_detached(&package_path) {
        error!(path = %package_path.display(), "failed launching detached update installer after core shutdown");
        return Err(err_msg);
    }

    // 3. Permit clean application exit and terminate current process.
    state.allow_exit.store(true, Ordering::Release);
    app.exit(0);
    Ok(())
}

fn launch_installer_detached(package_path: &std::path::Path) -> Result<(), String> {
    use std::process::Stdio;

    let display_path =
        crate::commands::normalize_windows_shell_path_str(&package_path.to_string_lossy());
    let clean_path = std::path::PathBuf::from(&display_path);

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

        let ext = clean_path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        let mut cmd = if ext == "msi" {
            let mut c = Command::new("msiexec");
            c.arg("/i").arg(&clean_path);
            c
        } else {
            Command::new(&clean_path)
        };

        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NEW_PROCESS_GROUP)
            .spawn()
            .map_err(|err| {
                warn!(%err, path = %clean_path.display(), "spawn installer failed");
                "本地数据已安全保存，但未能拉起安装程序（可能被安全软件拦截），请重启 Limes 或手动运行已下载的安装包".to_string()
            })?;
        Ok(())
    }

    #[cfg(not(target_os = "windows"))]
    {
        Command::new(&clean_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|err| {
                warn!(%err, path = %clean_path.display(), "spawn installer failed");
                "本地数据已安全保存，但未能拉起安装程序，请手动运行已下载的安装包".to_string()
            })?;
        Ok(())
    }
}
