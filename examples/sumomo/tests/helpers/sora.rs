//! Sora に接続する integration test 用の設定ヘルパー。

use std::env;

use aws_lc_rs::hmac;
use base64ct::{Base64UrlUnpadded, Encoding};

use crate::helpers::process::SumomoOutput;

/// テスト用の環境変数を e2e-tests/.env から読み込む。
///
/// CI では repository variable / secret が環境変数として設定されるため、
/// 既に設定済みの環境変数は上書きしない。ローカルでは e2e-tests/.env から
/// `TEST_SIGNALING_URLS` 等を読み込めるようにする。
pub fn load_env() {
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let env_path = std::path::Path::new(manifest_dir).join("../../e2e-tests/.env");
    let Ok(content) = std::fs::read_to_string(&env_path) else {
        return;
    };

    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        let value = value
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
            .unwrap_or(value);
        if std::env::var(key).is_err() {
            // Safety: テストプロセス内でのみ環境変数を設定する。
            unsafe { std::env::set_var(key, value) };
        }
    }
}

/// シグナリング URL を取得する。
///
/// 未設定なら設定不足として test を失敗させる。
pub fn signaling_urls() -> Vec<String> {
    let value =
        std::env::var("TEST_SIGNALING_URLS").expect("TEST_SIGNALING_URLS が設定されていません");
    let urls: Vec<String> = value.split(',').map(|s| s.trim().to_string()).collect();
    assert!(
        urls.iter().all(|url| !url.is_empty()),
        "TEST_SIGNALING_URLS に空の URL が含まれています"
    );
    urls
}

/// シークレットキーを取得する (設定されている場合)。
fn secret_key() -> Option<String> {
    std::env::var("TEST_SECRET_KEY").ok()
}

/// channel ID を生成する。
///
/// e2e-tests と同じく、ログや Sora 側でどのテストの接続かを識別できるよう
/// prefix と suffix を channel ID に含める。
pub fn generate_channel_id() -> String {
    let prefix =
        std::env::var("TEST_CHANNEL_ID_PREFIX").unwrap_or_else(|_| "sumomo-test".to_string());
    let suffix = std::env::var("TEST_CHANNEL_ID_SUFFIX").unwrap_or_default();
    let random = shiguredo_webrtc::random_bytes(8);
    let hex: String = random.iter().map(|b| format!("{b:02x}")).collect();
    format!("{prefix}{hex}{suffix}")
}

/// access_token (JWT) を生成する。
///
/// channel_id と exp を含む payload に HMAC-SHA256 で署名する。
/// e2e-tests の `generate_access_token` と同じ形式。
fn generate_access_token(channel_id: &str, secret: &str) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("システム時刻の取得に失敗しました")
        .as_secs();
    let exp = now + 300;

    let payload = nojson::object(|f| {
        f.member("channel_id", channel_id)?;
        f.member("exp", exp)
    })
    .to_string();

    let header = r#"{"alg":"HS256","typ":"JWT"}"#;

    let signing_input = format!(
        "{}.{}",
        Base64UrlUnpadded::encode_string(header.as_bytes()),
        Base64UrlUnpadded::encode_string(payload.as_bytes()),
    );

    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    let signature = hmac::sign(&key, signing_input.as_bytes());

    format!(
        "{}.{}",
        signing_input,
        Base64UrlUnpadded::encode_string(signature.as_ref())
    )
}

/// access_token を含む metadata JSON 文字列を生成する。
fn build_metadata_with_access_token(access_token: &str) -> String {
    nojson::object(|f| f.member("access_token", access_token)).to_string()
}

impl SumomoOutput {
    /// child output から signaling URL を除去した assertion message を作る。
    pub fn message(&self, urls: &[String]) -> String {
        let stdout = redact_signaling_urls(&self.stdout, urls);
        let stderr = redact_signaling_urls(&self.stderr, urls);
        // access_token を含む行は credential 漏洩の恐れがあるため行ごと除去する。
        let stdout = redact_access_token_lines(&stdout);
        let stderr = redact_access_token_lines(&stderr);
        format!(
            "exit: {}\n--- stdout ---\n{}\n--- stderr ---\n{}",
            self.status, stdout, stderr,
        )
    }
}

/// 出力から signaling URL を除去する。
fn redact_signaling_urls(output: &str, urls: &[String]) -> String {
    let mut result = output.to_string();
    for url in urls {
        result = result.replace(url, "<signaling-url>");
    }
    result
}

/// access_token を含む行を除去する。
fn redact_access_token_lines(output: &str) -> String {
    output
        .lines()
        .filter(|line| !line.contains("access_token"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 通常の CLI 引数を組み立てる。
///
/// `--metadata` は `TEST_SECRET_KEY` が設定されている場合だけ付与する。
pub fn build_cli_args(urls: &[String], channel_id: &str, extra: &[&str]) -> Vec<String> {
    build_cli_args_with_role(urls, channel_id, "recvonly", extra)
}

/// role を指定して CLI 引数を組み立てる。
///
/// `--metadata` は `TEST_SECRET_KEY` が設定されている場合だけ付与する。
pub fn build_cli_args_with_role(
    urls: &[String],
    channel_id: &str,
    role: &str,
    extra: &[&str],
) -> Vec<String> {
    let mut args = vec![
        "--signaling-url".to_string(),
        urls.join(","),
        "--channel-id".to_string(),
        channel_id.to_string(),
        "--role".to_string(),
        role.to_string(),
    ];
    if let Some(secret) = secret_key() {
        let access_token = generate_access_token(channel_id, &secret);
        let metadata = build_metadata_with_access_token(&access_token);
        args.push("--metadata".to_string());
        args.push(metadata);
    }
    args.extend(extra.iter().map(|s| s.to_string()));
    args
}
