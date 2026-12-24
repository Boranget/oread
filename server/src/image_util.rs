//! 图片回源的纯函数工具：不依赖路由层，图片代理与后台下载共用。
//!
//! 这些函数原先散在 `routes::image_*`，被 `image_fetch` 反向引用，导致
//! 「路由依赖下载层、下载层又依赖路由」的环。搬到这里后依赖方向固定为
//! `routes → image_util`、`image_fetch → image_util`。

use std::collections::HashMap;

use crate::entities::BookSource;
use crate::req;

/// 按书源 header 配置拼出图片请求头，并补上 Referer / Accept 默认值。
pub fn source_referer(
    source: &BookSource,
    chapter_url: Option<&str>,
    book_url: Option<&str>,
) -> HashMap<String, String> {
    // 与正文请求一致：支持 JSON / 多行 / `@js:` 三种 header 形式
    let mut h = req::source_headers(source, &source.book_source_url);
    let referer = chapter_url
        .map(str::trim)
        .filter(|s| !s.is_empty() && (s.starts_with("http://") || s.starts_with("https://")))
        .or_else(|| {
            book_url
                .map(str::trim)
                .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
        });
    if let Some(r) = referer {
        h.insert("Referer".to_string(), r.to_string());
    }
    // 墨水屏只认 JPEG/PNG/GIF：显式声明偏好，部分 CDN 会据此返回 JPEG 而不是 WebP
    if !h.keys().any(|k| k.eq_ignore_ascii_case("accept")) {
        h.insert(
            "Accept".to_string(),
            "image/jpeg,image/png,image/gif,image/*;q=0.8,*/*;q=0.1".to_string(),
        );
    }
    h
}

/// 按魔数嗅探解码后的图片类型（加密源上游常返回 application/octet-stream）。
pub fn sniff_image_mime(bytes: &[u8]) -> &'static str {
    match image::guess_format(bytes) {
        Ok(image::ImageFormat::Jpeg) => "image/jpeg",
        Ok(image::ImageFormat::Png) => "image/png",
        Ok(image::ImageFormat::Gif) => "image/gif",
        Ok(image::ImageFormat::WebP) => "image/webp",
        Ok(image::ImageFormat::Bmp) => "image/bmp",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniff_recognises_png_magic() {
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
        assert_eq!(sniff_image_mime(png), "image/png");
    }

    #[test]
    fn sniff_falls_back_to_octet_stream() {
        assert_eq!(
            sniff_image_mime(b"not an image"),
            "application/octet-stream"
        );
    }

    #[test]
    fn referer_prefers_chapter_url() {
        let source = BookSource::default();
        let h = source_referer(
            &source,
            Some("https://a.test/c/1"),
            Some("https://a.test/b"),
        );
        assert_eq!(
            h.get("Referer").map(String::as_str),
            Some("https://a.test/c/1")
        );
        assert!(h.keys().any(|k| k.eq_ignore_ascii_case("accept")));
    }

    #[test]
    fn referer_skips_non_http_chapter_url() {
        let source = BookSource::default();
        let h = source_referer(&source, Some("file:///tmp/x"), Some("https://a.test/b"));
        assert_eq!(
            h.get("Referer").map(String::as_str),
            Some("https://a.test/b")
        );
    }
}
