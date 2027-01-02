use crate::message::Message;
use iced::Command;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub struct ModelAssetSpec {
    pub name: &'static str,
    pub rel_path: &'static str,
    pub hf_path: &'static str,
    pub sha256: &'static str,
}

pub const LIGHTWEIGHT_MODEL_ASSETS: &[ModelAssetSpec] = &[
    ModelAssetSpec {
        name: "PP-DocLayout-S (4.69 MB)",
        rel_path: "layout/pp_doclayout_s.onnx",
        hf_path: "m92/pp-doclayout-s-onnx/resolve/main/inference.onnx",
        sha256: "5e1c67a1624fcb6073762f7b0f1950144e21b97e7bb74312b41849c961e8ea96",
    },
    ModelAssetSpec {
        name: "PP-OCRv5 Mobile Det (4.60 MB)",
        rel_path: "detection/pp_ocrv5_det.onnx",
        hf_path: "PaddlePaddle/PP-OCRv5_mobile_det_onnx/resolve/main/inference.onnx",
        sha256: "a431985659dc921974177a95adcfbb90fd9e51989a5e04d70d0b75f597b6e61d",
    },
    ModelAssetSpec {
        name: "PP-OCRv5 Mobile Rec (15.77 MB)",
        rel_path: "recognition/pp_ocrv5_rec.onnx",
        hf_path: "PaddlePaddle/PP-OCRv5_mobile_rec_onnx/resolve/main/inference.onnx",
        sha256: "da72dc72ca4dc220df0dfde68c1dedc31c58d3e76a25871122e5056227d50092",
    },
];

// The detector is optional and uses a separate pinned upstream revision.
const FORMULA_ASSETS: &[ModelAssetSpec] = &[
    ModelAssetSpec {
        name: "Pix2Text-MFR encoder_model.onnx",
        rel_path: "formula/encoder_model.onnx",
        hf_path: "breezedeus/pix2text-mfr/resolve/bea257edb2653f2ae413b084f2ac0e8299d08df0/encoder_model.onnx",
        sha256: "bd8d5c322792e9ec45793af5569e9748f82a3d728a9e00213dbfc56c1486f37d",
    },
    ModelAssetSpec {
        name: "Pix2Text-MFR decoder_model.onnx",
        rel_path: "formula/decoder_model.onnx",
        hf_path: "breezedeus/pix2text-mfr/resolve/bea257edb2653f2ae413b084f2ac0e8299d08df0/decoder_model.onnx",
        sha256: "fd0f92d7a012f3dae41e1ac79421aea0ea888b5a66cb3f9a004e424f82f3daed",
    },
    ModelAssetSpec {
        name: "Pix2Text-MFR tokenizer.json",
        rel_path: "formula/tokenizer.json",
        hf_path: "breezedeus/pix2text-mfr/resolve/bea257edb2653f2ae413b084f2ac0e8299d08df0/tokenizer.json",
        sha256: "3e2ab757277d22639bec28c9d7972e352d3d1dba223051fa674002dc5ab64df3",
    },
    ModelAssetSpec {
        name: "Pix2Text-MFD detector",
        rel_path: "formula/mfd.onnx",
        hf_path: "breezedeus/pix2text-mfd/resolve/fc3797af79391c32ed0d56f8b5f437b5a49271be/mfd-v20240618.onnx",
        sha256: "51a8854743b17ae654729af8db82a630c1ccfa06debf4856c8b28055f87d02c1",
    },
];

pub fn formula_available(dir: &Path) -> bool {
    std::env::var("PDF_AGENT_FORMULA_OCR").as_deref() != Ok("off")
        && FORMULA_ASSETS.iter().all(|asset| dir.join(asset.rel_path).is_file())
}

const REC_INFERENCE_YML_HF_PATH: &str =
    "PaddlePaddle/PP-OCRv5_mobile_rec_onnx/resolve/main/inference.yml";
const PPOCR_KEYS_REL_PATH: &str = "recognition/ppocr_keys.txt";
const PPOCR_KEYS_SHA256: &str = "d1979e9f794c464c0d2e0b70a7fe14dd978e9dc644c0e71f14158cdf8342af1b";

/// Pure-Rust FIPS 180-4 SHA-256 returning a lowercase 64-character hex digest.
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for block in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, chunk) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*chunk);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = String::with_capacity(64);
    for word in h {
        out.push_str(&format!("{:08x}", word));
    }
    out
}

