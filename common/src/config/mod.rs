pub const PUB_STUN: [&'static str; 4] = [
    "stun.miwifi.com",
    "stun.chat.bilibili.com",
    "stun.hitv.com",
    "stun.cdnbye.com",
];
#[cfg(feature = "file_config")]
mod file_config;

use crate::identifier;
#[cfg(feature = "file_config")]
pub use file_config::read_config;

#[cfg(not(feature = "file_config"))]
pub fn read_config(_file_path: &str) -> anyhow::Result<(vnt::core::Config, Vec<String>, bool)> {
    unimplemented!()
}

/// gaohuan 加固版：保证永不返回空字符串。
/// 链路：硬件标识（dmidecode / machine-id / wmic / 注册表）→ 持久化文件 → 现场生成。
/// 持久化文件位置：VNT_DEVICE_ID_FILE 环境变量 → exe 同目录 env/ → 当前目录。
pub fn get_device_id() -> String {
    // 1) hardware identifier
    if let Some(id) = identifier::get_unique_identifier() {
        let id = id.trim().to_string();
        if !id.is_empty() {
            return id;
        }
    }

    // 2) persisted file, first candidate that works wins
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(p) = std::env::var("VNT_DEVICE_ID_FILE") {
        if !p.trim().is_empty() {
            candidates.push(std::path::PathBuf::from(p.trim()));
        }
    }
    if let Ok(home) = crate::cli::app_home() {
        candidates.push(home.join("device-id"));
    }
    candidates.push(std::path::PathBuf::from("device-id"));
    for path in candidates {
        if let Ok(id) = std::fs::read_to_string(&path) {
            let id = id.trim().to_string();
            if !id.is_empty() {
                return id;
            }
        }
        let id = uuid::Uuid::new_v4().to_string();
        if std::fs::write(&path, &id).is_ok() {
            return id;
        }
    }

    // 3) last resort: in-memory random id (warn: it will change on restart)
    let id = uuid::Uuid::new_v4().to_string();
    log::warn!("gaohuan: no writable location for device-id, using temporary id");
    id
}
