//! 图片回源的可复用入口：后台整本下载与图片代理共用同一套请求/校验逻辑。
//!
//! 代理路径仍保留流式转发（不整图入内存）；本模块用于需要完整字节的场景：
//! - 馆藏漫画 worker 把图片落盘；
//! - 入馆前的体积抽样探测（只取响应头，不读整图）。

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use axum::http::{header, HeaderMap, StatusCode};
use futures::StreamExt;

use crate::entities::BookSource;
use crate::image_dims::parse_dims;
use crate::image_util::{sniff_image_mime, source_referer};
use crate::req;

/// 书源没有显式 `timeout_millisecond` 时的图片回源预算（与图片代理一致）。
const DEFAULT_IMAGE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub struct FetchedImage {
    pub data: Vec<u8>,
    pub mime: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

/// 图片回源能力。
///
/// `AppState` 持有 `Arc<dyn ImageFetcher>`，所以入馆 worker / 封面换图 / 体积预估
/// 都不再直接摸进程级配置：生产注入 `ReqImageFetcher`，测试注入本地 mock。
pub trait ImageFetcher: Send + Sync {
    fn fetch<'a>(
        &'a self,
        source: &'a BookSource,
        url: &'a str,
        referer: Option<&'a str>,
        max_bytes: usize,
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<FetchedImage>> + Send + 'a>>;

    fn probe_size<'a>(
        &'a self,
        source: &'a BookSource,
        url: &'a str,
        referer: Option<&'a str>,
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<Option<u64>>> + Send + 'a>>;
}

/// 生产实现：走 `req` 回源。
pub struct ReqImageFetcher;

impl ImageFetcher for ReqImageFetcher {
    fn fetch<'a>(
        &'a self,
        source: &'a BookSource,
        url: &'a str,
        referer: Option<&'a str>,
        max_bytes: usize,
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<FetchedImage>> + Send + 'a>> {
        Box::pin(fetch_remote(source, url, referer, max_bytes))
    }

    fn probe_size<'a>(
        &'a self,
        source: &'a BookSource,
        url: &'a str,
        referer: Option<&'a str>,
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<Option<u64>>> + Send + 'a>> {
        Box::pin(probe_size_remote(source, url, referer))
    }
}

/// 进程级默认实现（无状态，克隆一次 Arc 即可）。
static DEFAULT_IMAGE_FETCHER: once_cell::sync::Lazy<Arc<dyn ImageFetcher>> =
    once_cell::sync::Lazy::new(|| Arc::new(ReqImageFetcher));

/// 取默认图片回源实现：`AppState` 构造与尚未接入注入的调用点共用一份。
pub fn default_image_fetcher() -> Arc<dyn ImageFetcher> {
    DEFAULT_IMAGE_FETCHER.clone()
}

/// 测试用替身：记录调用并返回固定结果，供需要注入 `AppState.images` 的用例使用。
#[cfg(test)]
#[derive(Default)]
pub struct MockImageFetcher {
    pub fetched: std::sync::Mutex<Vec<(String, usize)>>,
    pub probed: std::sync::Mutex<Vec<String>>,
    pub size: Option<u64>,
    pub image: Vec<u8>,
    pub mime: String,
    /// 非空时 `fetch` 直接返回该错误（用于覆盖失败路径）。
    pub error: Option<String>,
}

#[cfg(test)]
impl ImageFetcher for MockImageFetcher {
    fn fetch<'a>(
        &'a self,
        _source: &'a BookSource,
        url: &'a str,
        _referer: Option<&'a str>,
        max_bytes: usize,
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<FetchedImage>> + Send + 'a>> {
        self.fetched
            .lock()
            .unwrap()
            .push((url.to_string(), max_bytes));
        if let Some(msg) = self.error.clone() {
            return Box::pin(async move { Err(anyhow::anyhow!(msg)) });
        }
        let img = FetchedImage {
            data: self.image.clone(),
            mime: self.mime.clone(),
            width: None,
            height: None,
        };
        Box::pin(async move { Ok(img) })
    }

    fn probe_size<'a>(
        &'a self,
        _source: &'a BookSource,
        url: &'a str,
        _referer: Option<&'a str>,
    ) -> Pin<Box<dyn Future<Output = anyhow::Result<Option<u64>>> + Send + 'a>> {
        self.probed.lock().unwrap().push(url.to_string());
        let size = self.size;
        Box::pin(async move { Ok(size) })
    }
}

fn image_budget(source: &BookSource) -> (Duration, Option<Duration>) {
    match req::source_timeout(source) {
        Some(d) => (d, Some(d)),
        None => (DEFAULT_IMAGE_TIMEOUT, None),
    }
}

/// 完整抓取一张图片；`image_decode` 源返回解密后的字节与嗅探出的真实 MIME。
async fn fetch_remote(
    source: &BookSource,
    url: &str,
    referer: Option<&str>,
    max_bytes: usize,
) -> anyhow::Result<FetchedImage> {
    let parsed = url::Url::parse(url).map_err(|e| anyhow::anyhow!("URL 解析失败: {e}"))?;
    req::ensure_public_url(&parsed, false).await?;
    let hdrs = source_referer(source, referer, None);
    let resp = open(source, url, &hdrs).await?;
    let status = resp.status();
    if !status.is_success() {
        return Err(anyhow::anyhow!("源站返回 {status}"));
    }
    let ct = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let ct_base = ct.split(';').next().unwrap_or("").trim().to_string();
    if !ct_base.to_ascii_lowercase().starts_with("image/") {
        return Err(anyhow::anyhow!("源站返回非图片内容：{ct}"));
    }
    let raw = read_body(resp, max_bytes).await?;
    let (data, mime) = if crate::web_book::has_image_decode(source) {
        let decoded = crate::web_book::decode_image(source, url, raw);
        let mime = sniff_image_mime(&decoded).to_string();
        (decoded, mime)
    } else {
        (raw, ct_base)
    };
    let dims = parse_dims(&data);
    Ok(FetchedImage {
        data,
        mime,
        width: dims.map(|d| d.width),
        height: dims.map(|d| d.height),
    })
}