/// Extracts the `character_dict:` YAML list from PaddleOCR `inference.yml` into
/// one-token-per-line UTF-8 text (`ppocr_keys.txt`).
pub fn extract_ppocr_keys_from_yml(yml: &str) -> String {
    let mut in_dict = false;
    let mut out = String::new();

    for line in yml.lines() {
        let trimmed = line.trim();
        if !in_dict {
            if trimmed == "character_dict:" {
                in_dict = true;
            }
            continue;
        }

        if let Some(raw_item) = line.strip_prefix("  - ") {
            let val = unquote_yaml_scalar(raw_item.trim_end_matches('\r'));
            out.push_str(&val);
            out.push('\n');
        } else if !trimmed.is_empty() && !line.starts_with("  ") {
            break;
        }
    }

    out
}

fn unquote_yaml_scalar(raw: &str) -> String {
    if let Some(inner) = raw.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        inner.replace("''", "'")
    } else if let Some(inner) = raw.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        inner.replace("\\\"", "\"").replace("\\\\", "\\")
    } else {
        raw.to_string()
    }
}

fn file_matches_sha256(path: &Path, expected_sha256: &str) -> bool {
    std::fs::read(path)
        .map(|bytes| sha256_hex(&bytes).eq_ignore_ascii_case(expected_sha256))
        .unwrap_or(false)
}

async fn download_and_verify_file(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    expected_sha256: &str,
) -> Result<bool, String> {
    if dest.exists() && file_matches_sha256(dest, expected_sha256) {
        return Ok(false);
    }

    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| format!("Failed to create directory {:?}: {}", parent, e))?;
    }

    let resp = client
        .get(url)
        .timeout(Duration::from_secs(180))
        .send()
        .await
        .map_err(|e| format!("Network error downloading {}: {}", url, e))?;

    if !resp.status().is_success() {
        return Err(format!("HTTP {} downloading {}", resp.status(), url));
    }

    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("Failed reading response body from {}: {}", url, e))?;

    let actual = sha256_hex(&bytes);
    if !actual.eq_ignore_ascii_case(expected_sha256) {
        return Err(format!(
            "SHA-256 mismatch for {}: expected {}, got {}",
            dest.display(),
            expected_sha256,
            actual
        ));
    }

    let part_path = dest.with_extension("part");
    tokio::fs::write(&part_path, &bytes)
        .await
        .map_err(|e| format!("Failed writing {:?}: {}", part_path, e))?;
    tokio::fs::rename(&part_path, dest)
        .await
        .map_err(|e| format!("Failed finalizing {:?}: {}", dest, e))?;

    Ok(true)
}

/// Prepare the base models and optional local mathematical expression recognizer.
pub fn download_lightweight_models_cmd(target_dir: PathBuf) -> Command<Message> {
    Command::perform(prepare_models(target_dir), Message::DownloadModelsResult)
}

