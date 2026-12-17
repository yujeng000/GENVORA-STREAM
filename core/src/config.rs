//! Konfigurasi dari environment variable. Lihat `.env.example`.
use std::{net::SocketAddr, path::PathBuf};

/// Rahasia (mis. API key). `Debug` tidak pernah menampilkan isinya, sehingga aman bila Config dicatat.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(v: impl Into<String>) -> Self {
        Secret(v.into())
    }
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl From<&str> for Secret {
    fn from(v: &str) -> Self {
        Secret(v.into())
    }
}

impl From<String> for Secret {
    fn from(v: String) -> Self {
        Secret(v)
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(***)")
    }
}

/// Id provider terjemahan yang dikenal (v0.6: tidak ada provider baru).
pub const TRANSLATION_IDS: [&str; 5] = ["hymt3", "nllb", "ollama", "libretranslate", "mock"];

/// Konfigurasi satu provider terjemahan dalam rantai.
#[derive(Clone, Debug)]
pub struct TranslationProviderConfig {
    pub id: String,
    pub url: Option<String>,
    pub api_key: Option<Secret>,
    pub model: Option<String>,
    pub timeout_secs: u64,
    pub allow_remote: bool,
    /// Awalan variabel env asalnya, agar pesan error menyebut variabel yang benar
    /// (`GENVORA_TRANSLATION` untuk env tunggal lama, `GENVORA_TRANSLATION_HYMT3` untuk rantai).
    pub env_prefix: String,
}

impl TranslationProviderConfig {
    pub fn new(id: &str) -> Self {
        Self { id: id.into(), url: None, api_key: None, model: None, timeout_secs: 30, allow_remote: false, env_prefix: "GENVORA_TRANSLATION".into() }
    }
}

/// Konfigurasi terjemahan. Bentuk tunggal lama (v0.4) dan rantai terurut v0.6
/// (`providers`) saling eksklusif; kosong keduanya = tidak dikonfigurasi.
#[derive(Clone, Debug)]
pub struct TranslationConfig {
    /// `hymt3`, `nllb`, `ollama`, `libretranslate`, atau `mock` (khusus pengujian).
    pub provider: Option<String>,
    pub url: Option<String>,
    pub api_key: Option<Secret>,
    /// Nama model (wajib untuk `ollama`; opsional untuk `hymt3`).
    pub model: Option<String>,
    pub timeout_secs: u64,
    /// Izinkan provider di host non-loopback (teks transkrip dikirim lewat jaringan).
    pub allow_remote: bool,
    /// Rantai terurut dari `GENVORA_TRANSLATION_PROVIDERS` (utama lebih dulu).
    pub providers: Vec<TranslationProviderConfig>,
    /// Retry per panggilan khusus galat `Unavailable` (0..=3, bawaan 1).
    pub retries: u32,
}

impl Default for TranslationConfig {
    fn default() -> Self {
        Self { provider: None, url: None, api_key: None, model: None, timeout_secs: 30, allow_remote: false, providers: vec![], retries: 1 }
    }
}

impl TranslationConfig {
    /// Rantai efektif tervalidasi: env tunggal lama menjadi rantai satu provider
    /// dengan nilai persis sama. Konflik, id asing/ganda, dan mock campur nyata ditolak.
    pub fn resolved(&self) -> Result<Vec<TranslationProviderConfig>, String> {
        if self.provider.is_some() && !self.providers.is_empty() {
            return Err("GENVORA_TRANSLATION_PROVIDER dan GENVORA_TRANSLATION_PROVIDERS tidak boleh diisi bersamaan; pilih satu".into());
        }
        let mut chain = if !self.providers.is_empty() {
            self.providers.clone()
        } else {
            match &self.provider {
                None => vec![],
                Some(id) => vec![TranslationProviderConfig {
                    id: id.clone(),
                    url: self.url.clone(),
                    api_key: self.api_key.clone(),
                    model: self.model.clone(),
                    timeout_secs: self.timeout_secs,
                    allow_remote: self.allow_remote,
                    env_prefix: "GENVORA_TRANSLATION".into(),
                }],
            }
        };
        for c in &mut chain {
            c.id = c.id.trim().to_ascii_lowercase();
            c.timeout_secs = c.timeout_secs.clamp(1, 300);
        }
        validate_ids(&chain.iter().map(|c| c.id.clone()).collect::<Vec<_>>(), &TRANSLATION_IDS, "GENVORA_TRANSLATION_PROVIDER(S)", "hymt3, nllb, ollama, libretranslate; mock hanya untuk pengujian")?;
        Ok(chain)
    }
}

