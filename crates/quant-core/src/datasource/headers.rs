use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde::{de::DeserializeOwned, Serialize};

use crate::domain::AppError;

pub(super) const SINA_REFERER: &str = "https://finance.sina.com.cn";
pub(super) const TENCENT_REFERER: &str = "https://gu.qq.com";
pub(super) const EASTMONEY_REFERER: &str = "https://quote.eastmoney.com/";
pub(super) const CLS_REFERER: &str = "https://www.cls.cn/";
pub(super) const THS_REFERER: &str = "https://d.10jqka.com.cn/";

/// Pool of realistic browser User-Agent strings (Windows Chrome/Edge/Firefox)
const USER_AGENTS: &[&str] = &[
    // Chrome 131 on Windows 10
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
    // Chrome 130 on Windows 10
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36",
    // Edge 131 on Windows 10
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0",
    // Chrome 129 on Windows 11
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/129.0.0.0 Safari/537.36",
    // Firefox 133 on Windows 10
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:133.0) Gecko/20100101 Firefox/133.0",
    // Chrome 128 on Windows 10
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/128.0.0.0 Safari/537.36",
    // Edge 130 on Windows 10
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36 Edg/130.0.0.0",
];

static UA_COUNTER: AtomicUsize = AtomicUsize::new(0);

fn pick_user_agent() -> &'static str {
    USER_AGENTS[UA_COUNTER.fetch_add(1, Ordering::Relaxed) % USER_AGENTS.len()]
}

/// Intentionally omits Accept / Accept-Encoding / Cache-Control —
/// these can break JSON APIs (Tencent kline etc.) that don't expect browser content negotiation.
fn with_browser_headers(req: reqwest::RequestBuilder, referer: &str) -> reqwest::RequestBuilder {
    req.header("User-Agent", pick_user_agent())
        .header("Referer", referer)
        .header("Connection", "keep-alive")
}

async fn send_ok(
    mut req: reqwest::RequestBuilder,
    referer: &str,
    source: &str,
    label: &str,
    timeout: Option<Duration>,
) -> Result<reqwest::Response, AppError> {
    if !referer.is_empty() {
        req = with_browser_headers(req, referer);
    }
    if let Some(t) = timeout {
        req = req.timeout(t);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| AppError::network(source, format!("{label}请求失败: {e:#}")))?;
    if !resp.status().is_success() {
        return Err(AppError::network(source, format!("{label} HTTP {}", resp.status())));
    }
    Ok(resp)
}

pub(super) async fn http_get_gbk(
    url: &str,
    referer: &str,
    source: &str,
    label: &str,
) -> Result<String, AppError> {
    let bytes = send_ok(super::shared_client().get(url), referer, source, label, None)
        .await?
        .bytes()
        .await
        .map_err(|e| AppError::network(source, format!("{label}读取失败: {e:#}")))?;
    Ok(encoding_rs::GBK.decode(&bytes).0.into_owned())
}

pub(super) async fn http_get_text(
    url: &str,
    referer: &str,
    source: &str,
    label: &str,
    timeout: Option<Duration>,
) -> Result<String, AppError> {
    send_ok(super::shared_client().get(url), referer, source, label, timeout)
        .await?
        .text()
        .await
        .map_err(|e| AppError::network(source, format!("{label}读取失败: {e:#}")))
}

pub(super) async fn http_get_json<T: DeserializeOwned>(
    url: &str,
    referer: &str,
    source: &str,
    label: &str,
    timeout: Option<Duration>,
) -> Result<T, AppError> {
    send_ok(super::shared_client().get(url), referer, source, label, timeout)
        .await?
        .json()
        .await
        .map_err(|e| AppError::parse(source, format!("{label}解析失败: {e}")))
}

pub(super) async fn http_post_json<T: DeserializeOwned, B: Serialize>(
    url: &str,
    body: &B,
    source: &str,
    label: &str,
) -> Result<T, AppError> {
    send_ok(super::shared_client().post(url).json(body), "", source, label, None)
        .await?
        .json()
        .await
        .map_err(|e| AppError::parse(source, format!("{label}解析失败: {e}")))
}