pub async fn prepare_models(target_dir: PathBuf) -> Result<String, String> {
    let base_url = std::env::var("HF_ENDPOINT")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "https://huggingface.co".to_string());

    let client = reqwest::Client::builder()
        .user_agent("pdf-agent-rust/0.1")
        .build()
        .map_err(|e| format!("Failed to initialize HTTP client: {}", e))?;

    let mut downloaded_count = 0usize;
    let mut verified_existing = 0usize;

    let mut formula_status = "Formula OCR disabled.".to_owned();
    let formula_enabled = std::env::var("PDF_AGENT_FORMULA_OCR").as_deref() != Ok("off");
    let optional = if formula_enabled {
        formula_status = "Pix2Text-MFR and MFD verified.".to_owned();
        FORMULA_ASSETS
    } else {
        &[]
    };
    for asset in LIGHTWEIGHT_MODEL_ASSETS.iter().chain(optional) {
        let dest = target_dir.join(asset.rel_path);
        let url = format!("{}/{}", base_url, asset.hf_path);
        let downloaded = match download_and_verify_file(&client, &url, &dest, asset.sha256).await {
            Ok(downloaded) => downloaded,
            // Offline with only base models cached: a missing file prevents the
            // recognizer from loading. Never ignore a failed check on an existing file.
            Err(e) if asset.rel_path.starts_with("formula/") && !dest.exists() => {
                formula_status = format!("Optional model unavailable. {}: {e}", asset.name);
                break;
            }
            Err(e) => return Err(format!("{} — {}", asset.name, e)),
        };
        if downloaded {
            downloaded_count += 1;
        } else {
            verified_existing += 1;
        }
    }

    // Extract and verify ppocr_keys.txt from official PP-OCRv5_mobile_rec inference.yml
    let dict_dest = target_dir.join(PPOCR_KEYS_REL_PATH);
    if dict_dest.exists() && file_matches_sha256(&dict_dest, PPOCR_KEYS_SHA256) {
        verified_existing += 1;
    } else {
        let yml_url = format!("{}/{}", base_url, REC_INFERENCE_YML_HF_PATH);
        let resp = client
            .get(&yml_url)
            .timeout(Duration::from_secs(60))
            .send()
            .await
            .map_err(|e| format!("Network error downloading dictionary YAML: {}", e))?;
        if !resp.status().is_success() {
            return Err(format!(
                "HTTP {} downloading dictionary from {}",
                resp.status(),
                yml_url
            ));
        }
        let yml_text = resp
            .text()
            .await
            .map_err(|e| format!("Failed reading dictionary YAML: {}", e))?;
        let keys_txt = extract_ppocr_keys_from_yml(&yml_text);
        let actual_sha = sha256_hex(keys_txt.as_bytes());
        if !actual_sha.eq_ignore_ascii_case(PPOCR_KEYS_SHA256) {
            return Err(format!(
                "Dictionary SHA-256 mismatch: expected {}, got {}",
                PPOCR_KEYS_SHA256, actual_sha
            ));
        }
        if let Some(parent) = dict_dest.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| format!("Failed creating {:?}: {}", parent, e))?;
        }
        let part = dict_dest.with_extension("part");
        tokio::fs::write(&part, keys_txt.as_bytes())
            .await
            .map_err(|e| format!("Failed writing dictionary: {}", e))?;
        tokio::fs::rename(&part, &dict_dest)
            .await
            .map_err(|e| format!("Failed finalizing dictionary: {}", e))?;
        downloaded_count += 1;
    }

    Ok(format!(
        "Models ready in {} (downloaded: {}, already verified: {}). {formula_status}",
        target_dir.display(),
        downloaded_count,
        verified_existing
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn test_sha256_nist_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn test_extract_ppocr_keys_from_yml_handles_quotes_and_cjk() {
        let sample = "PostProcess:\n  character_dict:\n  - 一\n  - '!'\n  - ''''\n  - '\"'\n  - 🇨🇳\nGlobal:\n  model: test\n";
        let keys = extract_ppocr_keys_from_yml(sample);
        assert_eq!(keys, "一\n!\n'\n\"\n🇨🇳\n");
    }

    #[tokio::test]
    async fn test_download_and_verify_file_loopback() {
        let payload = b"synthetic-onnx-model-bytes";
        let valid_sha = sha256_hex(payload);

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");

        let server = tokio::spawn(async move {
            for _ in 0..2 {
                if let Ok((mut sock, _)) = listener.accept().await {
                    let mut buf = [0u8; 1024];
                    let _ = sock.read(&mut buf).await;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        payload.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                    let _ = sock.write_all(payload).await;
                }
            }
        });

        let tmp_dir = std::env::temp_dir().join(format!(
            "pdf_agent_model_dl_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        let dest = tmp_dir.join("layout").join("test.onnx");
        let url = format!("http://{}/test.onnx", addr);
        let client = reqwest::Client::new();

        // 1. Tampered SHA-256 must be rejected and must not create final file
        let bad_res = download_and_verify_file(&client, &url, &dest, "0000").await;
        assert!(bad_res.is_err());
        assert!(!dest.exists());

        // 2. Valid SHA-256 downloads and writes atomically
        let ok_res = download_and_verify_file(&client, &url, &dest, &valid_sha)
            .await
            .expect("valid download");
        assert!(ok_res);
        assert!(dest.exists());

        // 3. Repeat call skips network download because file already matches SHA-256
        let skip_res = download_and_verify_file(&client, &url, &dest, &valid_sha)
            .await
            .expect("skip verified");
        assert!(!skip_res);

        let _ = server.await;
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}
