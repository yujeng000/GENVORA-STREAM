//! Adapter Ollama (`POST /api/chat`). Ollama hanyalah runtime: model terjemahan yang dipakai adalah model yang
//! sudah Anda unduh di Ollama dan Anda sebutkan lewat `GENVORA_TRANSLATION_MODEL`
//! (mis. `ollama pull hf.co/tencent/Hy-MT3-1.8B-GGUF:Q4_K_M`, lalu `GENVORA_TRANSLATION_MODEL=hf.co/tencent/Hy-MT3-1.8B-GGUF:Q4_K_M`).
//! Parameter sampling mengikuti Modelfile model tersebut (tidak ditimpa). Hanya loopback kecuali `ALLOW_REMOTE=1`.
use super::http::{resolve_addr, status_error, Http};
use super::{lang, llm, BoxFuture, ProviderError, ProviderInfo, ProviderKind, TranslateRequest, TranslationProvider};
use crate::config::{TranslationConfig, TranslationProviderConfig};
use serde_json::{json, Value};
use std::time::Duration;

pub const DEFAULT_URL: &str = "http://127.0.0.1:11434";

pub struct Ollama {
    info: ProviderInfo,
    http: Http,
    model: String,
}

fn same_model(a: &str, b: &str) -> bool {
    let n = |s: &str| s.trim().strip_suffix(":latest").unwrap_or(s.trim()).to_ascii_lowercase();
    n(a) == n(b)
}

impl Ollama {
    pub fn new(cfg: &TranslationConfig) -> Result<Self, String> {
        Self::from_provider(&super::single_config(cfg, "ollama"))
    }

    pub fn from_provider(cfg: &TranslationProviderConfig) -> Result<Self, String> {
        let model = cfg.model.clone().ok_or_else(|| format!("{}_MODEL wajib diisi untuk provider ollama (nama model di Ollama, lihat `ollama list`)", cfg.env_prefix))?;
        let (addr, loopback) = resolve_addr(cfg, DEFAULT_URL)?;
        Ok(Self {
            info: ProviderInfo {
                id: "ollama".into(),
                name: format!("Ollama: {model}"),
                kind: if loopback { ProviderKind::Local } else { ProviderKind::Remote },
                supports_auto_detect: true,
                max_batch_items: 1,
                max_batch_chars: 2000,
                languages: lang::codes(),
            },
            http: Http::new(addr, Duration::from_secs(cfg.timeout_secs.clamp(1, 300))),
            model,
        })
    }

    pub fn request_body(&self, target_name: &str, text: &str) -> Value {
        json!({
            "model": self.model,
            "messages": [{ "role": "user", "content": llm::prompt(target_name, text) }],
            "stream": false, "keep_alive": "10m", "options": { "num_predict": 512 }
        })
    }
}

impl TranslationProvider for Ollama {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    fn translate<'a>(&'a self, req: TranslateRequest<'a>) -> BoxFuture<'a, Result<Vec<String>, ProviderError>> {
        Box::pin(async move {
            let target = lang::english_name(req.target).ok_or_else(|| ProviderError::Rejected(format!("bahasa tujuan '{}' belum didukung provider ini", req.target)))?;
            let mut out = Vec::with_capacity(req.texts.len());
            for t in req.texts {
                let (status, bytes) = self.http.request("POST", "/api/chat", Some(&self.request_body(target, t))).await?;
                let v: Value = serde_json::from_slice(&bytes).map_err(|_| ProviderError::Invalid("respons bukan JSON".into()))?;
                if status == 404 {
                    return Err(ProviderError::Rejected(format!("model '{}' belum diunduh di Ollama (jalankan `ollama pull`)", self.model)));
                }
                if status != 200 {
                    // detail server dibuang (dapat menggemakan teks segmen)
                    return Err(status_error(status, ""));
                }
                let text = v["message"]["content"].as_str().ok_or_else(|| ProviderError::Invalid("message.content tidak ada".into()))?;
                let cleaned = llm::clean_output(text);
                if !llm::plausible(t, &cleaned) {
                    return Err(ProviderError::Invalid("keluaran model tidak wajar (terlalu panjang)".into()));
                }
                out.push(cleaned);
            }
            Ok(out)
        })
    }

    fn health(&self) -> BoxFuture<'_, Result<(), ProviderError>> {
        Box::pin(async move {
            let (status, bytes) = self.http.request("GET", "/api/tags", None).await?;
            if status != 200 {
                return Err(status_error(status, "Ollama belum siap"));
            }
            let v: Value = serde_json::from_slice(&bytes).map_err(|_| ProviderError::Invalid("respons /api/tags bukan JSON".into()))?;
            let has = v["models"].as_array().map(|a| a.iter().any(|m| m["name"].as_str().map(|n| same_model(n, &self.model)).unwrap_or(false))).unwrap_or(false);
            if has { Ok(()) } else { Err(ProviderError::Unavailable(format!("model '{}' belum diunduh di Ollama", self.model))) }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::translation::http::fake_server;

    fn cfg(addr: &str, model: Option<&str>) -> TranslationConfig {
        TranslationConfig { provider: Some("ollama".into()), url: Some(format!("http://{addr}")), model: model.map(String::from), ..Default::default() }
    }

    #[test]
    fn model_name_is_required_and_matching_ignores_latest() {
        assert!(Ollama::new(&TranslationConfig { provider: Some("ollama".into()), ..Default::default() }).is_err());
        assert!(same_model("hy-mt3-1.8b-q4:latest", "hy-mt3-1.8b-q4"));
        assert!(!same_model("a:7b", "a:8b"));
    }

    #[tokio::test]
    async fn translates_and_sends_model_and_prompt() {
        let seen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let s2 = seen.clone();
        let addr = fake_server(move |req| {
            *s2.lock().unwrap() = req.to_string();
            (200, r#"{"message":{"role":"assistant","content":"<think>x</think>Selamat pagi"},"done":true}"#.into())
        })
        .await;
        let p = Ollama::new(&cfg(&addr, Some("m:1b"))).unwrap();
        let t = vec!["Good morning".to_string()];
        assert_eq!(p.translate(TranslateRequest { texts: &t, source: "en", target: "id" }).await.unwrap(), vec!["Selamat pagi"]);
        let r = seen.lock().unwrap();
        assert!(r.starts_with("POST /api/chat HTTP/1.0") && r.contains("\"model\":\"m:1b\"") && r.contains("into Indonesian"));
        assert!(r.contains("\"stream\":false"));
    }

    #[tokio::test]
    async fn reports_missing_model_and_checks_health_via_tags() {
        let nf = fake_server(|_| (404, r#"{"error":"model 'm:1b' not found"}"#.into())).await;
        let p = Ollama::new(&cfg(&nf, Some("m:1b"))).unwrap();
        let t = vec!["Hi".to_string()];
        let e = p.translate(TranslateRequest { texts: &t, source: "en", target: "id" }).await.unwrap_err();
        assert!(matches!(&e, ProviderError::Rejected(m) if m.contains("ollama pull")), "{e:?}");

        let tags = fake_server(|_| (200, r#"{"models":[{"name":"m:1b"},{"name":"other:latest"}]}"#.into())).await;
        assert!(Ollama::new(&cfg(&tags, Some("m:1b"))).unwrap().health().await.is_ok());
        assert!(Ollama::new(&cfg(&tags, Some("other"))).unwrap().health().await.is_ok());
        assert!(Ollama::new(&cfg(&tags, Some("zzz"))).unwrap().health().await.is_err());
    }
}