fn validate_ids(ids: &[String], known: &[&str], var: &str, choices: &str) -> Result<(), String> {
    let mut seen = std::collections::HashSet::new();
    for id in ids {
        if id.is_empty() {
            return Err(format!("{var} memuat id provider kosong"));
        }
        if !known.contains(&id.as_str()) {
            return Err(format!("{var} tidak dikenal: {id:?} (pilihan: {choices})"));
        }
        if !seen.insert(id) {
            return Err(format!("{var} memuat provider ganda: {id:?}"));
        }
    }
    if ids.len() > 1 && ids.iter().any(|i| i == "mock") {
        return Err(format!("{var}: mock (tiruan) tidak boleh dicampur dengan provider nyata dalam satu rantai"));
    }
    Ok(())
}

// ---------- pembacaan env rantai provider (murni, dapat diuji tanpa env proses) ----------

/// Pengambil variabel mentah: `None` = tidak diset sama sekali.
pub type EnvGetter<'a> = &'a dyn Fn(&str) -> Option<String>;

fn env_get(get: EnvGetter, k: &str) -> Option<String> {
    get(k).filter(|v| !v.trim().is_empty())
}
fn env_flag(get: EnvGetter, k: &str) -> Option<bool> {
    env_get(get, k).map(|v| v.trim() == "1" || v.trim().eq_ignore_ascii_case("true"))
}
fn env_num(get: EnvGetter, k: &str) -> Result<Option<u64>, String> {
    env_get(get, k).map(|v| v.trim().parse::<u64>().map_err(|_| format!("{k} harus angka"))).transpose()
}

/// Daftar id terurut dari `*_PROVIDERS`. Kosong di tengah, asing, ganda, dan
/// mock campur nyata semuanya gagal cepat.
fn parse_chain_ids(raw: &str, var: &str, known: &[&str], choices: &str) -> Result<Vec<String>, String> {
    let ids: Vec<String> = raw.split(',').map(|s| s.trim().to_ascii_lowercase()).collect();
    validate_ids(&ids, known, var, choices)?;
    Ok(ids)
}

fn reject_per_provider_vars(get: EnvGetter, base: &str, known: &[&str], fields: &[&str]) -> Result<(), String> {
    reject_unselected_vars(get, base, known, fields, &[])
}

fn reject_unselected_vars(get: EnvGetter, base: &str, known: &[&str], fields: &[&str], selected: &[String]) -> Result<(), String> {
    for id in known.iter().filter(|id| !selected.iter().any(|s| s == *id)) {
        for f in fields {
            let var = format!("{base}_{}_{f}", id.to_ascii_uppercase());
            if env_get(get, &var).is_some() {
                return Err(format!("{var} hanya berlaku bila {id} ada di {base}_PROVIDERS"));
            }
        }
    }
    Ok(())
}

/// Jeda basis retry provider (digandakan tiap retry), 0..=10 detik.
pub fn provider_retry_backoff_ms(get: EnvGetter) -> Result<u64, String> {
    Ok(env_num(get, "GENVORA_PROVIDER_RETRY_BACKOFF_MS")?.unwrap_or(1000).clamp(0, 10_000))
}

/// Variabel `GENVORA_TTS_*` dari versi sebelum v0.12.0. Fiturnya sudah
/// dihapus; variabel lama diabaikan sepenuhnya (termasuk yang dulu invalid,
/// konflik, atau berisi API key) agar `.env` lama tidak menggagalkan start
/// dan tidak memicu panggilan jaringan apa pun.
pub const LEGACY_TTS_ENV_VARS: [&str; 20] = [
    "GENVORA_TTS_PROVIDER", "GENVORA_TTS_PROVIDERS", "GENVORA_TTS_URL", "GENVORA_TTS_API_KEY",
    "GENVORA_TTS_TIMEOUT_SECS", "GENVORA_TTS_VOICE", "GENVORA_TTS_ALLOW_REMOTE", "GENVORA_TTS_RETRIES",
    "GENVORA_TTS_LOCAL_URL", "GENVORA_TTS_LOCAL_API_KEY", "GENVORA_TTS_LOCAL_TIMEOUT_SECS", "GENVORA_TTS_LOCAL_ALLOW_REMOTE",
    "GENVORA_TTS_LOCAL2_URL", "GENVORA_TTS_LOCAL2_API_KEY", "GENVORA_TTS_LOCAL2_TIMEOUT_SECS", "GENVORA_TTS_LOCAL2_ALLOW_REMOTE",
    "GENVORA_TTS_MOCK_URL", "GENVORA_TTS_MOCK_API_KEY", "GENVORA_TTS_MOCK_TIMEOUT_SECS", "GENVORA_TTS_MOCK_ALLOW_REMOTE",
];

/// Nama variabel lama yang terisi (nilai tidak pernah dibaca lebih jauh).
pub fn legacy_tts_env_names(get: EnvGetter) -> Vec<String> {
    LEGACY_TTS_ENV_VARS.iter().filter(|v| env_get(get, v).is_some()).map(|v| v.to_string()).collect()
}

