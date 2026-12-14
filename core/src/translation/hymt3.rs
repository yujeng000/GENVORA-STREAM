//! Hy-MT3-1.8B (Tencent, Apache-2.0) lewat `llama-server` milik llama.cpp (API kompatibel OpenAI, hanya loopback secara bawaan).
//!
//! Satu permintaan per segmen: model terjemahan ini diprompt dengan format resminya
//! (lihat [`super::llm::prompt`]) dan parameter sampling yang direkomendasikan Tencent untuk 1.8B.
//! Server dijalankan dengan `./scripts/translator.sh hymt3`.
use super::http::{resolve_addr, status_error, Http};
use super::{lang, llm, BoxFuture, ProviderError, ProviderInfo, ProviderKind, TranslateRequest, TranslationProvider};
use crate::config::{TranslationConfig, TranslationProviderConfig};
use serde_json::{json, Value};
use std::time::Duration;

pub const DEFAULT_URL: &str = "http://127.0.0.1:8081";

pub struct HyMt3 {
    info: ProviderInfo,
    http: Http,
    model: String,
}

impl HyMt3 {
    pub fn new(cfg: &TranslationConfig) -> Result<Self, String> {
        Self::from_provider(&super::single_config(cfg, "hymt3"))
    }

    pub fn from_provider(cfg: &TranslationProviderConfig) -> Result<Self, String> {
        let (addr, loopback) = resolve_addr(cfg, DEFAULT_URL)?;
        Ok(Self {
            info: ProviderInfo {
                id: "hymt3".into(),
                name: "Hy-MT3-1.8B (llama.cpp, lokal)".into(),
                kind: if loopback { ProviderKind::Local } else { ProviderKind::Remote },
                supports_auto_detect: true,
                max_batch_items: 1,
                max_batch_chars: 2000,
                languages: lang::codes(),
            },
            http: Http::new(addr, Duration::from_secs(cfg.timeout_secs.clamp(1, 300))),
            model: cfg.model.clone().unwrap_or_else(|| "hy-mt3".into()),
        })
    }

    pub fn request_body(&self, target_name: &str, text: &str) -> Value {
        json!({
            "model": self.model,
            "messages": [{ "role": "user", "content": llm::prompt(target_name, text) }],
            "temperature": 0.7, "top_p": 0.6, "top_k": 20, "repeat_penalty": 1.05,
            "max_tokens": 512, "stream": false
        })
    }
}

impl TranslationProvider for HyMt3 {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    fn translate<'a>(&'a self, req: TranslateRequest<'a>) -> BoxFuture<'a, Result<Vec<String>, ProviderError>> {
        Box::pin(async move {
            let target = lang::english_name(req.target).ok_or_else(|| ProviderError::Rejected(format!("bahasa tujuan '{}' belum didukung provider ini", req.target)))?;
            let mut out = Vec::with_capacity(req.texts.len());
            for t in req.texts {
                let (status, bytes) = self.http.request("POST", "/v1/chat/completions", Some(&self.request_body(target, t))).await?;
                let v: Value = serde_json::from_slice(&bytes).map_err(|_| ProviderError::Invalid("respons bukan JSON".into()))?;
                if status != 200 {
                    // detail server dibuang (dapat menggemakan teks segmen)
                    return Err(status_error(status, ""));
                }
                let text = v["choices"][0]["message"]["content"].as_str().ok_or_else(|| ProviderError::Invalid("choices[0].message.content tidak ada".into()))?;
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
            let (status, _) = self.http.request("GET", "/health", None).await?;
            if status == 200 { Ok(()) } else { Err(status_error(status, "llama-server belum siap (model masih dimuat?)")) }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::translation::http::fake_server;

    fn cfg(addr: &str) -> TranslationConfig {
        TranslationConfig { provider: Some("hymt3".into()), url: Some(format!("http://{addr}")), ..Default::default() }
    }

    #[tokio::test]
    async fn translates_one_segment_per_request_with_vendor_prompt() {
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let s2 = seen.clone();
        let addr = fake_server(move |req| {
            s2.lock().unwrap().push(req.to_string());
            (200, r#"{"choices":[{"message":{"content":"  Halo dunia \n"}}]}"#.into())
        })
        .await;
        let p = HyMt3::new(&cfg(&addr)).unwrap();
        let texts = vec!["Hello world".to_string(), "Bye".to_string()];
        let out = p.translate(TranslateRequest { texts: &texts, source: "auto", target: "id" }).await.unwrap();
        assert_eq!(out, vec!["Halo dunia", "Halo dunia"]);
        let reqs = seen.lock().unwrap();
        assert_eq!(reqs.len(), 2);
        assert!(reqs[0].starts_with("POST /v1/chat/completions HTTP/1.0"));
        assert!(reqs[0].contains("Translate the following text into Indonesian.") && reqs[0].contains("Hello world"));
        assert!(reqs[0].contains("\"top_k\":20") && reqs[0].contains("\"stream\":false"));
    }

    #[tokio::test]
    async fn maps_server_states_and_bad_input() {
        let loading = fake_server(|_| (503, r#"{"error":{"message":"Loading model"}}"#.into())).await;
        let p = HyMt3::new(&cfg(&loading)).unwrap();
        let t = vec!["Hi".to_string()];
        assert!(matches!(p.translate(TranslateRequest { texts: &t, source: "auto", target: "id" }).await, Err(ProviderError::Unavailable(_))));
        assert!(matches!(p.health().await, Err(ProviderError::Unavailable(_))));
        assert!(matches!(p.translate(TranslateRequest { texts: &t, source: "auto", target: "xx" }).await, Err(ProviderError::Rejected(_))));

        let junk = fake_server(|_| (200, "{\"choices\":[]}".into())).await;
        let p = HyMt3::new(&cfg(&junk)).unwrap();
        assert!(matches!(p.translate(TranslateRequest { texts: &t, source: "auto", target: "id" }).await, Err(ProviderError::Invalid(_))));
    }

    #[test]
    fn remote_hosts_need_consent() {
        let mut c = TranslationConfig { provider: Some("hymt3".into()), url: Some("http://10.0.0.5:8081".into()), ..Default::default() };
        assert!(HyMt3::new(&c).is_err());
        c.allow_remote = true;
        assert_eq!(HyMt3::new(&c).unwrap().info().kind, ProviderKind::Remote);
        assert_eq!(HyMt3::new(&TranslationConfig::default()).unwrap().info().kind, ProviderKind::Local);
    }

    #[tokio::test]
    async fn provider_error_detail_is_dropped_not_truncated() {
        // Server menggemakan segmen panjang melewati batas potong lama (200):
        // tidak satu pun bagiannya boleh muncul di galat.
        let addr = fake_server(|req| {
            let echo: String = req.chars().take(600).collect();
            (400, serde_json::json!({"error": {"message": echo}}).to_string())
        })
        .await;
        let p = HyMt3::new(&cfg(&addr)).unwrap();
        let t = vec![format!("{}TEKS-RAHASIA-SEGMEN", "x".repeat(250))];
        let err = p.translate(TranslateRequest { texts: &t, source: "auto", target: "id" }).await.unwrap_err().to_string();
        assert!(!err.contains("TEKS-RAHASIA") && !err.contains("xxxx"), "{err}");
    }
}
