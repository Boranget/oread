//! 跨路由的业务用例层。
//!
//! 路由只负责参数解析与响应格式；同一份编排（如目录加载/回源/落库）放在这里，
//! 避免 SPA、`/k` 与后台 worker 各复制一份后逐渐漂移。

pub mod chapter;
pub mod comic;
pub mod ingest;
pub mod toc;