/// Peringatan startup: hanya menyebut nama variabel, tidak pernah nilainya.
pub fn legacy_tts_warning(names: &[String]) -> String {
    format!("Variabel lingkungan lama {} diabaikan sejak v0.12.0 (fiturnya sudah dihapus); boleh dihapus dari .env", names.join(", "))
}

fn warn_legacy_tts_env(get: EnvGetter, extra_names: &[String]) {
    let mut names = legacy_tts_env_names(get);
    for n in extra_names {
        if !names.contains(n) {
            names.push(n.clone());
        }
    }
    names.sort();
    if !names.is_empty() {
        tracing::warn!("{}", legacy_tts_warning(&names));
    }
}

pub fn translation_from_env(get: EnvGetter) -> Result<TranslationConfig, String> {
    let retries = env_num(get, "GENVORA_TRANSLATION_RETRIES")?.unwrap_or(1).clamp(0, 3) as u32;
    let timeout_secs = env_num(get, "GENVORA_TRANSLATION_TIMEOUT_SECS")?.unwrap_or(30).clamp(1, 300);
    let Some(raw) = get("GENVORA_TRANSLATION_PROVIDERS") else {
        reject_per_provider_vars(get, "GENVORA_TRANSLATION", &TRANSLATION_IDS, &["URL", "MODEL", "API_KEY", "TIMEOUT_SECS", "ALLOW_REMOTE"])?;
        return Ok(TranslationConfig {
            provider: env_get(get, "GENVORA_TRANSLATION_PROVIDER").map(|p| p.trim().to_ascii_lowercase()).filter(|p| p != "off" && p != "none"),
            url: env_get(get, "GENVORA_TRANSLATION_URL"),
            api_key: env_get(get, "GENVORA_TRANSLATION_API_KEY").map(Secret::new),
            model: env_get(get, "GENVORA_TRANSLATION_MODEL"),
            timeout_secs,
            allow_remote: env_flag(get, "GENVORA_TRANSLATION_ALLOW_REMOTE").unwrap_or(false),
            providers: vec![],
            retries,
        });
    };
    if raw.trim().is_empty() {
        return Err("GENVORA_TRANSLATION_PROVIDERS kosong; hapus variabelnya atau isi daftar provider".into());
    }
    if env_get(get, "GENVORA_TRANSLATION_PROVIDER").is_some() {
        return Err("GENVORA_TRANSLATION_PROVIDER dan GENVORA_TRANSLATION_PROVIDERS tidak boleh diisi bersamaan; pilih satu".into());
    }
    let ids = parse_chain_ids(&raw, "GENVORA_TRANSLATION_PROVIDERS", &TRANSLATION_IDS, "hymt3, nllb, ollama, libretranslate; mock hanya untuk pengujian")?;
    reject_unselected_vars(get, "GENVORA_TRANSLATION", &TRANSLATION_IDS, &["URL", "MODEL", "API_KEY", "TIMEOUT_SECS", "ALLOW_REMOTE"], &ids)?;
    // Env tunggal lama ambigu untuk rantai >1 (URL/model/key/remote milik siapa?);
    // TIMEOUT lama tetap boleh menjadi bawaan rantai. Rantai satu boleh memakai keduanya,
    // variabel per-provider menang.
    let legacy = ["URL", "MODEL", "API_KEY", "ALLOW_REMOTE"].iter().map(|f| format!("GENVORA_TRANSLATION_{f}")).filter(|v| env_get(get, v).is_some()).collect::<Vec<_>>();
    if ids.len() > 1 && !legacy.is_empty() {
        return Err(format!("{} ambigu untuk rantai lebih dari satu provider; pakai variabel per-provider (mis. GENVORA_TRANSLATION_HYMT3_URL)", legacy.join(", ")));
    }
    let single = ids.len() == 1;
    let mut providers = Vec::new();
    for id in ids {
        let prefix = format!("GENVORA_TRANSLATION_{}", id.to_ascii_uppercase());
        let field = |f: &str| env_get(get, &format!("{prefix}_{f}")).or_else(|| single.then(|| env_get(get, &format!("GENVORA_TRANSLATION_{f}"))).flatten());
        providers.push(TranslationProviderConfig {
            id,
            url: field("URL"),
            api_key: field("API_KEY").map(Secret::new),
            model: field("MODEL"),
            timeout_secs: env_num(get, &format!("{prefix}_TIMEOUT_SECS"))?.unwrap_or(timeout_secs).clamp(1, 300),
            allow_remote: env_flag(get, &format!("{prefix}_ALLOW_REMOTE")).or_else(|| single.then(|| env_flag(get, "GENVORA_TRANSLATION_ALLOW_REMOTE")).flatten()).unwrap_or(false),
            env_prefix: prefix,
        });
    }
    Ok(TranslationConfig { timeout_secs, providers, retries, ..Default::default() })
}

