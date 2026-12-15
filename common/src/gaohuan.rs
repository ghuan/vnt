//! gaohuan 个性化构建：零配置默认值 + 稳定的设备身份（device_id / name / 虚拟 IP）。
//!
//! 默认值在编译时由环境变量注入（见 .github/workflows/build.yml 与 Actions Secrets），
//! 源码中不含任何凭据：
//!   VNT_DEFAULT_SERVER / VNT_DEFAULT_TOKEN / VNT_DEFAULT_PASSWORD /
//!   VNT_DEFAULT_SERVER_ENCRYPT / VNT_BUILD_SUFFIX
//!
//! 身份策略（未在配置/命令行显式指定时）：
//!   device_id : 状态文件 → 硬件标识 → 现场生成（全部落盘，重启不变，永不返回空）
//!   name      : 状态文件 → 主机名（首次使用即固化）→ vnt-xxxx 规律生成
//!   虚拟 IP   : 状态文件 → 不带 ip 注册，由服务端递增分配，注册成功后立刻持久化
//!   以上三项只要不是用户显式配置的，都会尽力写回配置文件本身（文件只读时静默跳过）。

use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Mutex;

pub const DEFAULT_MTU: u32 = 1410;

// 说明：const 上下文里不能对 option_env! 的结果做 match（str 不是 structural-match），
// 因此默认值用运行时函数读取；都是零开销的 &'static str。
pub fn default_server() -> &'static str {
    match option_env!("VNT_DEFAULT_SERVER") {
        Some(v) => v,
        None => "",
    }
}
pub fn default_token() -> &'static str {
    match option_env!("VNT_DEFAULT_TOKEN") {
        Some(v) => v,
        None => "",
    }
}
pub fn default_password() -> &'static str {
    match option_env!("VNT_DEFAULT_PASSWORD") {
        Some(v) => v,
        None => "",
    }
}
pub fn default_server_encrypt() -> bool {
    match option_env!("VNT_DEFAULT_SERVER_ENCRYPT") {
        Some("1") | Some("true") => true,
        _ => false,
    }
}
pub fn version_suffix() -> &'static str {
    match option_env!("VNT_BUILD_SUFFIX") {
        Some(v) => v,
        None => "",
    }
}

pub fn server_address(fallback: &str) -> String {
    if default_server().is_empty() {
        fallback.to_string()
    } else {
        default_server().to_string()
    }
}

pub fn token() -> String {
    default_token().to_string()
}

pub fn password() -> Option<String> {
    if default_password().is_empty() {
        None
    } else {
        Some(default_password().to_string())
    }
}

#[derive(Default)]
struct Ctx {
    /// -f 指定的配置文件路径；自动解析出的字段会尝试写回这个文件
    config_path: Option<PathBuf>,
    /// 状态文件所在目录（可写的目录），存 vnt-state.txt
    state_dir: Option<PathBuf>,
    device_id_auto: bool,
    name_auto: bool,
    ip_auto: bool,
}

static CTX: Mutex<Option<Ctx>> = Mutex::new(None);

fn ctx<T>(f: impl FnOnce(&mut Ctx) -> T) -> Option<T> {
    if let Ok(mut guard) = CTX.lock() {
        let ctx = guard.get_or_insert_with(Ctx::default);
        Some(f(ctx))
    } else {
        None
    }
}

const STATE_FILE: &str = "vnt-state.txt";

fn first_writable_dir(dirs: &[PathBuf]) -> Option<PathBuf> {
    for d in dirs {
        if std::fs::create_dir_all(d).is_err() && !d.is_dir() {
            continue;
        }
        let probe = d.join(".vnt-write-test");
        if std::fs::write(&probe, b"ok").is_ok() {
            let _ = std::fs::remove_file(&probe);
            return Some(d.clone());
        }
    }
    None
}

/// 解析状态目录与配置文件路径。-f 有值时配置文件所在目录优先（尽量满足“写回配置文件”），
/// 否则依次尝试 VNT_STATE_DIR 环境变量、exe 同目录 env/、当前目录。
pub fn init(config_path: Option<&str>) {
    ctx(|c| {
        c.config_path = config_path
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let mut dirs: Vec<PathBuf> = Vec::new();
        if let Ok(p) = std::env::var("VNT_STATE_DIR") {
            if !p.trim().is_empty() {
                dirs.push(PathBuf::from(p.trim()));
            }
        }
        if let Some(cfg) = &c.config_path {
            if let Some(parent) = cfg.parent() {
                if !parent.as_os_str().is_empty() {
                    dirs.push(parent.to_path_buf());
                }
            }
        }
        if let Ok(home) = crate::cli::app_home() {
            dirs.push(home);
        }
        dirs.push(PathBuf::from("."));
        c.state_dir = first_writable_dir(&dirs);
        if c.state_dir.is_none() {
            log::warn!("gaohuan: no writable state dir found, auto identity will not persist");
        } else if let Some(d) = &c.state_dir {
            log::info!("gaohuan: state dir = {}", d.display());
        }
    });
}

fn state_path() -> Option<PathBuf> {
    ctx(|c| c.state_dir.clone())
        .flatten()
        .map(|d| d.join(STATE_FILE))
}

fn state_load(key: &str) -> Option<String> {
    let text = std::fs::read_to_string(state_path()?).ok()?;
    let prefix = format!("{}=", key);
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix(&prefix) {
            let v = rest.trim().trim_matches('"').trim();
            if !v.is_empty() {
                return Some(v.to_string());
            }
        }
    }
    None
}