/// 只探测图片总字节数：优先 `Range: bytes=0-0` 读 `Content-Range`，源站不支持
/// Range 时退化为 `Content-Length`。只用于入馆前的体积估算，不读响应体。
pub async fn probe_size_remote(
    source: &BookSource,
    url: &str,
    referer: Option<&str>,
) -> anyhow::Result<Option<u64>> {
    let parsed = url::Url::parse(url).map_err(|e| anyhow::anyhow!("URL 解析失败: {e}"))?;
    req::ensure_public_url(&parsed, false).await?;
    let mut hdrs = source_referer(source, referer, None);
    hdrs.insert("Range".to_string(), "bytes=0-0".to_string());
    let resp = open(source, url, &hdrs).await?;
    let status = resp.status();
    if status == StatusCode::RANGE_NOT_SATISFIABLE {
        return Ok(content_range_total(resp.headers()));
    }
    if !status.is_success() {
        return Err(anyhow::anyhow!("源站返回 {status}"));
    }
    if let Some(total) = content_range_total(resp.headers()) {
        return Ok(Some(total));
    }
    // 206 的 Content-Length 是这一片（1 字节）的长度，不能当总大小。
    if status == StatusCode::PARTIAL_CONTENT {
        return Ok(None);
    }
    Ok(resp.content_length())
}

async fn open(
    source: &BookSource,
    url: &str,
    hdrs: &std::collections::HashMap<String, String>,
) -> anyhow::Result<reqwest::Response> {
    let (budget, src_timeout) = image_budget(source);
    let opened = tokio::time::timeout(
        budget,
        req::open_stream_for_source_timed(
            url,
            hdrs,
            false,
            src_timeout,
            Some(&source.book_source_url),
            req::source_limit(source),
        ),
    )
    .await
    .map_err(|_| anyhow::anyhow!("图片回源超时（{}s）", budget.as_secs()))?
    .map_err(|e| anyhow::anyhow!("图片回源失败: {e}"))?;
    Ok(opened.response)
}

async fn read_body(resp: reqwest::Response, max_bytes: usize) -> anyhow::Result<Vec<u8>> {
    if let Some(len) = resp.content_length() {
        if len as usize > max_bytes {
            return Err(anyhow::anyhow!(
                "图片大小 {len} 字节，超过上限 {max_bytes} 字节"
            ));
        }
    }
    let mut raw = resp.bytes_stream();
    let mut buf: Vec<u8> = Vec::new();
    while let Some(chunk) = raw.next().await {
        let c = chunk.map_err(|e| anyhow::anyhow!("读取上游图片失败: {e}"))?;
        if buf.len() + c.len() > max_bytes {
            return Err(anyhow::anyhow!("图片超过上限 {max_bytes} 字节，已拒绝转发"));
        }
        buf.extend_from_slice(&c);
    }
    Ok(buf)
}

fn content_range_total(headers: &HeaderMap) -> Option<u64> {
    let raw = headers.get(header::CONTENT_RANGE)?.to_str().ok()?;
    raw.rsplit_once('/')?.1.trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn mock_image_fetcher_is_usable_through_dyn_trait() {
        let mock = Arc::new(MockImageFetcher {
            image: vec![1, 2, 3],
            mime: "image/png".into(),
            size: Some(99),
            ..Default::default()
        });
        let fetcher: Arc<dyn ImageFetcher> = mock.clone();
        let source = BookSource::default();
        let got = fetcher
            .fetch(&source, "https://a.test/1.png", None, 1024)
            .await
            .unwrap();
        assert_eq!(got.mime, "image/png");
        assert_eq!(got.data, vec![1, 2, 3]);
        let size = fetcher
            .probe_size(&source, "https://a.test/1.png", None)
            .await
            .unwrap();
        assert_eq!(size, Some(99));
        assert_eq!(mock.fetched.lock().unwrap().len(), 1);
        assert_eq!(mock.probed.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn mock_image_fetcher_can_fail_on_demand() {
        let mock = MockImageFetcher {
            error: Some("boom".into()),
            ..Default::default()
        };
        let source = BookSource::default();
        let err = mock
            .fetch(&source, "https://a.test/1.png", None, 16)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("boom"));
        assert_eq!(mock.fetched.lock().unwrap().len(), 1);
    }

    #[test]
    fn default_image_fetcher_is_a_shared_singleton() {
        let a = default_image_fetcher();
        let b = default_image_fetcher();
        assert!(Arc::ptr_eq(&a, &b));
    }

    #[test]
    fn content_range_total_parses_partial_and_unsatisfied() {
        let mut h = HeaderMap::new();
        h.insert(header::CONTENT_RANGE, "bytes 0-0/12345".parse().unwrap());
        assert_eq!(content_range_total(&h), Some(12345));
        h.insert(header::CONTENT_RANGE, "bytes */99".parse().unwrap());
        assert_eq!(content_range_total(&h), Some(99));
        h.insert(header::CONTENT_RANGE, "bytes 0-0/*".parse().unwrap());
        assert_eq!(content_range_total(&h), None);
    }
}
