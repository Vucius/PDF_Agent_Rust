use crate::providers::post_json_with_retry;
use crate::rate_limit::TokenBucket;
use crate::retry::RetryConfig;
use async_trait::async_trait;
use pdf_agent_core::error::{Error, Result};
use pdf_agent_core::providers::traits::{LlmRequest, LlmService};
use reqwest::header::{HeaderMap, HeaderValue, CONTENT_TYPE};
use serde_json::{json, Value};
use std::sync::Mutex;
use std::time::Duration;

fn build_ollama_client(base_url: &str) -> reqwest::Client {
    let lower = base_url.to_ascii_lowercase();
    let is_local = lower.contains("://localhost")
        || lower.contains("://127.0.0.1")
        || lower.contains("://[::1]");
    let mut builder = reqwest::Client::builder();
    if is_local {
        builder = builder.no_proxy();
    }
    builder.build().unwrap_or_else(|_| reqwest::Client::new())
}

/// Queries a local or remote Ollama server (`GET {base_url}/api/tags`) and returns the
/// sorted list of installed model names (e.g. `["llama3.2-vision:11b", "qwen2.5vl:7b"]`).
pub async fn list_ollama_models(base_url: &str) -> Result<Vec<String>> {
    let base = base_url.trim().trim_end_matches('/');
    let root = base.strip_suffix("/api/chat").unwrap_or(base);
    let url = if root.is_empty() {
        "http://localhost:11434/api/tags".to_string()
    } else {
        format!("{}/api/tags", root)
    };

    let lower = url.to_ascii_lowercase();
    let is_local = lower.contains("://localhost")
        || lower.contains("://127.0.0.1")
        || lower.contains("://[::1]");
    let mut client_builder = reqwest::Client::builder().timeout(Duration::from_secs(5));
    if is_local {
        client_builder = client_builder.no_proxy();
    }
    let client = client_builder
        .build()
        .map_err(|e| Error::Llm(format!("Failed to build HTTP client: {}", e)))?;

    let resp = client.get(&url).send().await.map_err(|e| {
        Error::Llm(format!(
            "Could not connect to Ollama at {} ({}). Ensure Ollama is running.",
            url, e
        ))
    })?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(Error::Llm(format!(
            "Ollama /api/tags returned HTTP {}: {}",
            status, body
        )));
    }

    let payload: Value = resp
        .json()
        .await
        .map_err(|e| Error::Llm(format!("Invalid JSON from Ollama /api/tags: {}", e)))?;

    let mut names: Vec<String> = payload["models"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m["name"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names.dedup();
    Ok(names)
}

pub struct OllamaLlmService {
    base_url: String,
    model_name: String,
    client: reqwest::Client,
    retry_config: RetryConfig,
    rate_limiter: Mutex<TokenBucket>,
}

impl OllamaLlmService {
    pub fn new(base_url: String, model_name: String) -> Self {
        let client = build_ollama_client(&base_url);
        Self {
            base_url,
            model_name,
            client,
            retry_config: RetryConfig::default(),
            rate_limiter: Mutex::new(TokenBucket::new(10.0, 4.0)),
        }
    }

    pub fn with_retry_config(mut self, retry_config: RetryConfig) -> Self {
        self.retry_config = retry_config;
        self
    }
}

#[async_trait]
impl LlmService for OllamaLlmService {
    async fn complete(&self, request: LlmRequest) -> Result<String> {
        let base = self.base_url.trim_end_matches('/');
        let url = if base.ends_with("/api/chat") {
            base.to_string()
        } else {
            format!("{}/api/chat", base)
        };

        let mut messages = Vec::new();
        if let Some(system) = request.system_prompt {
            messages.push(json!({
                "role": "system",
                "content": system
            }));
        }
        let mut user_msg = json!({
            "role": "user",
            "content": request.user_prompt
        });
        if !request.images.is_empty() {
            let imgs: Vec<&str> = request
                .images
                .iter()
                .map(|img| img.data_base64.as_str())
                .collect();
            user_msg["images"] = json!(imgs);
        }
        messages.push(user_msg);

        let mut body = json!({
            "model": self.model_name,
            "messages": messages,
            "stream": false,
        });

        let mut options = json!({});
        if let Some(temp) = request.temperature {
            options["temperature"] = json!(temp);
        }
        if let Some(tokens) = request.max_tokens {
            options["num_predict"] = json!(tokens);
        }

        if options.as_object().is_some_and(|obj| !obj.is_empty()) {
            body["options"] = options;
        }

        if request.json_mode {
            body["format"] = json!("json");
        }

        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));

        let json_resp = post_json_with_retry(
            &self.client,
            "Ollama",
            &url,
            &headers,
            &body,
            &self.retry_config,
            &self.rate_limiter,
        )
        .await?;

        let text = json_resp["message"]["content"]
            .as_str()
            .ok_or_else(|| Error::Llm("Missing content in Ollama response".to_string()))?;

        Ok(text.to_string())
    }

    async fn complete_json(&self, request: LlmRequest) -> Result<Value> {
        let mut req = request;
        req.json_mode = true;
        let text = self.complete(req).await?;
        let val: Value = serde_json::from_str(&text)
            .map_err(|e| Error::Llm(format!("Failed to parse Ollama text response as JSON: {}", e)))?;
        Ok(val)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pdf_agent_core::providers::traits::LlmImage;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn test_list_ollama_models_loopback() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = tokio::spawn(async move {
            if let Ok((mut socket, _)) = listener.accept().await {
                let mut buf = [0u8; 1024];
                let _ = socket.read(&mut buf).await;
                let body = r#"{"models":[{"name":"qwen2.5vl:7b"},{"name":"minicpm-v:8b"},{"name":"qwen2.5vl:7b"}]}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = socket.write_all(resp.as_bytes()).await;
            }
        });

        let models = list_ollama_models(&format!("http://{}", addr))
            .await
            .expect("list ok");
        assert_eq!(models, vec!["minicpm-v:8b", "qwen2.5vl:7b"]);
        let _ = server.await;
    }

    #[tokio::test]
    async fn test_ollama_multimodal_chat_loopback() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = tokio::spawn(async move {
            if let Ok((mut socket, _)) = listener.accept().await {
                let mut data = Vec::new();
                let mut buf = [0u8; 2048];
                let mut expected_total: Option<usize> = None;
                loop {
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    data.extend_from_slice(&buf[..n]);
                    if expected_total.is_none() {
                        if let Some(pos) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                            let header_str = String::from_utf8_lossy(&data[..pos]);
                            let content_len = header_str
                                .lines()
                                .find_map(|l| {
                                    let (k, v) = l.split_once(':')?;
                                    if k.eq_ignore_ascii_case("content-length") {
                                        v.trim().parse::<usize>().ok()
                                    } else {
                                        None
                                    }
                                })
                                .unwrap_or(0);
                            expected_total = Some(pos + 4 + content_len);
                        }
                    }
                    if let Some(total) = expected_total {
                        if data.len() >= total {
                            break;
                        }
                    }
                }
                let req_str = String::from_utf8_lossy(&data);
                assert!(req_str.contains("/api/chat"));
                assert!(req_str.contains("\"images\":[\"QUJD\"]"));
                let body = r##"{"message":{"role":"assistant","content":"# Title\n\nParsed by Ollama"}}"##;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = socket.write_all(resp.as_bytes()).await;
            }
        });

        let svc = OllamaLlmService::new(format!("http://{}", addr), "qwen2.5vl:7b".to_string());
        let out = svc
            .complete(LlmRequest {
                system_prompt: Some("Transcribe page.".to_string()),
                user_prompt: "Convert to Markdown".to_string(),
                temperature: Some(0.1),
                max_tokens: Some(1024),
                json_mode: false,
                images: vec![LlmImage {
                    mime_type: "image/png".to_string(),
                    data_base64: "QUJD".to_string(),
                }],
            })
            .await
            .expect("ollama chat ok");
        assert!(out.contains("Parsed by Ollama"));
        let _ = server.await;
    }
}