fn state_save(key: &str, value: &str) {
    if let Some(path) = state_path() {
        let mut lines: Vec<String> = std::fs::read_to_string(&path)
            .unwrap_or_default()
            .lines()
            .map(|s| s.to_string())
            .filter(|l| !l.trim().is_empty())
            .collect();
        let prefix = format!("{}=", key);
        let formatted = format!("{}={}", key, value);
        match lines.iter().position(|l| l.trim_start().starts_with(&prefix)) {
            Some(pos) => lines[pos] = formatted,
            None => lines.push(formatted),
        }
        let _ = std::fs::write(&path, lines.join("\n") + "\n");
    }
}

fn short_hash(s: &str) -> String {
    // FNV-1a 32bit，取低 16 位，格式稳定
    let mut h: u32 = 2166136261;
    for b in s.as_bytes() {
        h ^= *b as u32;
        h = h.wrapping_mul(16777619);
    }
    format!("{:04x}", h & 0xffff)
}

/// 设备 ID：显式指定 → 状态文件 → 硬件标识/默认链路（get_device_id）→ 现场生成。
/// 返回值保证非空。
pub fn resolve_device_id(configured: String) -> String {
    let explicit = !configured.trim().is_empty();
    let mut id = configured.trim().to_string();
    if id.is_empty() {
        id = state_load("device_id").unwrap_or_default();
    }
    if id.is_empty() {
        id = crate::config::get_device_id();
    }
    if id.is_empty() {
        id = uuid::Uuid::new_v4().to_string();
        log::warn!("gaohuan: generated temporary device id (no writable storage found)");
    }
    ctx(|c| {
        c.device_id_auto = !explicit;
    });
    state_save("device_id", &id);
    write_back("device_id", &id, !explicit);
    id
}

/// 设备名：显式指定 → 状态文件 → 主机名（首次使用即固化）→ vnt-xxxx 规律生成。
pub fn resolve_name(configured: String, device_id: &str) -> String {
    let explicit = !configured.trim().is_empty();
    let mut name = configured.trim().to_string();
    if name.is_empty() {
        name = state_load("name").unwrap_or_default();
    }
    if name.is_empty() {
        let host = gethostname::gethostname().to_string_lossy().trim().to_string();
        if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
            name = host;
        }
    }
    if name.is_empty() {
        name = format!("vnt-{}", short_hash(device_id));
    }
    ctx(|c| {
        c.name_auto = !explicit;
    });
    state_save("name", &name);
    write_back("name", &name, !explicit);
    name
}

/// 虚拟 IP：显式指定 → 状态文件 → 不带 ip 注册由服务端递增分配。
/// 返回 None 表示让服务端分配（注册成功后由 on_registered 持久化）。
pub fn resolve_ip(configured: Option<String>) -> Option<Ipv4Addr> {
    let explicit = configured
        .as_deref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let mut raw = configured.unwrap_or_default();
    if !explicit {
        raw = state_load("virtual_ip").unwrap_or_default();
    }
    let ip = match raw.trim() {
        "" => None,
        v => match Ipv4Addr::from_str(v) {
            Ok(ip) => Some(ip),
            Err(e) => {
                log::warn!("gaohuan: bad stored ip {:?}: {}", v, e);
                None
            }
        },
    };
    ctx(|c| {
        c.ip_auto = !explicit;
    });
    if let Some(ip) = ip {
        state_save("virtual_ip", &ip.to_string());
        write_back("ip", &ip.to_string(), !explicit);
    }
    ip
}

/// 注册成功回调：若是自动分配的 IP，立即持久化并尝试写回配置文件。
pub fn on_registered(virtual_ip: Ipv4Addr) {
    let auto = ctx(|c| c.ip_auto).unwrap_or(false);
    if auto {
        let s = virtual_ip.to_string();
        log::info!("gaohuan: persisting assigned virtual ip {}", s);
        state_save("virtual_ip", &s);
        write_back("ip", &s, true);
    }
}

/// 把自动解析出的字段写回配置文件（覆盖对应字段行，缺失则追加；文件只读时静默跳过）。
fn write_back(key: &str, value: &str, from_auto: bool) {
    if !from_auto {
        return;
    }
    let path = match ctx(|c| c.config_path.clone()) {
        Some(Some(p)) => p,
        _ => return,
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => {
            log::info!("gaohuan: write-back of {} skipped ({})", key, e);
            return;
        }
    };
    let prefix = format!("{}:", key);
    let new_line = format!("{}: \"{}\"", key, value);
    let mut replaced = false;
    let mut out_lines: Vec<String> = Vec::new();
    for line in text.lines() {
        if !replaced && line.trim_start().starts_with(&prefix) {
            out_lines.push(new_line.clone());
            replaced = true;
        } else {
            out_lines.push(line.to_string());
        }
    }
    if !replaced {
        out_lines.push(String::new());
        out_lines.push("# auto-added by gaohuan build".to_string());
        out_lines.push(new_line);
    }
    let mut out = out_lines.join("\n");
    if !out.ends_with('\n') {
        out.push('\n');
    }
    match std::fs::write(&path, out) {
        Ok(_) => log::info!(
            "gaohuan: wrote back {}=\"{}\" into {}",
            key,
            value,
            path.display()
        ),
        Err(e) => log::info!("gaohuan: write-back of {} failed ({})", key, e),
    }
}