/// Konfigurasi launch supervisor modul (v0.13.0). Nilai ini hanya berasal
/// dari environment operator yang diteruskan `scripts/genvora.sh`; browser
/// tidak pernah mengirim command, path, argumen, port, atau environment.
#[derive(Clone, Debug, Default)]
pub struct SupervisorConfig {
    pub enabled: bool,
    pub repo_root: Option<PathBuf>,
    pub whisper_backend: String,
    pub whispercpp_bin: Option<String>,
    pub whispercpp_model: Option<PathBuf>,
    pub whispercpp_vad_model: Option<PathBuf>,
    pub whispercpp_threads: Option<u64>,
    pub whisper_model: Option<String>,
    pub whisper_device: Option<String>,
    pub whisper_compute: Option<String>,
    pub hymt3_bin: Option<String>,
    pub hymt3_model: Option<PathBuf>,
    pub hymt3_ctx: Option<u64>,
    pub hymt3_threads: Option<u64>,
    pub nllb_model: Option<String>,
    pub nllb_threads: Option<u64>,
    pub cloud_downloads_dir: Option<PathBuf>,
    pub cloud_stable_secs: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub bind: SocketAddr,
    pub storage_dir: PathBuf,
    pub max_upload_bytes: u64,
    pub cors_origins: Vec<String>,
    /// Host tambahan yang boleh muncul di header `Host` (mis. nama publik di
    /// balik reverse proxy). Loopback, host bind, dan host origin CORS selalu boleh.
    pub allowed_hosts: Vec<String>,
    pub allow_remote: bool,
    /// Jika diisi, hasil build web (`apps/web/dist`) disajikan oleh backend.
    pub web_dir: Option<PathBuf>,
    /// Kata sandi tunggal. Bila kosong, autentikasi mati (hanya aman di loopback).
    pub password: Option<Secret>,
    pub cookie_secure: bool,
    pub session_ttl_secs: u64,
    pub job_concurrency: usize,
    /// Otomatis menyiapkan versi yang bisa diputar untuk MKV/HEVC/AC3 setelah upload.
    pub auto_prepare: bool,
    /// URL mesin AI lokal (worker Python). None = transkripsi tidak dikonfigurasi.
    pub engine_url: Option<String>,
    /// Otomatis membuat transkrip setelah upload (bila mesin ada dan subtitle tidak dimatikan).
    pub auto_transcribe: bool,
    /// Relay HLS/MP4 lewat server (mengatasi CORS/Referer). Mati secara default.
    pub relay_enabled: bool,
    pub ytdlp_enabled: bool,
    pub ytdlp_bin: String,
    /// Batas durasi video yang boleh diimpor dari tautan (menit).
    pub import_max_minutes: u64,
    /// Resolusi maksimum yang diunduh (tinggi piksel).
    pub import_max_height: u32,
    /// Hanya untuk pengembangan/test: izinkan URL loopback/privat.
    pub allow_private_urls: bool,
    pub translation: TranslationConfig,
    /// Jeda basis antar retry provider (ms, digandakan tiap retry; 0..=10000).
    pub provider_retry_backoff_ms: u64,
    /// URL modul cloud loopback (v0.10). None = mati, bawaan.
    pub cloud_url: Option<String>,
    /// Rahasia lokal opsional Core<->modul cloud, bukan kunci layanan cloud.
    pub cloud_token: Option<Secret>,
    /// Supervisor proses modul (v0.13.0), mati kecuali launcher mengaktifkannya.
    pub supervisor: SupervisorConfig,
}

impl Config {
    /// Konfigurasi aman untuk lokal/test.
    pub fn local(storage_dir: PathBuf) -> Self {
        Self {
            bind: "127.0.0.1:8080".parse().unwrap(),
            storage_dir,
            max_upload_bytes: 2048 * 1024 * 1024,
            cors_origins: vec![],
            allowed_hosts: vec![],
            allow_remote: false,
            web_dir: None,
            password: None,
            cookie_secure: false,
            session_ttl_secs: 7 * 24 * 3600,
            job_concurrency: 1,
            auto_prepare: true,
            engine_url: None,
            auto_transcribe: false,
            relay_enabled: false,
            ytdlp_enabled: false,
            ytdlp_bin: "yt-dlp".into(),
            import_max_minutes: 180,
            import_max_height: 1080,
            allow_private_urls: false,
            translation: TranslationConfig::default(),
            provider_retry_backoff_ms: 1000,
            cloud_url: None,
            cloud_token: None,
            supervisor: SupervisorConfig { whisper_backend: "whisper.cpp".into(), ..Default::default() },
        }
    }

