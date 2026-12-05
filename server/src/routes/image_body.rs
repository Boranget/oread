//! 图片代理的 body 部分（move-only 从 image.rs 拆出）。

use axum::http::StatusCode;
use axum::response::Response;
use futures::StreamExt;

use super::image_serve::error_body;

/// 把整段响应体读入内存（受单图上限约束），仅转码路径使用。
// 返回 Err 时直接复用 axum 的 `Response`（几百字节），调用点无需再包一层错误类型；
// 这条路径只在取图失败时走 `?`，装箱/自定义错误类型反而让调用点变复杂。
#[allow(clippy::result_large_err)]
pub(super) async fn collect_image_body(
    resp: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, Response> {
    if let Some(len) = resp.content_length() {
        if len as usize > max_bytes {
            return Err(error_body(
                StatusCode::PAYLOAD_TOO_LARGE,
                "image_too_large",
                &format!("图片大小 {len} 字节，超过上限 {max_bytes} 字节"),
            ));
        }
    }
    let mut raw = resp.bytes_stream();
    let mut buf: Vec<u8> = Vec::new();
    while let Some(chunk) = raw.next().await {
        match chunk {
            Ok(c) => {
                if buf.len() + c.len() > max_bytes {
                    return Err(error_body(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        "image_too_large",
                        &format!("图片超过上限 {max_bytes} 字节，已拒绝转发"),
                    ));
                }
                buf.extend_from_slice(&c);
            }
            Err(e) => {
                return Err(error_body(
                    StatusCode::BAD_GATEWAY,
                    "upstream_error",
                    &format!("读取上游图片失败: {e}"),
                ))
            }
        }
    }
    Ok(buf)
}

/// 图片像素尺寸与头部解析已搬到 `crate::image_dims`：
/// 下载层（`image_fetch`）需要宽高，不该为它反向引用路由模块。
/// 这里保留同名 re-export，`super::image_body::{Dims, parse_dims}` 的旧路径不变。
pub use crate::image_dims::{parse_dims, Dims};
