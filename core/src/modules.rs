//! Supervisor modul lokal (v0.13.0).
//!
//! Core hanya menjalankan allowlist tetap yang dibangun dari konfigurasi
//! operator. Browser mengirim id modul dan aksi; tidak pernah command, path,
//! argumen, port, environment, atau sinyal. Status Siap/Mati hanya diberikan
//! sesudah bukti proses + port + health identitas, bukan optimistic UI.

use crate::config::{Config, Secret};
use serde::Serialize;
use std::{
    collections::{HashMap, VecDeque},
    ffi::OsString,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    process::{Child, Command},
    sync::{Mutex as AsyncMutex, RwLock},
    time::timeout,
};

const LOG_MAX_LINES: usize = 200;
const LOG_MAX_BYTES: usize = 64 * 1024;
const LOG_LINE_MAX_CHARS: usize = 2_000;
const PROBE_TIMEOUT: Duration = Duration::from_millis(700);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ModuleId {
    Whisper,
    Hymt3,
    Nllb,
    Cloud,
    Ollama,
    LibreTranslate,
    Mock,
    Application,
    Tools,
}

impl ModuleId {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Whisper => "whisper",
            Self::Hymt3 => "hymt3",
            Self::Nllb => "nllb",
            Self::Cloud => "cloud",
            Self::Ollama => "ollama",
            Self::LibreTranslate => "libretranslate",
            Self::Mock => "mock",
            Self::Application => "application",
            Self::Tools => "tools",
        }
    }
    pub fn parse(raw: &str) -> Option<Self> {
        Some(match raw {
            "whisper" => Self::Whisper,
            "hymt3" => Self::Hymt3,
            "nllb" => Self::Nllb,
            "cloud" => Self::Cloud,
            "ollama" => Self::Ollama,
            "libretranslate" => Self::LibreTranslate,
            "mock" => Self::Mock,
            "application" => Self::Application,
            "tools" => Self::Tools,
            _ => return None,
        })
    }
    pub fn is_allowlisted_control(self) -> bool {
        matches!(self, Self::Whisper | Self::Hymt3 | Self::Nllb | Self::Cloud)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleControl {
    Managed,
    StatusOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleState {
    Ready,
    Starting,
    Stopping,
    Stopped,
    Failed,
    External,
    Conflict,
    NotConfigured,
    NotInstalled,
    StatusOnly,
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct ActiveWork {
    pub running: u64,
    pub queued: u64,
    pub assisted_sessions: u64,
}

impl ActiveWork {
    pub fn total(self) -> u64 {
        self.running + self.queued + self.assisted_sessions
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ModuleStatus {
    pub id: String,
    pub name: String,
    pub control: ModuleControl,
    pub state: ModuleState,
    pub ready: bool,
    pub endpoint: Option<String>,
    pub detail: String,
    pub started_at: Option<u64>,
    pub starting_for_secs: Option<u64>,
    pub pid: Option<u32>,
    pub active_work: ActiveWork,
    pub can_start: bool,
    pub can_stop: bool,
    pub can_restart: bool,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ModulesResponse {
    pub supervisor_active: bool,
    pub modules: Vec<ModuleStatus>,
}

#[derive(Debug)]
pub struct ModuleActionError {
    pub status: u16,
    pub message: String,
    pub module: Option<ModuleStatus>,
}

impl ModuleActionError {
    fn conflict(message: impl Into<String>, module: Option<ModuleStatus>) -> Self {
        Self { status: 409, message: message.into(), module }
    }
    fn failed(message: impl Into<String>, module: Option<ModuleStatus>) -> Self {
        Self { status: 502, message: message.into(), module }
    }
}

#[derive(Clone, Debug)]
struct Endpoint {
    addr: String,
    bind_host: String,
    port: u16,
    loopback: bool,
}

impl Endpoint {
    fn display(&self) -> String {
        self.addr.clone()
    }
}

#[derive(Clone, Debug)]
enum Identity {
    Whisper { audio_root: PathBuf },
    Hymt3 { alias: String },
    Nllb { model: String },
    Cloud { version: String, data_root: PathBuf, token: Option<Secret> },
    Ollama { model: String },
    LibreTranslate,
    None,
}

#[derive(Clone, Debug)]
struct CommandSpec {
    program: PathBuf,
    args: Vec<OsString>,
    cwd: PathBuf,
    env: Vec<(String, String)>,
}

#[derive(Clone, Debug)]
struct ModuleSpec {
    id: ModuleId,
    name: String,
    control: ModuleControl,
    endpoint: Option<Endpoint>,
    detail: String,
    identity: Identity,
    command: Option<CommandSpec>,
    unavailable_state: Option<ModuleState>,
    unavailable_reason: Option<String>,
    startup_timeout: Duration,
    stop_timeout: Duration,
}

#[derive(Debug, Default)]
struct LogBuffer {
    lines: VecDeque<String>,
    bytes: usize,
}

impl LogBuffer {
    fn push(&mut self, line: String) {
        let line: String = line.chars().take(LOG_LINE_MAX_CHARS).collect();
        self.bytes += line.len() + 1;
        self.lines.push_back(line);
        while self.lines.len() > LOG_MAX_LINES || self.bytes > LOG_MAX_BYTES {
            if let Some(old) = self.lines.pop_front() {
                self.bytes = self.bytes.saturating_sub(old.len() + 1);
            } else {
                break;
            }
        }
    }
    fn tail(&self, limit: usize) -> Vec<String> {
        self.lines.iter().skip(self.lines.len().saturating_sub(limit)).cloned().collect()
    }
}

#[derive(Debug)]
struct Runtime {
    state: ModuleState,
    ready: bool,
    detail: String,
    reason: Option<String>,
    pid: Option<u32>,
    started_at: Option<u64>,
    transition_started: Option<Instant>,
    generation: u64,
}

struct ModuleRuntime {
    spec: ModuleSpec,
    state: RwLock<Runtime>,
    child: AsyncMutex<Option<Child>>,
    operation: AsyncMutex<()>,
    logs: Arc<Mutex<LogBuffer>>,
}

pub struct Supervisor {
    active: bool,
    modules: Vec<Arc<ModuleRuntime>>,
    by_id: HashMap<ModuleId, Arc<ModuleRuntime>>,
    redactions: Vec<String>,
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn expand_home(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if text == "~" {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home);
        }
    }
    if let Some(rest) = text.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    path.to_path_buf()
}

fn executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

fn resolve_executable(raw: &str) -> Option<PathBuf> {
    let expanded = expand_home(Path::new(raw));
    if expanded.components().count() > 1 || raw.contains('/') {
        let candidate = if expanded.is_absolute() {
            expanded
        } else {
            std::env::current_dir().ok()?.join(expanded)
        };
        return executable(&candidate).then(|| std::fs::canonicalize(&candidate).unwrap_or(candidate));
    }
    let path = std::env::var_os("PATH").unwrap_or_else(|| OsString::from("/usr/local/bin:/usr/bin:/bin"));
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(raw);
        if executable(&candidate) {
            return Some(std::fs::canonicalize(&candidate).unwrap_or(candidate));
        }
    }
    None
}

fn base_env() -> Vec<(String, String)> {
    let mut env = Vec::new();
    for key in ["PATH", "HOME", "LANG", "LC_ALL", "XDG_CONFIG_HOME", "HF_HOME"] {
        if let Ok(value) = std::env::var(key) {
            if !value.is_empty() {
                env.push((key.to_string(), value));
            }
        }
    }
    if !env.iter().any(|(k, _)| k == "PATH") {
        env.push(("PATH".into(), "/usr/local/bin:/usr/bin:/bin".into()));
    }
    env
}

fn endpoint_from_url(url: &str, var: &str) -> Option<Endpoint> {
    let (addr, loopback) = crate::translation::http::parse_base_url_var(url, var).ok()?;
    let port = addr.rsplit(':').next()?.parse::<u16>().ok()?;
    let host = addr.rsplit_once(':')?.0.trim_start_matches('[').trim_end_matches(']').to_string();
    let bind_host = if host.eq_ignore_ascii_case("localhost") { "127.0.0.1".to_string() } else { host };
    Some(Endpoint { addr, bind_host, port, loopback })
}

fn file_stem(path: &Path) -> String {
    path.file_stem().and_then(|s| s.to_str()).unwrap_or("model").to_string()
}

fn version_tuple(raw: &str) -> Option<(u64, u64, u64)> {
    let mut parts = raw.split('.');
    let value = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    parts.next().is_none().then_some(value)
}

fn read_json(path: &Path) -> Option<serde_json::Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn cloud_installed(storage_root: &Path) -> Result<(PathBuf, String), String> {
    let root = storage_root.join("modules/genvora-cloud");
    let state = read_json(&root.join("state.json"))
        .ok_or_else(|| "GenVora-Cloud belum terpasang. Jalankan ./scripts/cloud.sh sekali untuk memasang salinan terbundel, lalu gunakan ./scripts/genvora.sh.".to_string())?;
    let current = state.get("current").and_then(|v| v.as_str()).unwrap_or("");
    if version_tuple(current).is_none() {
        return Err("State GenVora-Cloud tidak valid; periksa pemasangan modul secara manual.".into());
    }
    let dir = root.join("versions").join(current);
    let manifest = read_json(&dir.join("manifest.json"))
        .ok_or_else(|| "Manifest GenVora-Cloud terpasang tidak valid.".to_string())?;
    if manifest.get("name").and_then(|v| v.as_str()) != Some("genvora-cloud")
        || manifest.get("version").and_then(|v| v.as_str()) != Some(current)
        || manifest.get("protocol").and_then(|v| v.as_u64()) != Some(1)
    {
        return Err("Manifest GenVora-Cloud terpasang tidak cocok dengan state/protokol 1.".into());
    }
    for required in [
        "manifest.json", "server.py", "manage.py", "README.md", "PROTOCOL.md",
        "genvora_cloud/__init__.py", "genvora_cloud/protocol.py", "genvora_cloud/auth.py",
        "genvora_cloud/api.py", "genvora_cloud/resolver.py", "genvora_cloud/streaming.py",
        "genvora_cloud/recovery.py", "genvora_cloud/storage.py", "genvora_cloud/service.py",
        "genvora_cloud/assisted.py",
    ] {
        let path = dir.join(required);
        if !path.is_file() || path.symlink_metadata().map(|m| m.file_type().is_symlink()).unwrap_or(true) {
            return Err("Salinan GenVora-Cloud terpasang tidak lengkap; supervisor tidak memasang atau memperbaruinya dari panel.".into());
        }
    }
    Ok((dir, current.to_string()))
}

fn faster_whisper_model_ready(repo: &Path, model: &str) -> bool {
    let expanded = expand_home(Path::new(model));
    if expanded.exists() {
        return true;
    }
    let cache = repo.join("models/whisper").join(format!("models--Systran--faster-whisper-{model}"));
    cache.join("snapshots").is_dir()
}

fn nllb_model_ready(model: &str) -> bool {
    let expanded = expand_home(Path::new(model));
    if expanded.exists() {
        return true;
    }
    let hub = std::env::var_os("HF_HOME")
        .map(PathBuf::from)
        .map(|p| p.join("hub"))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache/huggingface/hub")));
    let Some(hub) = hub else { return false };
    let cache = hub.join(format!("models--{}", model.replace('/', "--")));
    let Ok(entries) = std::fs::read_dir(cache.join("snapshots")) else { return false };
    entries.flatten().any(|e| e.path().join("config.json").is_file())
}

impl Supervisor {
    pub fn new(config: &Config, audio_root: PathBuf, storage_root: PathBuf) -> Arc<Self> {
        let active = config.supervisor.enabled;
        let repo = config.supervisor.repo_root.clone().unwrap_or_else(|| PathBuf::from("."));
        let python = resolve_executable("python3");
        let mut specs: Vec<ModuleSpec> = Vec::new();
        let inactive_reason = "Supervisor tidak aktif. Jalankan ./scripts/genvora.sh agar modul bisa dikontrol dari panel.";

        // Whisper: endpoint Core selalu loopback (divalidasi EngineClient).
        match &config.engine_url {
            None => specs.push(ModuleSpec {
                id: ModuleId::Whisper,
                name: "Whisper — transkripsi".into(),
                control: ModuleControl::StatusOnly,
                endpoint: None,
                detail: "Transkripsi dimatikan (GENVORA_ENGINE_URL=off).".into(),
                identity: Identity::None,
                command: None,
                unavailable_state: Some(ModuleState::NotConfigured),
                unavailable_reason: Some("GENVORA_ENGINE_URL dimatikan.".into()),
                startup_timeout: Duration::from_secs(30),
                stop_timeout: Duration::from_secs(10),
            }),
            Some(url) => {
                let endpoint = endpoint_from_url(url, "GENVORA_ENGINE_URL");
                let mut command = None;
                let mut unavailable_state = None;
                let mut unavailable_reason = None;
                let mut detail = "Whisper lokal".to_string();
                let mut startup_timeout = Duration::from_secs(30);
                if !active {
                    unavailable_reason = Some(inactive_reason.into());
                } else if endpoint.is_none() {
                    unavailable_state = Some(ModuleState::Failed);
                    unavailable_reason = Some("GENVORA_ENGINE_URL tidak valid.".into());
                } else if python.is_none() {
                    unavailable_state = Some(ModuleState::NotInstalled);
                    unavailable_reason = Some("python3 tidak ditemukan di PATH.".into());
                } else {
                    let ep = endpoint.clone().unwrap();
                    let server = repo.join("engines/whisper/server.py");
                    if !server.is_file() {
                        unavailable_state = Some(ModuleState::NotInstalled);
                        unavailable_reason = Some("Worker Whisper tidak ditemukan di repository.".into());
                    } else if config.supervisor.whisper_backend == "faster-whisper" {
                        startup_timeout = Duration::from_secs(120);
                        let venv_python = repo.join("engines/whisper/.venv/bin/python");
                        let model = config.supervisor.whisper_model.clone().unwrap_or_else(|| "small".into());
                        detail = format!("faster-whisper · {model}");
                        if !executable(&venv_python) {
                            unavailable_state = Some(ModuleState::NotInstalled);
                            unavailable_reason = Some("Virtualenv faster-whisper belum siap; supervisor tidak memasangnya atau mengunduh model.".into());
                        } else if !faster_whisper_model_ready(&repo, &model) {
                            unavailable_state = Some(ModuleState::NotInstalled);
                            unavailable_reason = Some("Model faster-whisper belum tersedia lokal; supervisor tidak mengunduhnya.".into());
                        } else {
                            let mut args = vec![
                                OsString::from(server), OsString::from("--backend"), OsString::from("faster-whisper"),
                                OsString::from("--host"), OsString::from(&ep.bind_host),
                                OsString::from("--port"), OsString::from(ep.port.to_string()),
                                OsString::from("--audio-root"), OsString::from(&audio_root),
                                OsString::from("--model"), OsString::from(&model),
                                OsString::from("--model-dir"), OsString::from(repo.join("models/whisper")),
                                OsString::from("--device"), OsString::from(config.supervisor.whisper_device.as_deref().unwrap_or("auto")),
                                OsString::from("--compute-type"), OsString::from(config.supervisor.whisper_compute.as_deref().unwrap_or("auto")),
                            ];
                            args.shrink_to_fit();
                            let mut env = base_env();
                            env.push(("HF_HUB_OFFLINE".into(), "1".into()));
                            env.push(("TRANSFORMERS_OFFLINE".into(), "1".into()));
                            command = Some(CommandSpec { program: venv_python, args, cwd: repo.clone(), env });
                        }
                    } else {
                        let bin_raw = config.supervisor.whispercpp_bin.as_deref().unwrap_or("whisper-cli");
                        let bin = resolve_executable(bin_raw);
                        let model = config.supervisor.whispercpp_model.as_ref().map(|p| expand_home(p));
                        let vad = config.supervisor.whispercpp_vad_model.as_ref().map(|p| expand_home(p));
                        if let Some(model_path) = &model {
                            detail = format!("whisper.cpp · {}", file_stem(model_path));
                        }
                        if bin.is_none() {
                            unavailable_state = Some(ModuleState::NotInstalled);
                            unavailable_reason = Some("Biner whisper-cli belum ditemukan; periksa GENVORA_WHISPERCPP_BIN.".into());
                        } else if model.as_ref().map(|p| !p.is_file()).unwrap_or(true) {
                            unavailable_state = Some(ModuleState::NotInstalled);
                            unavailable_reason = Some("Model whisper.cpp belum siap; isi GENVORA_WHISPERCPP_MODEL dengan berkas ggml lokal.".into());
                        } else if vad.as_ref().map(|p| !p.is_file()).unwrap_or(false) {
                            unavailable_state = Some(ModuleState::NotInstalled);
                            unavailable_reason = Some("Model VAD whisper.cpp tidak ditemukan.".into());
                        } else {
                            let model_path = model.unwrap();
                            let mut args = vec![
                                OsString::from(server), OsString::from("--backend"), OsString::from("whisper.cpp"),
                                OsString::from("--host"), OsString::from(&ep.bind_host),
                                OsString::from("--port"), OsString::from(ep.port.to_string()),
                                OsString::from("--audio-root"), OsString::from(&audio_root),
                                OsString::from("--whispercpp-bin"), OsString::from(bin.unwrap()),
                                OsString::from("--model"), OsString::from(&model_path),
                            ];
                            if let Some(vad_path) = vad {
                                args.push(OsString::from("--vad-model"));
                                args.push(OsString::from(vad_path));
                            }
                            if let Some(threads) = config.supervisor.whispercpp_threads {
                                args.push(OsString::from("--threads"));
                                args.push(OsString::from(threads.to_string()));
                            }
                            command = Some(CommandSpec { program: python.clone().unwrap(), args, cwd: repo.clone(), env: base_env() });
                        }
                    }
                }
                specs.push(ModuleSpec {
                    id: ModuleId::Whisper,
                    name: "Whisper — transkripsi".into(),
                    control: if active { ModuleControl::Managed } else { ModuleControl::StatusOnly },
                    endpoint,
                    detail,
                    identity: Identity::Whisper { audio_root: audio_root.clone() },
                    command,
                    unavailable_state,
                    unavailable_reason,
                    startup_timeout,
                    stop_timeout: Duration::from_secs(10),
                });
            }
        }

        // Provider terjemahan terkonfigurasi.
        let chain = config.translation.resolved().unwrap_or_default();
        for provider in &chain {
            match provider.id.as_str() {
                "hymt3" => {
                    let url = provider.url.as_deref().unwrap_or(crate::translation::hymt3::DEFAULT_URL);
                    let endpoint = endpoint_from_url(url, "GENVORA_TRANSLATION_HYMT3_URL");
                    let alias = provider.model.clone().unwrap_or_else(|| "hy-mt3".into());
                    let mut command = None;
                    let mut unavailable_state = None;
                    let mut unavailable_reason = None;
                    if endpoint.as_ref().map(|e| !e.loopback).unwrap_or(true) {
                        unavailable_reason = Some("Hy-MT3 berada di host lain, jadi hanya status yang ditampilkan.".into());
                    } else if !active {
                        unavailable_reason = Some(inactive_reason.into());
                    } else {
                        let bin = resolve_executable(config.supervisor.hymt3_bin.as_deref().unwrap_or("llama-server"));
                        let model = config.supervisor.hymt3_model.as_ref().map(|p| expand_home(p));
                        if bin.is_none() {
                            unavailable_state = Some(ModuleState::NotInstalled);
                            unavailable_reason = Some("llama-server belum ditemukan; periksa GENVORA_LLAMA_SERVER_BIN.".into());
                        } else if model.as_ref().map(|p| !p.is_file()).unwrap_or(true) {
                            unavailable_state = Some(ModuleState::NotInstalled);
                            unavailable_reason = Some("Model Hy-MT3 belum siap; isi GENVORA_HYMT3_MODEL dengan berkas GGUF lokal.".into());
                        } else {
                            let ep = endpoint.clone().unwrap();
                            let mut args = vec![
                                OsString::from("-m"), OsString::from(model.unwrap()),
                                OsString::from("--host"), OsString::from(&ep.bind_host),
                                OsString::from("--port"), OsString::from(ep.port.to_string()),
                                OsString::from("--jinja"),
                                OsString::from("-c"), OsString::from(config.supervisor.hymt3_ctx.unwrap_or(4096).to_string()),
                                OsString::from("-a"), OsString::from(&alias),
                            ];
                            if let Some(threads) = config.supervisor.hymt3_threads {
                                args.push(OsString::from("-t"));
                                args.push(OsString::from(threads.to_string()));
                            }
                            command = Some(CommandSpec { program: bin.unwrap(), args, cwd: repo.clone(), env: base_env() });
                        }
                    }
                    let managed = active && endpoint.as_ref().map(|e| e.loopback).unwrap_or(false);
                    specs.push(ModuleSpec {
                        id: ModuleId::Hymt3,
                        name: "Hy-MT3 — terjemahan".into(),
                        control: if managed { ModuleControl::Managed } else { ModuleControl::StatusOnly },
                        endpoint,
                        detail: format!("Model {}", Path::new(&alias).file_name().and_then(|s| s.to_str()).unwrap_or(&alias)),
                        identity: Identity::Hymt3 { alias },
                        command,
                        unavailable_state,
                        unavailable_reason,
                        startup_timeout: Duration::from_secs(180),
                        stop_timeout: Duration::from_secs(10),
                    });
                }
                "nllb" => {
                    let url = provider.url.as_deref().unwrap_or("http://127.0.0.1:8082");
                    let endpoint = endpoint_from_url(url, "GENVORA_TRANSLATION_NLLB_URL");
                    let model = config.supervisor.nllb_model.clone().unwrap_or_else(|| "facebook/nllb-200-distilled-600M".into());
                    let mut command = None;
                    let mut unavailable_state = None;
                    let mut unavailable_reason = None;
                    if endpoint.as_ref().map(|e| !e.loopback).unwrap_or(true) {
                        unavailable_reason = Some("NLLB berada di host lain, jadi hanya status yang ditampilkan.".into());
                    } else if endpoint.as_ref().map(|e| e.bind_host != "127.0.0.1").unwrap_or(false) {
                        unavailable_state = Some(ModuleState::NotInstalled);
                        unavailable_reason = Some("Worker NLLB hanya dapat bind 127.0.0.1; samakan URL provider ke alamat itu.".into());
                    } else if !active {
                        unavailable_reason = Some(inactive_reason.into());
                    } else {
                        let venv_python = repo.join("providers/translation/nllb/.venv/bin/python");
                        let server = repo.join("providers/translation/nllb/server.py");
                        if !executable(&venv_python) || !server.is_file() {
                            unavailable_state = Some(ModuleState::NotInstalled);
                            unavailable_reason = Some("Virtualenv NLLB belum siap; supervisor tidak memasang paket atau mengunduh model.".into());
                        } else if !nllb_model_ready(&model) {
                            unavailable_state = Some(ModuleState::NotInstalled);
                            unavailable_reason = Some("Model NLLB belum tersedia lokal; supervisor tidak mengunduhnya.".into());
                        } else {
                            let ep = endpoint.clone().unwrap();
                            let mut args = vec![
                                OsString::from(server), OsString::from("--port"), OsString::from(ep.port.to_string()),
                                OsString::from("--model"), OsString::from(&model),
                            ];
                            if let Some(threads) = config.supervisor.nllb_threads {
                                args.push(OsString::from("--threads"));
                                args.push(OsString::from(threads.to_string()));
                            }
                            let mut env = base_env();
                            env.push(("HF_HUB_OFFLINE".into(), "1".into()));
                            env.push(("TRANSFORMERS_OFFLINE".into(), "1".into()));
                            command = Some(CommandSpec { program: venv_python, args, cwd: repo.clone(), env });
                        }
                    }
                    let managed = active && endpoint.as_ref().map(|e| e.loopback).unwrap_or(false);
                    specs.push(ModuleSpec {
                        id: ModuleId::Nllb,
                        name: "NLLB — terjemahan".into(),
                        control: if managed { ModuleControl::Managed } else { ModuleControl::StatusOnly },
                        endpoint,
                        detail: format!("Model {}", Path::new(&model).file_name().and_then(|s| s.to_str()).unwrap_or(&model)),
                        identity: Identity::Nllb { model },
                        command,
                        unavailable_state,
                        unavailable_reason,
                        startup_timeout: Duration::from_secs(180),
                        stop_timeout: Duration::from_secs(10),
                    });
                }
                "ollama" => {
                    let url = provider.url.as_deref().unwrap_or(crate::translation::ollama::DEFAULT_URL);
                    specs.push(ModuleSpec {
                        id: ModuleId::Ollama,
                        name: "Ollama — terjemahan".into(),
                        control: ModuleControl::StatusOnly,
                        endpoint: endpoint_from_url(url, "GENVORA_TRANSLATION_OLLAMA_URL"),
                        detail: "Layanan eksternal; hanya status.".into(),
                        identity: Identity::Ollama { model: provider.model.clone().unwrap_or_default() },
                        command: None,
                        unavailable_state: None,
                        unavailable_reason: Some("Ollama dikelola di luar GenVora dan dapat dipakai aplikasi lain.".into()),
                        startup_timeout: Duration::from_secs(30),
                        stop_timeout: Duration::from_secs(10),
                    });
                }
                "libretranslate" => {
                    let url = provider.url.as_deref().unwrap_or("http://127.0.0.1:5000");
                    specs.push(ModuleSpec {
                        id: ModuleId::LibreTranslate,
                        name: "LibreTranslate — terjemahan".into(),
                        control: ModuleControl::StatusOnly,
                        endpoint: endpoint_from_url(url, "GENVORA_TRANSLATION_LIBRETRANSLATE_URL"),
                        detail: "Layanan eksternal; hanya status.".into(),
                        identity: Identity::LibreTranslate,
                        command: None,
                        unavailable_state: None,
                        unavailable_reason: Some("LibreTranslate dikelola di luar GenVora.".into()),
                        startup_timeout: Duration::from_secs(30),
                        stop_timeout: Duration::from_secs(10),
                    });
                }
                "mock" => specs.push(ModuleSpec {
                    id: ModuleId::Mock,
                    name: "Mock — terjemahan tiruan".into(),
                    control: ModuleControl::StatusOnly,
                    endpoint: None,
                    detail: "Provider tiruan di dalam Core; bukan terjemahan sungguhan dan tidak ada proses terpisah.".into(),
                    identity: Identity::None,
                    command: None,
                    unavailable_state: Some(ModuleState::StatusOnly),
                    unavailable_reason: Some("Mock tidak dikontrol sebagai modul.".into()),
                    startup_timeout: Duration::from_secs(1),
                    stop_timeout: Duration::from_secs(1),
                }),
                _ => {}
            }
        }

        // GenVora-Cloud: hanya salinan terpasang, tidak pernah install/update.
        match &config.cloud_url {
            None => specs.push(ModuleSpec {
                id: ModuleId::Cloud,
                name: "GenVora-Cloud — TeraBox".into(),
                control: ModuleControl::StatusOnly,
                endpoint: None,
                detail: "Cloud dimatikan atau belum dikonfigurasi.".into(),
                identity: Identity::None,
                command: None,
                unavailable_state: Some(ModuleState::NotConfigured),
                unavailable_reason: Some("GENVORA_CLOUD_URL dimatikan/belum diset. Satu perintah menyalakannya bila tidak eksplisit off.".into()),
                startup_timeout: Duration::from_secs(30),
                stop_timeout: Duration::from_secs(5),
            }),
            Some(url) => {
                let endpoint = endpoint_from_url(url, "GENVORA_CLOUD_URL");
                let installed = cloud_installed(&storage_root);
                let (version, mut detail) = match &installed {
                    Ok((_, version)) => {
                        let mut detail = format!("v{version} · protokol 1");
                        if let Some(bundled) = read_json(&repo.join("modules/genvora-cloud/manifest.json"))
                            .and_then(|m| m.get("version").and_then(|v| v.as_str()).map(str::to_string))
                        {
                            if version_tuple(&bundled) > version_tuple(version) {
                                detail.push_str(" · update modul tersedia dan tetap langkah manual terpisah");
                            }
                        }
                        (version.clone(), detail)
                    }
                    Err(_) => ("1.0.0".to_string(), "GenVora-Cloud belum siap dipasang".to_string()),
                };
                let mut command = None;
                let mut unavailable_state = None;
                let mut unavailable_reason = None;
                if !active {
                    unavailable_reason = Some(inactive_reason.into());
                } else if endpoint.is_none() {
                    unavailable_state = Some(ModuleState::Failed);
                    unavailable_reason = Some("GENVORA_CLOUD_URL tidak valid.".into());
                } else if python.is_none() {
                    unavailable_state = Some(ModuleState::NotInstalled);
                    unavailable_reason = Some("python3 tidak ditemukan di PATH.".into());
                } else {
                    match installed {
                        Ok((dir, _)) => {
                            let ep = endpoint.clone().unwrap();
                            let data_root = storage_root.join("modules/genvora-cloud/data");
                            let mut env = base_env();
                            if let Some(token) = &config.cloud_token {
                                env.push(("GENVORA_CLOUD_TOKEN".into(), token.expose().to_string()));
                            }
                            if let Some(downloads) = &config.supervisor.cloud_downloads_dir {
                                env.push(("GENVORA_CLOUD_DOWNLOADS_DIR".into(), expand_home(downloads).to_string_lossy().into_owned()));
                            }
                            if let Some(stable) = config.supervisor.cloud_stable_secs {
                                env.push(("GENVORA_CLOUD_ASSISTED_STABLE_SECS".into(), stable.to_string()));
                            }
                            command = Some(CommandSpec {
                                program: python.clone().unwrap(),
                                args: vec![
                                    OsString::from(dir.join("server.py")),
                                    OsString::from("--host"), OsString::from(&ep.bind_host),
                                    OsString::from("--port"), OsString::from(ep.port.to_string()),
                                    OsString::from("--data-root"), OsString::from(&data_root),
                                ],
                                cwd: repo.clone(),
                                env,
                            });
                        }
                        Err(reason) => {
                            unavailable_state = Some(ModuleState::NotInstalled);
                            unavailable_reason = Some(reason);
                            detail = "GenVora-Cloud belum terpasang".into();
                        }
                    }
                }
                specs.push(ModuleSpec {
                    id: ModuleId::Cloud,
                    name: "GenVora-Cloud — TeraBox".into(),
                    control: if active { ModuleControl::Managed } else { ModuleControl::StatusOnly },
                    endpoint,
                    detail,
                    identity: Identity::Cloud {
                        version,
                        data_root: storage_root.join("modules/genvora-cloud/data"),
                        token: config.cloud_token.clone(),
                    },
                    command,
                    unavailable_state,
                    unavailable_reason,
                    startup_timeout: Duration::from_secs(30),
                    stop_timeout: Duration::from_secs(5),
                });
            }
        }

        specs.push(ModuleSpec {
            id: ModuleId::Application,
            name: "Aplikasi GenVora".into(),
            control: ModuleControl::StatusOnly,
            endpoint: None,
            detail: "Core dan web tidak dimatikan dari panel. Tutup dengan Ctrl+C di terminal ./scripts/genvora.sh.".into(),
            identity: Identity::None,
            command: None,
            unavailable_state: Some(ModuleState::Ready),
            unavailable_reason: Some("Panel hidup di Core/web, jadi tidak ada tombol mati/restart untuk aplikasi.".into()),
            startup_timeout: Duration::from_secs(1),
            stop_timeout: Duration::from_secs(1),
        });
        specs.push(ModuleSpec {
            id: ModuleId::Tools,
            name: "Alat per job".into(),
            control: ModuleControl::StatusOnly,
            endpoint: None,
            detail: "FFmpeg/FFprobe dan yt-dlp hanya berjalan saat ada job.".into(),
            identity: Identity::None,
            command: None,
            unavailable_state: Some(ModuleState::StatusOnly),
            unavailable_reason: Some("Alat sekali jalan tidak mempunyai tombol Nyala/Mati.".into()),
            startup_timeout: Duration::from_secs(1),
            stop_timeout: Duration::from_secs(1),
        });

        let mut redactions = Vec::new();
        if let Some(secret) = &config.password {
            redactions.push(secret.expose().to_string());
        }
        if let Some(secret) = &config.cloud_token {
            redactions.push(secret.expose().to_string());
        }
        for provider in &chain {
            if let Some(secret) = &provider.api_key {
                redactions.push(secret.expose().to_string());
            }
        }
        for path in [
            Some(repo.clone()),
            Some(storage_root.clone()),
            config.supervisor.whispercpp_model.clone(),
            config.supervisor.whispercpp_vad_model.clone(),
            config.supervisor.hymt3_model.clone(),
            config.supervisor.cloud_downloads_dir.clone(),
            std::env::var_os("HOME").map(PathBuf::from),
        ].into_iter().flatten() {
            redactions.push(expand_home(&path).to_string_lossy().into_owned());
        }
        redactions.retain(|v| v.len() >= 4);
        redactions.sort_by_key(|v| std::cmp::Reverse(v.len()));
        redactions.dedup();

        let mut modules = Vec::new();
        let mut by_id = HashMap::new();
        for spec in specs {
            let initial_state = spec.unavailable_state.unwrap_or(ModuleState::Stopped);
            let runtime = Arc::new(ModuleRuntime {
                state: RwLock::new(Runtime {
                    state: initial_state,
                    ready: initial_state == ModuleState::Ready,
                    detail: spec.detail.clone(),
                    reason: spec.unavailable_reason.clone(),
                    pid: None,
                    started_at: None,
                    transition_started: None,
                    generation: 0,
                }),
                child: AsyncMutex::new(None),
                operation: AsyncMutex::new(()),
                logs: Arc::new(Mutex::new(LogBuffer::default())),
                spec,
            });
            by_id.insert(runtime.spec.id, runtime.clone());
            modules.push(runtime);
        }
        Arc::new(Self { active, modules, by_id, redactions })
    }

    pub fn is_active(&self) -> bool {
        self.active
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Probe {
    Down,
    Ready(String),
    Loading(String),
    Wrong(String),
    Unreachable(String),
}

async fn http_get(endpoint: &Endpoint, path: &str, token: Option<&Secret>) -> Result<(u16, serde_json::Value), Probe> {
    let mut stream = match timeout(PROBE_TIMEOUT, TcpStream::connect(&endpoint.addr)).await {
        Err(_) => return Err(Probe::Unreachable("Port modul tidak menjawab koneksi.".into())),
        Ok(Err(_)) => return Err(Probe::Down),
        Ok(Ok(stream)) => stream,
    };
    let auth = token.map(|t| format!("Authorization: Bearer {}\r\n", t.expose())).unwrap_or_default();
    let request = format!(
        "GET {path} HTTP/1.0\r\nHost: {}\r\nConnection: close\r\nAccept: application/json\r\n{auth}\r\n",
        endpoint.addr
    );
    if timeout(PROBE_TIMEOUT, stream.write_all(request.as_bytes())).await.map(|r| r.is_err()).unwrap_or(true) {
        return Err(Probe::Wrong("Port terbuka tetapi permintaan health gagal dikirim.".into()));
    }
    let mut raw = Vec::new();
    let mut limited = stream.take(256 * 1024);
    if timeout(Duration::from_secs(2), limited.read_to_end(&mut raw)).await.map(|r| r.is_err()).unwrap_or(true) {
        return Err(Probe::Wrong("Port terbuka tetapi health tidak menjawab lengkap.".into()));
    }
    let text = String::from_utf8_lossy(&raw);
    let Some((head, body)) = text.split_once("\r\n\r\n") else {
        return Err(Probe::Wrong("Port dipakai proses yang bukan modul GenVora.".into()));
    };
    let status = head.lines().next().and_then(|l| l.split_whitespace().nth(1)).and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| Probe::Wrong("Port dipakai proses yang bukan modul GenVora.".into()))?;
    if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        return Err(Probe::Wrong("Health modul memakai encoding yang tidak didukung.".into()));
    }
    let value = serde_json::from_str(body).unwrap_or(serde_json::Value::Null);
    Ok((status, value))
}

/// Klasifikasi identitas Hy-MT3 dari status HTTP `/health` dan `/v1/models`
/// (`models` = status + alias ditemukan, atau kegagalan transport).
///
/// llama-server asli menjawab 503 (`{"error":{"message":"Loading model"}}`)
/// pada `/health` dan endpoint lain selama model masih dimuat, jadi fase itu
/// Loading yang terus dipantau sampai batas startup, bukan identitas salah
/// yang membunuh proses milik supervisor. Identitas hanya ditolak bila
/// daftar model sudah 200 tetapi alias berbeda, health menjawab status lain
/// yang tidak cocok, atau daftar model tidak cocok sesudah health siap.
fn hymt3_probe(alias: &str, health_status: u16, models: Result<(u16, bool), Probe>) -> Probe {
    match health_status {
        503 => match models {
            Ok((200, false)) => Probe::Wrong("Port Hy-MT3 dipakai proses lain atau alias modelnya berbeda.".into()),
            _ => Probe::Loading(format!("Model {alias} masih dimuat")),
        },
        200 => match models {
            Ok((200, true)) => Probe::Ready(format!("Model {alias} siap")),
            Ok((200, false)) => Probe::Wrong("Port Hy-MT3 dipakai proses lain atau alias modelnya berbeda.".into()),
            Ok((503, _)) => Probe::Loading(format!("Model {alias} masih dimuat")),
            Ok(_) => Probe::Wrong("Port Hy-MT3 dipakai proses lain atau daftar modelnya tidak cocok.".into()),
            Err(Probe::Down) => Probe::Wrong("Hy-MT3 berhenti di tengah pemeriksaan health.".into()),
            Err(p) => p,
        },
        _ => Probe::Wrong("Health Hy-MT3 tidak cocok.".into()),
    }
}

async fn probe_identity(spec: &ModuleSpec) -> Probe {
    let Some(endpoint) = &spec.endpoint else { return Probe::Down };
    match &spec.identity {
        Identity::None => Probe::Down,
        Identity::Whisper { audio_root } => match http_get(endpoint, "/health", None).await {
            Err(p) => p,
            Ok((200, v)) => {
                let status = v.get("status").and_then(|x| x.as_str());
                let engine = v.get("engine").and_then(|x| x.as_str()).unwrap_or("");
                let model = v.get("model").and_then(|x| x.as_str()).unwrap_or("");
                let root = v.get("audio_root").and_then(|x| x.as_str()).unwrap_or("");
                if status == Some("ok") && matches!(engine, "whisper.cpp" | "faster-whisper" | "fake") && !model.is_empty()
                    && crate::same_path(root, audio_root)
                {
                    Probe::Ready(format!("{engine} · {model}"))
                } else {
                    Probe::Wrong("Port Whisper dipakai proses lain atau folder audio-nya berbeda.".into())
                }
            }
            Ok(_) => Probe::Wrong("Port Whisper menjawab health yang tidak cocok.".into()),
        },
        Identity::Hymt3 { alias } => {
            let health = http_get(endpoint, "/health", None).await;
            let (health_status, _) = match health {
                Err(p) => return p,
                Ok(v) => v,
            };
            let models = http_get(endpoint, "/v1/models", None).await.map(|(status, v)| {
                let found = v.get("data").and_then(|d| d.as_array()).map(|items| {
                    items.iter().any(|item| item.get("id").and_then(|id| id.as_str()) == Some(alias.as_str()))
                }).unwrap_or(false);
                (status, found)
            });
            hymt3_probe(alias, health_status, models)
        }
        Identity::Nllb { model } => match http_get(endpoint, "/health", None).await {
            Err(p) => p,
            Ok((200, v)) => {
                let found = v.get("model").and_then(|x| x.as_str()).unwrap_or("");
                if v.get("status").and_then(|x| x.as_str()) != Some("ok") || found != model {
                    return Probe::Wrong("Port NLLB dipakai proses lain atau modelnya berbeda.".into());
                }
                match http_get(endpoint, "/languages", None).await {
                    Ok((200, langs)) if langs.as_array().map(|a| !a.is_empty()).unwrap_or(false) => {
                        Probe::Ready(format!("Model {} siap", Path::new(model).file_name().and_then(|s| s.to_str()).unwrap_or(model)))
                    }
                    _ => Probe::Wrong("Health NLLB cocok tetapi daftar bahasanya tidak tersedia.".into()),
                }
            }
            Ok(_) => Probe::Wrong("Port NLLB menjawab health yang tidak cocok.".into()),
        },
        Identity::Cloud { version, data_root, token } => match http_get(endpoint, "/health", token.as_ref()).await {
            Err(p) => p,
            Ok((200, v)) => {
                let root = v.get("data_root").and_then(|x| x.as_str()).unwrap_or("");
                if v.get("status").and_then(|x| x.as_str()) != Some("ok")
                    || v.get("module").and_then(|x| x.as_str()) != Some("genvora-cloud")
                    || v.get("version").and_then(|x| x.as_str()) != Some(version.as_str())
                    || v.get("protocol").and_then(|x| x.as_u64()) != Some(1)
                    || !crate::same_path(root, data_root)
                {
                    return Probe::Wrong("Port Cloud dipakai proses lain, versi/protokolnya berbeda, atau folder datanya berbeda.".into());
                }
                match http_get(endpoint, "/v1/capabilities", token.as_ref()).await {
                    Ok((200, caps)) if caps.get("provider").and_then(|x| x.as_str()).map(|s| !s.is_empty()).unwrap_or(false) => {
                        Probe::Ready(format!("v{version} · protokol 1"))
                    }
                    _ => Probe::Wrong("Health Cloud cocok tetapi capabilities protokol 1 tidak tersedia.".into()),
                }
            }
            Ok(_) => Probe::Wrong("Port Cloud menjawab health yang tidak cocok.".into()),
        },
        Identity::Ollama { model } => match http_get(endpoint, "/api/tags", None).await {
            Err(p) => p,
            Ok((200, v)) => {
                let found = v.get("models").and_then(|m| m.as_array()).map(|items| {
                    items.iter().any(|item| item.get("name").and_then(|n| n.as_str()) == Some(model.as_str()))
                }).unwrap_or(false);
                if found {
                    Probe::Ready(format!("Model {model} tersedia"))
                } else {
                    Probe::Wrong(format!("Ollama berjalan tetapi model {model} tidak ditemukan."))
                }
            }
            Ok(_) => Probe::Wrong("Port Ollama menjawab health yang tidak cocok.".into()),
        },
        Identity::LibreTranslate => match http_get(endpoint, "/languages", None).await {
            Err(p) => p,
            Ok((200, v)) if v.as_array().map(|a| !a.is_empty()).unwrap_or(false) => Probe::Ready("LibreTranslate siap".into()),
            Ok(_) => Probe::Wrong("Port LibreTranslate menjawab health yang tidak cocok.".into()),
        },
    }
}

impl Supervisor {
    fn scrub(&self, raw: &str) -> String {
        let mut text = raw.to_string();
        for secret in &self.redactions {
            if !secret.is_empty() {
                text = text.replace(secret, "<disensor>");
            }
        }
        // Header/token yang tidak dikenal persis tetap tidak boleh tampil.
        let mut out = String::with_capacity(text.len());
        for line in text.lines() {
            let lower = line.to_ascii_lowercase();
            if lower.contains("authorization:") {
                let pos = lower.find("authorization:").unwrap();
                out.push_str(&line[..pos]);
                out.push_str("Authorization: <disensor>");
            } else if let Some(pos) = lower.find("bearer ") {
                out.push_str(&line[..pos]);
                out.push_str("Bearer <disensor>");
            } else {
                out.push_str(line);
            }
            out.push('\n');
        }
        if !text.ends_with('\n') {
            out.pop();
        }
        out
    }

    async fn status_of(&self, module: &ModuleRuntime, active_work: ActiveWork) -> ModuleStatus {
        let runtime = module.state.read().await;
        let transitioning = matches!(runtime.state, ModuleState::Starting | ModuleState::Stopping);
        let can_start = module.spec.control == ModuleControl::Managed
            && module.spec.command.is_some()
            && runtime.pid.is_none()
            && matches!(runtime.state, ModuleState::Stopped | ModuleState::Failed);
        let can_stop = module.spec.control == ModuleControl::Managed
            && runtime.pid.is_some()
            && matches!(runtime.state, ModuleState::Ready | ModuleState::Starting | ModuleState::Failed);
        let can_restart = module.spec.control == ModuleControl::Managed
            && runtime.pid.is_some()
            && matches!(runtime.state, ModuleState::Ready | ModuleState::Failed);
        ModuleStatus {
            id: module.spec.id.as_str().into(),
            name: module.spec.name.clone(),
            control: module.spec.control,
            state: runtime.state,
            ready: runtime.ready,
            endpoint: module.spec.endpoint.as_ref().map(|e| e.display()),
            detail: runtime.detail.clone(),
            started_at: runtime.started_at,
            starting_for_secs: if runtime.state == ModuleState::Starting {
                runtime.transition_started.map(|t| t.elapsed().as_secs())
            } else {
                None
            },
            pid: runtime.pid,
            active_work,
            can_start: can_start && !transitioning,
            can_stop: can_stop && !transitioning,
            can_restart: can_restart && !transitioning,
            reason: runtime.reason.clone(),
        }
    }

    pub async fn statuses(&self, active: &HashMap<ModuleId, ActiveWork>) -> ModulesResponse {
        let mut handles = Vec::new();
        // Refresh tidak memakai Arc<Supervisor> agar status tetap dapat
        // dipanggil dari state aplikasi tanpa siklus kepemilikan.
        for module in &self.modules {
            let module = module.clone();
            handles.push(tokio::spawn(async move {
                // Isi refresh dijalankan lewat helper statis di bawah.
                refresh_module(&module).await;
            }));
        }
        for handle in handles {
            let _ = handle.await;
        }
        let mut modules = Vec::new();
        for module in &self.modules {
            modules.push(self.status_of(module, active.get(&module.spec.id).copied().unwrap_or_default()).await);
        }
        ModulesResponse { supervisor_active: self.active, modules }
    }

    pub async fn status(&self, id: ModuleId, active_work: ActiveWork) -> Option<ModuleStatus> {
        let module = self.by_id.get(&id)?;
        refresh_module(module).await;
        Some(self.status_of(module, active_work).await)
    }

    /// Potret (id, PID) tanpa health probe, untuk monitoring resource:
    /// hanya modul yang dikelola supervisor; status-only tidak pernah
    /// diberi PID proses asing.
    pub async fn pid_snapshot(&self) -> Vec<(String, Option<u32>)> {
        let mut out = Vec::with_capacity(self.modules.len());
        for module in &self.modules {
            let pid = if module.spec.control == ModuleControl::Managed {
                module.state.read().await.pid
            } else {
                None
            };
            out.push((module.spec.id.as_str().to_string(), pid));
        }
        out
    }

    pub fn logs(&self, id: ModuleId, limit: usize) -> Result<Vec<String>, ModuleActionError> {
        let Some(module) = self.by_id.get(&id) else {
            return Err(ModuleActionError { status: 404, message: "Modul tidak dikenal.".into(), module: None });
        };
        if module.spec.control != ModuleControl::Managed {
            return Err(ModuleActionError::conflict("Log hanya tersedia untuk modul yang dikelola supervisor.", None));
        }
        Ok(module.logs.lock().unwrap_or_else(|p| p.into_inner()).tail(limit.clamp(1, LOG_MAX_LINES)))
    }
}

async fn refresh_module(module: &Arc<ModuleRuntime>) {
    if module.operation.try_lock().is_ok() {
        let mut child = module.child.lock().await;
        if let Some(process) = child.as_mut() {
            if let Ok(Some(status)) = process.try_wait() {
                *child = None;
                let mut runtime = module.state.write().await;
                if matches!(runtime.state, ModuleState::Ready | ModuleState::Starting) {
                    runtime.state = ModuleState::Failed;
                    runtime.ready = false;
                    runtime.pid = None;
                    runtime.transition_started = None;
                    runtime.detail = module.spec.detail.clone();
                    runtime.reason = Some(format!("Proses modul berhenti sendiri ({status}). Lihat log lalu nyalakan lagi."));
                }
            }
        }
    }
    let (state, pid) = {
        let runtime = module.state.read().await;
        (runtime.state, runtime.pid)
    };
    if pid.is_some() || matches!(state, ModuleState::Starting | ModuleState::Stopping | ModuleState::NotConfigured) {
        return;
    }
    if module.spec.endpoint.is_none() || matches!(module.spec.identity, Identity::None) {
        return;
    }
    match probe_identity(&module.spec).await {
        Probe::Ready(detail) => {
            let mut runtime = module.state.write().await;
            if runtime.pid.is_none() && !matches!(runtime.state, ModuleState::Starting | ModuleState::Stopping) {
                runtime.state = if module.spec.control == ModuleControl::Managed { ModuleState::External } else { ModuleState::Ready };
                runtime.ready = true;
                runtime.detail = detail;
                runtime.reason = if module.spec.control == ModuleControl::Managed {
                    Some("Proses ini dimulai dari terminal lama, jadi panel tidak bisa mematikannya. Tutup terminal itu sekali, lalu nyalakan dari panel.".into())
                } else {
                    module.spec.unavailable_reason.clone()
                };
            }
        }
        Probe::Loading(detail) => {
            let mut runtime = module.state.write().await;
            if runtime.pid.is_none() && !matches!(runtime.state, ModuleState::Starting | ModuleState::Stopping) {
                runtime.state = ModuleState::External;
                runtime.ready = false;
                runtime.detail = detail;
                runtime.reason = Some("Proses dari luar GenVora masih memuat model; panel tidak mengelolanya.".into());
            }
        }
        Probe::Wrong(reason) | Probe::Unreachable(reason) => {
            let mut runtime = module.state.write().await;
            if runtime.pid.is_none() && !matches!(runtime.state, ModuleState::Starting | ModuleState::Stopping) {
                runtime.state = ModuleState::Conflict;
                runtime.ready = false;
                runtime.detail = module.spec.detail.clone();
                runtime.reason = Some(format!("{reason} GenVora tidak mematikan proses asing."));
            }
        }
        Probe::Down => {
            let mut runtime = module.state.write().await;
            if runtime.pid.is_none() && !matches!(runtime.state, ModuleState::Starting | ModuleState::Stopping) {
                runtime.ready = false;
                runtime.detail = module.spec.detail.clone();
                if let Some(unavailable) = module.spec.unavailable_state {
                    runtime.state = unavailable;
                    runtime.reason = module.spec.unavailable_reason.clone();
                } else if module.spec.control == ModuleControl::Managed {
                    if runtime.state != ModuleState::Failed {
                        runtime.state = ModuleState::Stopped;
                        runtime.reason = Some("Dimatikan dari panel untuk sesi ini.".into());
                    }
                } else {
                    runtime.state = ModuleState::Stopped;
                    runtime.reason = module.spec.unavailable_reason.clone();
                }
            }
        }
    }
}

fn signal_group(pid: u32, kill: bool) {
    #[cfg(unix)]
    unsafe {
        let signal = if kill { libc::SIGKILL } else { libc::SIGTERM };
        let _ = libc::kill(-(pid as i32), signal);
    }
    #[cfg(not(unix))]
    let _ = (pid, kill);
}

impl Supervisor {
    fn spawn_log_reader<R>(&self, module: &Arc<ModuleRuntime>, reader: R)
    where
        R: tokio::io::AsyncRead + Unpin + Send + 'static,
    {
        let logs = module.logs.clone();
        let redactions = self.redactions.clone();
        tokio::spawn(async move {
            let mut reader = reader;
            let mut chunk = [0u8; 4096];
            let mut current: Vec<u8> = Vec::new();
            let mut discarding = false;
            loop {
                match reader.read(&mut chunk).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        for byte in &chunk[..n] {
                            if *byte == b'\n' {
                                if !discarding {
                                    let raw = String::from_utf8_lossy(&current).trim_end_matches('\r').to_string();
                                    let mut text = raw;
                                    for secret in &redactions {
                                        if !secret.is_empty() {
                                            text = text.replace(secret, "<disensor>");
                                        }
                                    }
                                    let lower = text.to_ascii_lowercase();
                                    if let Some(pos) = lower.find("authorization:") {
                                        text = format!("{}Authorization: <disensor>", &text[..pos]);
                                    } else if let Some(pos) = lower.find("bearer ") {
                                        text = format!("{}Bearer <disensor>", &text[..pos]);
                                    }
                                    logs.lock().unwrap_or_else(|p| p.into_inner()).push(text);
                                }
                                current.clear();
                                discarding = false;
                            } else if !discarding {
                                if current.len() < 8192 {
                                    current.push(*byte);
                                } else {
                                    discarding = true;
                                    current.clear();
                                }
                            }
                        }
                    }
                }
            }
            if !current.is_empty() && !discarding {
                let raw = String::from_utf8_lossy(&current).to_string();
                let mut text = raw;
                for secret in &redactions {
                    if !secret.is_empty() {
                        text = text.replace(secret, "<disensor>");
                    }
                }
                logs.lock().unwrap_or_else(|p| p.into_inner()).push(text);
            }
        });
    }

    async fn child_exit(module: &ModuleRuntime) -> Option<std::process::ExitStatus> {
        let mut child = module.child.lock().await;
        let process = child.as_mut()?;
        match process.try_wait() {
            Ok(Some(status)) => {
                *child = None;
                Some(status)
            }
            _ => None,
        }
    }

    async fn wait_reaped(module: &ModuleRuntime, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        loop {
            if Self::child_exit(module).await.is_some() {
                return true;
            }
            let has_child = module.child.lock().await.is_some();
            if !has_child {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn set_failed(&self, module: &ModuleRuntime, reason: String, active_work: ActiveWork) -> ModuleStatus {
        let has_child = module.child.lock().await.is_some();
        {
            let mut runtime = module.state.write().await;
            runtime.state = ModuleState::Failed;
            runtime.ready = false;
            runtime.detail = module.spec.detail.clone();
            runtime.reason = Some(self.scrub(&reason));
            runtime.transition_started = None;
            if !has_child {
                runtime.pid = None;
            }
        }
        self.status_of(module, active_work).await
    }

    async fn kill_owned_and_verify_down(&self, module: &ModuleRuntime) -> Result<(), String> {
        let pid = module.state.read().await.pid;
        if let Some(pid) = pid {
            signal_group(pid, false);
            if !Self::wait_reaped(module, Duration::from_secs(2)).await {
                signal_group(pid, true);
                if !Self::wait_reaped(module, Duration::from_secs(5)).await {
                    return Err("Proses modul tidak dapat dihentikan dalam batas waktu.".into());
                }
            }
        } else if !Self::wait_reaped(module, Duration::from_secs(1)).await {
            return Err("Proses modul tidak dapat dihentikan dalam batas waktu.".into());
        }
        match probe_identity(&module.spec).await {
            Probe::Down => Ok(()),
            Probe::Ready(_) | Probe::Loading(_) => Err("Proses milik GenVora berhenti, tetapi port masih menjawab health modul yang sama.".into()),
            Probe::Wrong(reason) | Probe::Unreachable(reason) => Err(format!("Proses milik GenVora berhenti, tetapi port belum terbukti mati: {reason}")),
        }
    }

    fn spawn_monitor(self: &Arc<Self>, module: Arc<ModuleRuntime>, generation: u64) {
        let supervisor = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(250)).await;
                let (state, current_generation, pid) = {
                    let runtime = module.state.read().await;
                    (runtime.state, runtime.generation, runtime.pid)
                };
                if current_generation != generation || pid.is_none() {
                    return;
                }
                if matches!(state, ModuleState::Starting | ModuleState::Stopping) {
                    continue;
                }
                if state != ModuleState::Ready {
                    return;
                }
                if let Some(status) = Self::child_exit(&module).await {
                    // Jangan mengubah PID/status di tengah stop/restart: operasi
                    // itu yang membuktikan port mati dan menetapkan status akhir.
                    let Ok(_guard) = module.operation.try_lock() else { return };
                    let probe = probe_identity(&module.spec).await;
                    let mut runtime = module.state.write().await;
                    if runtime.generation != generation {
                        return;
                    }
                    runtime.ready = false;
                    runtime.pid = None;
                    runtime.transition_started = None;
                    runtime.detail = module.spec.detail.clone();
                    match probe {
                        Probe::Down => {
                            runtime.state = ModuleState::Failed;
                            runtime.reason = Some(format!("Proses modul berhenti sendiri ({status}); port dan health sudah tidak menjawab. Lihat log lalu nyalakan lagi."));
                        }
                        Probe::Ready(_) | Probe::Loading(_) => {
                            runtime.state = ModuleState::External;
                            runtime.ready = matches!(probe, Probe::Ready(_));
                            runtime.reason = Some("Proses milik GenVora berhenti, tetapi port kini dijawab proses dari luar GenVora; panel tidak mematikannya.".into());
                        }
                        Probe::Wrong(reason) | Probe::Unreachable(reason) => {
                            runtime.state = ModuleState::Conflict;
                            runtime.reason = Some(format!("Proses milik GenVora berhenti sendiri ({status}), tetapi port belum bebas: {reason}"));
                        }
                    }
                    drop(runtime);
                    let _ = supervisor;
                    return;
                }
            }
        });
    }

    async fn start_locked(self: &Arc<Self>, module: &Arc<ModuleRuntime>, active_work: ActiveWork) -> Result<ModuleStatus, ModuleActionError> {
        if module.spec.control != ModuleControl::Managed {
            let status = self.status_of(module, active_work).await;
            return Err(ModuleActionError::conflict(
                status.reason.clone().unwrap_or_else(|| "Modul ini hanya status dan tidak dikontrol panel.".into()),
                Some(status),
            ));
        }
        let Some(command_spec) = module.spec.command.clone() else {
            refresh_module(module).await;
            let status = self.status_of(module, active_work).await;
            return Err(ModuleActionError::conflict(
                status.reason.clone().unwrap_or_else(|| "Prasyarat modul belum siap.".into()),
                Some(status),
            ));
        };
        // Proses milik sendiri yang gagal/tidak sehat harus dibersihkan dulu;
        // jangan pernah mengosongkan PID-nya lalu men-spawn salinan kedua.
        {
            let (state, pid) = {
                let runtime = module.state.read().await;
                (runtime.state, runtime.pid)
            };
            if pid.is_some() && state != ModuleState::Ready {
                if let Err(e) = self.kill_owned_and_verify_down(module).await {
                    let status = self.set_failed(module, e, active_work).await;
                    return Err(ModuleActionError::failed("Proses modul lama belum dapat dibersihkan.", Some(status)));
                }
                let mut runtime = module.state.write().await;
                runtime.state = ModuleState::Stopped;
                runtime.ready = false;
                runtime.pid = None;
                runtime.started_at = None;
                runtime.transition_started = None;
            }
        }
        // Idempoten hanya bila proses milik sendiri benar-benar sehat.
        {
            let runtime = module.state.read().await;
            if runtime.state == ModuleState::Ready && runtime.pid.is_some() {
                drop(runtime);
                if Self::child_exit(module).await.is_none() {
                    if let Probe::Ready(detail) = probe_identity(&module.spec).await {
                        let mut runtime = module.state.write().await;
                        runtime.detail = detail;
                        runtime.ready = true;
                        runtime.reason = None;
                        drop(runtime);
                        return Ok(self.status_of(module, active_work).await);
                    }
                }
                let status = self.set_failed(module, "Proses modul tidak lagi sehat; nyalakan ulang diperlukan.".into(), active_work).await;
                return Err(ModuleActionError::failed("Proses modul tidak lagi sehat.", Some(status)));
            }
        }
        match probe_identity(&module.spec).await {
            Probe::Ready(detail) => {
                {
                    let mut runtime = module.state.write().await;
                    runtime.state = ModuleState::External;
                    runtime.ready = true;
                    runtime.detail = detail;
                    runtime.pid = None;
                    runtime.reason = Some("Proses ini dimulai dari terminal lama, jadi panel tidak bisa mematikannya. Tutup terminal itu sekali, lalu nyalakan dari panel.".into());
                }
                let status = self.status_of(module, active_work).await;
                return Err(ModuleActionError::conflict("Modul sudah jalan dari luar GenVora; supervisor tidak men-spawn salinan kedua.", Some(status)));
            }
            Probe::Loading(detail) => {
                {
                    let mut runtime = module.state.write().await;
                    runtime.state = ModuleState::External;
                    runtime.ready = false;
                    runtime.detail = detail;
                    runtime.pid = None;
                    runtime.reason = Some("Proses dari luar GenVora masih memuat model; panel tidak mengelolanya.".into());
                }
                let status = self.status_of(module, active_work).await;
                return Err(ModuleActionError::conflict("Modul sedang dimuat dari luar GenVora; supervisor tidak men-spawn salinan kedua.", Some(status)));
            }
            Probe::Wrong(reason) | Probe::Unreachable(reason) => {
                {
                    let mut runtime = module.state.write().await;
                    runtime.state = ModuleState::Conflict;
                    runtime.ready = false;
                    runtime.detail = module.spec.detail.clone();
                    runtime.pid = None;
                    runtime.reason = Some(format!("{reason} GenVora tidak mematikan proses asing."));
                }
                let status = self.status_of(module, active_work).await;
                return Err(ModuleActionError::conflict("Port modul bentrok; proses asing tidak dimatikan.", Some(status)));
            }
            Probe::Down => {}
        }

        let generation = {
            let mut runtime = module.state.write().await;
            runtime.generation += 1;
            runtime.state = ModuleState::Starting;
            runtime.ready = false;
            runtime.detail = module.spec.detail.clone();
            runtime.reason = None;
            runtime.pid = None;
            runtime.started_at = Some(now_secs());
            runtime.transition_started = Some(Instant::now());
            runtime.generation
        };
        module.logs.lock().unwrap_or_else(|p| p.into_inner()).push("[supervisor] menyalakan modul dari allowlist".into());

        let mut command = Command::new(&command_spec.program);
        command
            .args(&command_spec.args)
            .current_dir(&command_spec.cwd)
            .env_clear()
            .envs(command_spec.env.iter().cloned())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(false);
        #[cfg(unix)]
        {
            command.process_group(0);
            let parent_pid = std::process::id() as i32;
            unsafe {
                command.pre_exec(move || {
                    if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    if libc::getppid() != parent_pid {
                        libc::raise(libc::SIGTERM);
                    }
                    Ok(())
                });
            }
        }
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(e) => {
                let status = self.set_failed(module, format!("Gagal menjalankan modul: {}", self.scrub(&e.to_string())), active_work).await;
                return Err(ModuleActionError::failed("Gagal menjalankan modul. Lihat log panel.", Some(status)));
            }
        };
        let pid = child.id().unwrap_or(0);
        if let Some(stdout) = child.stdout.take() {
            self.spawn_log_reader(module, stdout);
        }
        if let Some(stderr) = child.stderr.take() {
            self.spawn_log_reader(module, stderr);
        }
        *module.child.lock().await = Some(child);
        {
            let mut runtime = module.state.write().await;
            runtime.pid = Some(pid);
        }

        let deadline = Instant::now() + module.spec.startup_timeout;
        let mut wrong_since: Option<Instant> = None;
        loop {
            if let Some(exit) = Self::child_exit(module).await {
                let probe = probe_identity(&module.spec).await;
                let probe_ready = matches!(probe, Probe::Ready(_));
                let (state, reason) = match probe {
                    Probe::Down => (ModuleState::Failed, format!("Proses modul berhenti sebelum siap ({exit}); port dan health tidak menjawab. Lihat log.")),
                    Probe::Ready(_) | Probe::Loading(_) => (ModuleState::External, "Proses milik GenVora berhenti, tetapi port dijawab proses dari luar GenVora; panel tidak mematikannya.".into()),
                    Probe::Wrong(reason) | Probe::Unreachable(reason) => (ModuleState::Conflict, format!("Proses modul berhenti sebelum siap ({exit}) dan port bentrok: {reason}")),
                };
                {
                    let mut runtime = module.state.write().await;
                    runtime.state = state;
                    runtime.ready = state == ModuleState::External && probe_ready;
                    runtime.pid = None;
                    runtime.transition_started = None;
                    runtime.detail = module.spec.detail.clone();
                    runtime.reason = Some(self.scrub(&reason));
                }
                let status = self.status_of(module, active_work).await;
                return Err(ModuleActionError::failed("Modul gagal menyala. Lihat status dan log panel.", Some(status)));
            }
            match probe_identity(&module.spec).await {
                Probe::Ready(detail) => {
                    {
                        let mut runtime = module.state.write().await;
                        runtime.state = ModuleState::Ready;
                        runtime.ready = true;
                        runtime.detail = detail;
                        runtime.reason = None;
                        runtime.transition_started = None;
                    }
                    self.spawn_monitor(module.clone(), generation);
                    return Ok(self.status_of(module, active_work).await);
                }
                Probe::Loading(detail) => {
                    wrong_since = None;
                    let mut runtime = module.state.write().await;
                    runtime.detail = detail;
                }
                Probe::Down => {
                    wrong_since = None;
                }
                Probe::Wrong(reason) | Probe::Unreachable(reason) => {
                    let since = *wrong_since.get_or_insert_with(Instant::now);
                    if since.elapsed() >= Duration::from_secs(1) {
                        let _ = self.kill_owned_and_verify_down(module).await;
                        let status = self.set_failed(module, format!("Health identitas modul tidak cocok: {reason}"), active_work).await;
                        return Err(ModuleActionError::failed("Modul gagal menyala karena health identitas tidak cocok.", Some(status)));
                    }
                }
            }
            if Instant::now() >= deadline {
                let cleanup = self.kill_owned_and_verify_down(module).await;
                let reason = match cleanup {
                    Ok(()) => format!("Modul tidak siap dalam {} detik; proses milik GenVora dihentikan dan port terbukti mati. Lihat log.", module.spec.startup_timeout.as_secs()),
                    Err(e) => format!("Modul tidak siap dalam {} detik dan cleanup gagal: {e}", module.spec.startup_timeout.as_secs()),
                };
                let status = self.set_failed(module, reason, active_work).await;
                return Err(ModuleActionError::failed("Modul gagal menyala dalam batas waktu.", Some(status)));
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    }

    async fn stop_locked(&self, module: &Arc<ModuleRuntime>, active_work: ActiveWork) -> Result<ModuleStatus, ModuleActionError> {
        if module.spec.control != ModuleControl::Managed {
            refresh_module(module).await;
            let status = self.status_of(module, active_work).await;
            return Err(ModuleActionError::conflict(
                status.reason.clone().unwrap_or_else(|| "Modul ini hanya status dan tidak dikontrol panel.".into()),
                Some(status),
            ));
        }
        let (state, pid) = {
            let runtime = module.state.read().await;
            (runtime.state, runtime.pid)
        };
        if pid.is_none() {
            refresh_module(module).await;
            let status = self.status_of(module, active_work).await;
            if status.state == ModuleState::Stopped {
                return Ok(status);
            }
            return Err(ModuleActionError::conflict(
                status.reason.clone().unwrap_or_else(|| "Modul tidak dimiliki supervisor, jadi tidak dapat dimatikan dari panel.".into()),
                Some(status),
            ));
        }
        let pid = pid.unwrap();
        {
            let mut runtime = module.state.write().await;
            runtime.state = ModuleState::Stopping;
            runtime.ready = false;
            runtime.reason = None;
            runtime.transition_started = Some(Instant::now());
        }
        module.logs.lock().unwrap_or_else(|p| p.into_inner()).push("[supervisor] mematikan grup proses modul".into());
        signal_group(pid, false);
        if !Self::wait_reaped(module, module.spec.stop_timeout).await {
            signal_group(pid, true);
            if !Self::wait_reaped(module, Duration::from_secs(5)).await {
                let status = self.set_failed(module, "Proses modul tidak berhenti sesudah SIGTERM dan SIGKILL; status tidak diklaim Mati.".into(), active_work).await;
                return Err(ModuleActionError::failed("Gagal mematikan modul; prosesnya masih dianggap hidup.", Some(status)));
            }
        }
        match probe_identity(&module.spec).await {
            Probe::Down => {
                {
                    let mut runtime = module.state.write().await;
                    runtime.state = ModuleState::Stopped;
                    runtime.ready = false;
                    runtime.pid = None;
                    runtime.started_at = None;
                    runtime.transition_started = None;
                    runtime.detail = module.spec.detail.clone();
                    runtime.reason = Some("Dimatikan dari panel untuk sesi ini; proses, port, dan health terbukti mati.".into());
                    let _ = state;
                }
                Ok(self.status_of(module, active_work).await)
            }
            Probe::Ready(_) | Probe::Loading(_) => {
                {
                    let mut runtime = module.state.write().await;
                    runtime.pid = None;
                }
                let status = self.set_failed(module, "Proses milik GenVora berhenti, tetapi port masih menjawab health modul; status tidak diklaim Mati.".into(), active_work).await;
                Err(ModuleActionError::failed("Port modul masih menjawab sesudah proses berhenti.", Some(status)))
            }
            Probe::Wrong(reason) | Probe::Unreachable(reason) => {
                {
                    let mut runtime = module.state.write().await;
                    runtime.pid = None;
                }
                let status = self.set_failed(module, format!("Proses milik GenVora berhenti, tetapi port belum terbukti mati: {reason}"), active_work).await;
                Err(ModuleActionError::failed("Port modul belum terbukti mati.", Some(status)))
            }
        }
    }

    pub async fn start(self: &Arc<Self>, id: ModuleId, active_work: ActiveWork) -> Result<ModuleStatus, ModuleActionError> {
        let Some(module) = self.by_id.get(&id).cloned() else {
            return Err(ModuleActionError { status: 404, message: "Modul tidak dikenal.".into(), module: None });
        };
        let Ok(_guard) = module.operation.try_lock() else {
            let status = self.status_of(&module, active_work).await;
            return Err(ModuleActionError::conflict("Modul sedang berubah keadaan; tunggu transisi selesai.", Some(status)));
        };
        self.start_locked(&module, active_work).await
    }

    pub async fn stop(self: &Arc<Self>, id: ModuleId, active_work: ActiveWork) -> Result<ModuleStatus, ModuleActionError> {
        let Some(module) = self.by_id.get(&id).cloned() else {
            return Err(ModuleActionError { status: 404, message: "Modul tidak dikenal.".into(), module: None });
        };
        let Ok(_guard) = module.operation.try_lock() else {
            let status = self.status_of(&module, active_work).await;
            return Err(ModuleActionError::conflict("Modul sedang berubah keadaan; tunggu transisi selesai.", Some(status)));
        };
        self.stop_locked(&module, active_work).await
    }

    pub async fn restart(self: &Arc<Self>, id: ModuleId, active_work: ActiveWork) -> Result<ModuleStatus, ModuleActionError> {
        let Some(module) = self.by_id.get(&id).cloned() else {
            return Err(ModuleActionError { status: 404, message: "Modul tidak dikenal.".into(), module: None });
        };
        let Ok(_guard) = module.operation.try_lock() else {
            let status = self.status_of(&module, active_work).await;
            return Err(ModuleActionError::conflict("Modul sedang berubah keadaan; tunggu transisi selesai.", Some(status)));
        };
        let old_pid = module.state.read().await.pid;
        if old_pid.is_some() {
            self.stop_locked(&module, active_work).await?;
        }
        let status = self.start_locked(&module, active_work).await?;
        if let Some(old_pid) = old_pid {
            if status.pid == Some(old_pid) {
                let failed = self.set_failed(&module, "Restart tidak membuktikan PID baru.".into(), active_work).await;
                return Err(ModuleActionError::failed("Restart tidak membuktikan PID baru.", Some(failed)));
            }
        }
        Ok(status)
    }

    pub async fn start_all(self: &Arc<Self>, active: &HashMap<ModuleId, ActiveWork>) -> ModulesResponse {
        let mut handles = Vec::new();
        for module in &self.modules {
            if module.spec.control != ModuleControl::Managed || module.spec.command.is_none() {
                continue;
            }
            let supervisor = self.clone();
            let id = module.spec.id;
            let work = active.get(&id).copied().unwrap_or_default();
            handles.push(tokio::spawn(async move {
                let _ = supervisor.start(id, work).await;
            }));
        }
        for handle in handles {
            let _ = handle.await;
        }
        self.statuses(active).await
    }

    pub fn start_all_background(self: &Arc<Self>) {
        if !self.active {
            return;
        }
        let supervisor = self.clone();
        tokio::spawn(async move {
            let _ = supervisor.start_all(&HashMap::new()).await;
        });
    }

    pub async fn shutdown(self: &Arc<Self>) {
        if !self.active {
            return;
        }
        let mut handles = Vec::new();
        for module in &self.modules {
            if module.spec.control != ModuleControl::Managed {
                continue;
            }
            let supervisor = self.clone();
            let module = module.clone();
            handles.push(tokio::spawn(async move {
                let _guard = module.operation.lock().await;
                if module.state.read().await.pid.is_some() {
                    let _ = supervisor.stop_locked(&module, ActiveWork::default()).await;
                }
            }));
        }
        for handle in handles {
            let _ = handle.await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hymt3_loading_phase_is_not_wrong_identity() {
        // llama-server asli selama model dimuat: health dan models belum 200.
        assert!(matches!(hymt3_probe("hy-mt3", 503, Ok((503, false))), Probe::Loading(_)));
        assert!(matches!(hymt3_probe("hy-mt3", 503, Ok((200, true))), Probe::Loading(_)));
        assert!(matches!(hymt3_probe("hy-mt3", 503, Err(Probe::Down)), Probe::Loading(_)));
        // Health beralih siap sesaat sebelum daftar model.
        assert!(matches!(hymt3_probe("hy-mt3", 200, Ok((503, false))), Probe::Loading(_)));
    }

    #[test]
    fn hymt3_ready_and_wrong_identity_stay_strict() {
        assert!(matches!(hymt3_probe("hy-mt3", 200, Ok((200, true))), Probe::Ready(_)));
        // Alias berbeda tetap ditolak, termasuk sesudah fase loading.
        assert!(matches!(hymt3_probe("hy-mt3", 200, Ok((200, false))), Probe::Wrong(_)));
        assert!(matches!(hymt3_probe("hy-mt3", 503, Ok((200, false))), Probe::Wrong(_)));
        // Health status lain dan daftar model rusak sesudah siap tetap salah.
        assert!(matches!(hymt3_probe("hy-mt3", 404, Ok((200, true))), Probe::Wrong(_)));
        assert!(matches!(hymt3_probe("hy-mt3", 200, Ok((404, false))), Probe::Wrong(_)));
        assert!(matches!(hymt3_probe("hy-mt3", 200, Err(Probe::Down)), Probe::Wrong(_)));
    }
}