    pub fn from_env() -> Result<Self, String> {
        // Nama variabel lama di luar daftar yang dikenal pun diperingatkan
        // (hanya namanya yang dikumpulkan, nilainya tidak disimpan).
        let extra_legacy: Vec<String> = std::env::vars_os()
            .filter_map(|(k, v)| {
                let k = k.to_str()?;
                (k.starts_with("GENVORA_TTS_") && !v.to_string_lossy().trim().is_empty()).then(|| k.to_string())
            })
            .collect();
        Self::from_env_with(&|k| std::env::var(k).ok(), &extra_legacy)
    }

    fn from_env_with(raw_env: EnvGetter, extra_legacy_names: &[String]) -> Result<Self, String> {
        let get = |k: &str| raw_env(k).filter(|v| !v.trim().is_empty());
        let flag = |k: &str, default: bool| get(k).map(|v| v == "1" || v.eq_ignore_ascii_case("true")).unwrap_or(default);
        let num = |k: &str| -> Result<Option<u64>, String> {
            get(k).map(|v| v.parse::<u64>().map_err(|_| format!("{k} harus angka"))).transpose()
        };

        let mut c = Config::local(get("GENVORA_STORAGE_DIR").unwrap_or_else(|| "./storage".into()).into());
        c.bind = get("GENVORA_BIND")
            .unwrap_or_else(|| "127.0.0.1:8080".into())
            .parse()
            .map_err(|e| format!("GENVORA_BIND tidak valid: {e}"))?;
        c.allow_remote = flag("GENVORA_ALLOW_REMOTE", false);
        c.password = get("GENVORA_PASSWORD").map(Secret::new);
        if let Some(p) = &c.password {
            if p.expose().chars().count() < 8 {
                return Err("GENVORA_PASSWORD minimal 8 karakter".into());
            }
            if p.expose().len() > crate::auth::MAX_PASSWORD_BYTES {
                return Err(format!("GENVORA_PASSWORD maksimal {} byte", crate::auth::MAX_PASSWORD_BYTES));
            }
        }
        if !c.bind.ip().is_loopback() && !(c.allow_remote && c.password.is_some()) {
            return Err("GENVORA_BIND bukan loopback. Untuk membuka ke jaringan set GENVORA_ALLOW_REMOTE=1 DAN GENVORA_PASSWORD (minimal 8 karakter), \
                        dan pasang HTTPS (reverse proxy) di depannya."
                .into());
        }
        c.max_upload_bytes = num("GENVORA_MAX_UPLOAD_MB")?.unwrap_or(2048).saturating_mul(1024 * 1024);
        c.cors_origins = get("GENVORA_CORS_ORIGINS")
            .unwrap_or_else(|| "http://localhost:5173,http://127.0.0.1:5173".into())
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        c.allowed_hosts = get("GENVORA_ALLOWED_HOSTS")
            .unwrap_or_default()
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        for h in &c.allowed_hosts {
            if crate::api::parse_authority(h).is_none() {
                return Err(format!("GENVORA_ALLOWED_HOSTS tidak valid: {h:?} (isi host atau host:port, tanpa skema, mis. genvora.contoh.com)"));
            }
        }
        c.web_dir = get("GENVORA_WEB_DIR").map(PathBuf::from);
        c.cookie_secure = flag("GENVORA_COOKIE_SECURE", false);
        // 1 jam sampai 30 hari; nilai raksasa tidak boleh membuat sesi praktis abadi.
        c.session_ttl_secs = num("GENVORA_SESSION_HOURS")?.unwrap_or(168).clamp(1, 24 * 30) * 3600;
        c.job_concurrency = num("GENVORA_JOB_CONCURRENCY")?.unwrap_or(1).clamp(1, 8) as usize;
        c.auto_prepare = flag("GENVORA_AUTO_PREPARE", true);
        c.engine_url = match get("GENVORA_ENGINE_URL").as_deref() {
            None => Some("http://127.0.0.1:8765".into()),
            Some("off") | Some("none") => None,
            Some(u) => Some(u.to_string()),
        };
        if let Some(u) = &c.engine_url {
            crate::engine::EngineClient::from_url(u)?;
        }
        c.auto_transcribe = flag("GENVORA_AUTO_TRANSCRIBE", false);
        c.relay_enabled = flag("GENVORA_RELAY_ENABLED", false);
        c.ytdlp_enabled = flag("GENVORA_YTDLP_ENABLED", false);
        c.ytdlp_bin = get("GENVORA_YTDLP_BIN").unwrap_or_else(|| "yt-dlp".into());
        c.import_max_minutes = num("GENVORA_IMPORT_MAX_MINUTES")?.unwrap_or(180).clamp(1, 24 * 60);
        c.import_max_height = num("GENVORA_IMPORT_MAX_HEIGHT")?.unwrap_or(1080).clamp(144, 4320) as u32;
        c.allow_private_urls = flag("GENVORA_ALLOW_PRIVATE_URLS", false);
        c.provider_retry_backoff_ms = provider_retry_backoff_ms(raw_env)?;
        c.translation = translation_from_env(raw_env)?;
        crate::translation::build_chain(&c.translation)?; // gagal cepat bila konfigurasi salah
        c.cloud_url = match get("GENVORA_CLOUD_URL").as_deref() {
            None | Some("off") | Some("none") => None,
            Some(u) => Some(u.to_string()),
        };
        c.cloud_token = get("GENVORA_CLOUD_TOKEN").map(Secret::new);
        if let Some(u) = &c.cloud_url {
            crate::cloud::CloudClient::from_url(u, None)?;
        }
        let supervisor_num = |k: &str, min: u64, max: u64| -> Result<Option<u64>, String> {
            Ok(num(k)?.map(|v| v.clamp(min, max)))
        };
        c.supervisor = SupervisorConfig {
            enabled: flag("GENVORA_SUPERVISOR", false),
            repo_root: get("GENVORA_REPO_ROOT").map(PathBuf::from),
            whisper_backend: get("GENVORA_WHISPER_BACKEND").unwrap_or_else(|| "whisper.cpp".into()).trim().to_ascii_lowercase(),
            whispercpp_bin: get("GENVORA_WHISPERCPP_BIN"),
            whispercpp_model: get("GENVORA_WHISPERCPP_MODEL").map(PathBuf::from),
            whispercpp_vad_model: get("GENVORA_WHISPERCPP_VAD_MODEL").map(PathBuf::from),
            whispercpp_threads: supervisor_num("GENVORA_WHISPERCPP_THREADS", 1, 256)?,
            whisper_model: get("GENVORA_WHISPER_MODEL"),
            whisper_device: get("GENVORA_WHISPER_DEVICE"),
            whisper_compute: get("GENVORA_WHISPER_COMPUTE"),
            hymt3_bin: get("GENVORA_LLAMA_SERVER_BIN"),
            hymt3_model: get("GENVORA_HYMT3_MODEL").map(PathBuf::from),
            hymt3_ctx: supervisor_num("GENVORA_HYMT3_CTX", 128, 1_048_576)?,
            hymt3_threads: supervisor_num("GENVORA_HYMT3_THREADS", 1, 256)?,
            nllb_model: get("GENVORA_NLLB_MODEL"),
            nllb_threads: supervisor_num("GENVORA_NLLB_THREADS", 1, 256)?,
            cloud_downloads_dir: get("GENVORA_CLOUD_DOWNLOADS_DIR").map(PathBuf::from),
            cloud_stable_secs: supervisor_num("GENVORA_CLOUD_ASSISTED_STABLE_SECS", 0, 60)?,
        };
        if c.supervisor.enabled {
            let root = c.supervisor.repo_root.clone().unwrap_or_else(|| PathBuf::from("."));
            let root = std::fs::canonicalize(&root)
                .map_err(|_| "GENVORA_REPO_ROOT tidak ditemukan; jalankan lewat ./scripts/genvora.sh".to_string())?;
            if !root.join("core/Cargo.toml").is_file() || !root.join("scripts/genvora.sh").is_file() {
                return Err("GENVORA_REPO_ROOT bukan root repository GenVora; jalankan lewat ./scripts/genvora.sh".into());
            }
            c.supervisor.repo_root = Some(root);
            if !matches!(c.supervisor.whisper_backend.as_str(), "whisper.cpp" | "faster-whisper") {
                return Err("GENVORA_WHISPER_BACKEND harus whisper.cpp atau faster-whisper".into());
            }
        }
        warn_legacy_tts_env(raw_env, extra_legacy_names);
        Ok(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn getter(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: std::collections::HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        move |k: &str| map.get(k).cloned()
    }

    #[test]
    fn legacy_single_env_is_identical_and_off_still_means_off() {
        let g = getter(&[
            ("GENVORA_TRANSLATION_PROVIDER", " HyMt3 "),
            ("GENVORA_TRANSLATION_URL", "http://127.0.0.1:8081"),
            ("GENVORA_TRANSLATION_MODEL", "m"),
            ("GENVORA_TRANSLATION_API_KEY", "S3CRET"),
            ("GENVORA_TRANSLATION_TIMEOUT_SECS", "120"),
            ("GENVORA_TRANSLATION_ALLOW_REMOTE", "1"),
        ]);
        let c = translation_from_env(&g).unwrap();
        assert_eq!((c.provider.as_deref(), c.retries, c.providers.len()), (Some("hymt3"), 1, 0));
        let chain = c.resolved().unwrap();
        assert_eq!(chain.len(), 1);
        assert_eq!(
            (chain[0].id.as_str(), chain[0].url.as_deref(), chain[0].model.as_deref(), chain[0].timeout_secs, chain[0].allow_remote, chain[0].env_prefix.as_str()),
            ("hymt3", Some("http://127.0.0.1:8081"), Some("m"), 120, true, "GENVORA_TRANSLATION")
        );
        assert_eq!(chain[0].api_key.as_ref().unwrap().expose(), "S3CRET");
        assert!(!format!("{c:?}").contains("S3CRET"));

        for off in ["off", "none", ""] {
            let g = getter(&[("GENVORA_TRANSLATION_PROVIDER", off)]);
            assert!(translation_from_env(&g).unwrap().resolved().unwrap().is_empty(), "{off:?}");
        }
    }

    #[test]
    fn ordered_chains_use_per_provider_vars_and_clamped_retry_policy() {
        let g = getter(&[
            ("GENVORA_TRANSLATION_PROVIDERS", "hymt3, nllb"),
            ("GENVORA_TRANSLATION_TIMEOUT_SECS", "90"),
            ("GENVORA_TRANSLATION_RETRIES", "99"),
            ("GENVORA_TRANSLATION_HYMT3_URL", "http://127.0.0.1:8081"),
            ("GENVORA_TRANSLATION_HYMT3_MODEL", "hy"),
            ("GENVORA_TRANSLATION_NLLB_URL", "http://10.0.0.5:8082"),
            ("GENVORA_TRANSLATION_NLLB_ALLOW_REMOTE", "true"),
            ("GENVORA_TRANSLATION_NLLB_TIMEOUT_SECS", "10"),
            ("GENVORA_TRANSLATION_NLLB_API_KEY", "K2"),
            ("GENVORA_PROVIDER_RETRY_BACKOFF_MS", "99999"),
        ]);
        let c = translation_from_env(&g).unwrap();
        assert_eq!(c.retries, 3, "retry dibatasi 0..=3");
        assert_eq!(provider_retry_backoff_ms(&g).unwrap(), 10_000);
        let chain = c.resolved().unwrap();
        assert_eq!(chain.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["hymt3", "nllb"], "urutan adalah prioritas");
        assert_eq!((chain[0].timeout_secs, chain[0].model.as_deref(), chain[0].allow_remote), (90, Some("hy"), false), "timeout lama = bawaan rantai");
        assert_eq!((chain[1].timeout_secs, chain[1].allow_remote, chain[1].env_prefix.as_str()), (10, true, "GENVORA_TRANSLATION_NLLB"));
        assert!(crate::translation::build_chain(&c).unwrap().is_some());

        // Rantai satu lewat PROVIDERS: per-provider menang, env lama mengisi sisanya.
        let g = getter(&[
            ("GENVORA_TRANSLATION_PROVIDERS", "ollama"),
            ("GENVORA_TRANSLATION_URL", "http://127.0.0.1:11434"),
            ("GENVORA_TRANSLATION_OLLAMA_MODEL", "m:1b"),
        ]);
        let c = translation_from_env(&g).unwrap();
        assert_eq!((c.providers[0].url.as_deref(), c.providers[0].model.as_deref()), (Some("http://127.0.0.1:11434"), Some("m:1b")));
        assert!(crate::translation::build_chain(&c).unwrap().is_some());
    }

    #[test]
    fn chain_conflicts_duplicates_unknown_empty_and_mixed_mock_fail_fast() {
        let cases: Vec<Vec<(&str, &str)>> = vec![
            vec![("GENVORA_TRANSLATION_PROVIDER", "hymt3"), ("GENVORA_TRANSLATION_PROVIDERS", "nllb")],
            vec![("GENVORA_TRANSLATION_PROVIDERS", "hymt3,hymt3")],
            vec![("GENVORA_TRANSLATION_PROVIDERS", "hymt3,cloud")],
            vec![("GENVORA_TRANSLATION_PROVIDERS", "hymt3,,nllb")],
            vec![("GENVORA_TRANSLATION_PROVIDERS", "  ")],
            vec![("GENVORA_TRANSLATION_PROVIDERS", "mock,nllb")],
            vec![("GENVORA_TRANSLATION_PROVIDERS", "hymt3,nllb"), ("GENVORA_TRANSLATION_URL", "http://127.0.0.1:1")],
            vec![("GENVORA_TRANSLATION_PROVIDERS", "hymt3,nllb"), ("GENVORA_TRANSLATION_API_KEY", "x")],
            vec![("GENVORA_TRANSLATION_PROVIDERS", "hymt3,nllb"), ("GENVORA_TRANSLATION_ALLOW_REMOTE", "0")],
            vec![("GENVORA_TRANSLATION_HYMT3_URL", "http://127.0.0.1:8081")],
            vec![("GENVORA_TRANSLATION_PROVIDERS", "hymt3"), ("GENVORA_TRANSLATION_NLLB_URL", "http://127.0.0.1:8082")],
            vec![("GENVORA_TRANSLATION_RETRIES", "banyak")],
        ];
        for (i, pairs) in cases.iter().enumerate() {
            assert!(translation_from_env(&getter(pairs)).is_err(), "kasus terjemahan {i} harus ditolak: {pairs:?}");
        }
        // Kesalahan per-provider menyebut variabelnya sendiri.
        let g = getter(&[("GENVORA_TRANSLATION_PROVIDERS", "hymt3,ollama")]);
        let e = crate::translation::build_chain(&translation_from_env(&g).unwrap()).err().unwrap();
        assert!(e.contains("GENVORA_TRANSLATION_OLLAMA_MODEL"), "{e}");
    }

    #[test]
    fn legacy_tts_env_is_ignored_and_warning_never_contains_values() {
        // Semua bentuk yang dulu invalid/konflik sekaligus, termasuk API key:
        // start tidak boleh gagal dan tidak ada yang diparsing.
        let g = getter(&[
            ("GENVORA_TTS_PROVIDER", "cloud-asing"),
            ("GENVORA_TTS_PROVIDERS", "local,local"),
            ("GENVORA_TTS_TIMEOUT_SECS", "bukan-angka"),
            ("GENVORA_TTS_RETRIES", "-9"),
            ("GENVORA_TTS_API_KEY", "RAHASIA-TTS-123"),
            ("GENVORA_TTS_LOCAL2_URL", "http://10.0.0.9:8771/rahasia"),
            ("GENVORA_TTS_VOICE", ""),
        ]);
        let names = legacy_tts_env_names(&g);
        assert_eq!(
            names,
            ["GENVORA_TTS_PROVIDER", "GENVORA_TTS_PROVIDERS", "GENVORA_TTS_API_KEY", "GENVORA_TTS_TIMEOUT_SECS", "GENVORA_TTS_RETRIES", "GENVORA_TTS_LOCAL2_URL"],
            "hanya yang terisi; yang kosong tidak diperingatkan"
        );
        let warning = legacy_tts_warning(&names);
        for name in &names {
            assert!(warning.contains(name.as_str()), "{warning}");
        }
        for value in ["cloud-asing", "RAHASIA-TTS-123", "10.0.0.9", "bukan-angka"] {
            assert!(!warning.contains(value), "peringatan tidak boleh memuat nilai: {warning}");
        }
        assert!(Config::from_env_with(&g, &[]).is_ok(), "env lama invalid tidak menggagalkan start");
        assert!(legacy_tts_env_names(&getter(&[])).is_empty());
    }

    #[test]
    fn supervisor_launch_env_is_operator_only_and_validated() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
        let g = getter(&[
            ("GENVORA_SUPERVISOR", "1"),
            ("GENVORA_REPO_ROOT", root),
            ("GENVORA_WHISPER_BACKEND", "whisper.cpp"),
            ("GENVORA_WHISPERCPP_BIN", "/opt/whisper-cli"),
            ("GENVORA_WHISPERCPP_MODEL", "/models/ggml.bin"),
            ("GENVORA_WHISPERCPP_THREADS", "8"),
            ("GENVORA_LLAMA_SERVER_BIN", "/opt/llama-server"),
            ("GENVORA_HYMT3_MODEL", "/models/hy.gguf"),
            ("GENVORA_HYMT3_CTX", "4096"),
            ("GENVORA_CLOUD_URL", "off"),
        ]);
        let c = Config::from_env_with(&g, &[]).unwrap();
        assert!(c.supervisor.enabled);
        assert!(c.supervisor.repo_root.unwrap().join("scripts/genvora.sh").is_file());
        assert_eq!(c.supervisor.whispercpp_threads, Some(8));
        assert_eq!(c.supervisor.hymt3_ctx, Some(4096));
        assert!(c.cloud_url.is_none(), "off eksplisit dihormati Core; default Cloud hanya launcher");

        let bad = getter(&[("GENVORA_SUPERVISOR", "1"), ("GENVORA_REPO_ROOT", "/tidak-ada")]);
        assert!(Config::from_env_with(&bad, &[]).is_err());
        let off = Config::from_env_with(&getter(&[]), &[]).unwrap();
        assert!(!off.supervisor.enabled, "Core langsung/test tidak men-spawn modul");
    }

    #[test]
    fn password_is_a_secret_in_debug_output() {
        let mut c = Config::local("./storage".into());
        c.password = Some("kata-sandi-kuat".into());
        assert!(!format!("{c:?}").contains("kata-sandi-kuat"));
        assert_eq!((c.translation.retries, c.provider_retry_backoff_ms), (1, 1000));
    }
}
