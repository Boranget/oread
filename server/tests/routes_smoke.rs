//! 路由级冒烟测试（phase 2.2）：
//! 用 `axum::Router` + `tower::ServiceExt::oneshot` 直接打路由，不监听端口、不碰真实 data。
//!
//! 覆盖范围逐步扩大：健康检查、未登录拦截、注册/登录、普通用户只读、管理员接口。
//! 后续按计划补 sources CRUD、搜索 job、toc/content、progress、settings、export 与 `/k`。

use std::path::{Path, PathBuf};

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::response::Response;
use boranlib::config::Config;
use boranlib::entities::BookChapter;
use boranlib::library_store::{text_blocks, write as store_write, Store};
use boranlib::{db, routes};
use serde_json::Value;
use sqlx::SqlitePool;
use tower::ServiceExt;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "boranlib-smoke-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn test_config(dir: &Path) -> Config {
    let mut cfg = Config::from_env();
    cfg.data_dir = dir.display().to_string();
    cfg.web_dir = dir.join("web").display().to_string();
    cfg.db_backup_keep = 1;
    cfg.migration_repair = true;
    // 冒烟测试固定按开发语义跑，避免本机环境变量把 bootstrap 口令校验切到生产。
    cfg.production = false;
    // 测试夹具用自助注册造普通账号；生产默认关闭（见 auth::register）。
    cfg.allow_registration = true;
    cfg
}

async fn test_app(tag: &str) -> (axum::Router, SqlitePool, PathBuf) {
    let dir = temp_dir(tag);
    let cfg = test_config(&dir);
    let shared = db::init_shared(&cfg).await.expect("初始化共享库");
    let library = db::init_library(&cfg).await.expect("初始化馆藏库");
    (
        routes::build_router(shared.clone(), library, cfg),
        shared,
        dir,
    )
}

/// 在当前测试数据目录里建书目骨架并同步索引。
///
/// 元数据以书目录为权威，路由只读索引；只往 `library_books` 插状态行是不够的。
async fn seed_meta(store: &Store, book_url: &str, seed: boranlib::library_store::meta::Seed) {
    boranlib::library_store::meta::ensure(store, book_url, &seed)
        .await
        .unwrap();
    boranlib::library_store::index::sync_book(store, book_url).await;
}

async fn body_json(resp: Response) -> Value {
    let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .expect("读取响应体");
    serde_json::from_slice(&bytes).unwrap_or_else(|e| {
        panic!(
            "响应不是 JSON: {e}; body={}",
            String::from_utf8_lossy(&bytes)
        )
    })
}

fn json_post(uri: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn authed_get(uri: &str, token: &str) -> Request<Body> {
    Request::builder()
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap()
}

fn authed_post(uri: &str, body: &str, token: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::from(body.to_string()))
        .unwrap()
}

/// 单文件 multipart 上传；`file_name` 只用于 Content-Disposition，不参与落盘路径。
fn multipart_upload(
    uri: &str,
    file_name: &str,
    content_type: &str,
    bytes: Vec<u8>,
    token: &str,
) -> Request<Body> {
    const BOUNDARY: &str = "----oread-smoke-upload-boundary";
    let mut body = Vec::with_capacity(bytes.len() + 512);
    body.extend_from_slice(
        format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{file_name}\"\r\n\
             Content-Type: {content_type}\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(&bytes);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    Request::builder()
        .method("POST")
        .uri(uri)
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::from(body))
        .unwrap()
}

fn cbz_upload(file_name: &str, bytes: Vec<u8>, token: &str) -> Request<Body> {
    multipart_upload(
        "/api/library/import/cbz",
        file_name,
        "application/vnd.comicbook+zip",
        bytes,
        token,
    )
}

fn png_bytes(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(w, h, image::Rgba([255, 0, 0, 255]));
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

fn write_cbz(path: &Path, files: &[(&str, Vec<u8>)]) {
    use std::io::Write;
    let file = std::fs::File::create(path).unwrap();
    let mut zip = zip::ZipWriter::new(file);
    let opts =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, data) in files {
        zip.start_file(*name, opts).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap();
}

fn authed_delete(uri: &str, token: &str) -> Request<Body> {
    Request::builder()
        .method("DELETE")
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap()
}

/// 注册后直接提权并重新登录，返回管理员 token。
async fn register_admin(app: &axum::Router, pool: &SqlitePool, username: &str) -> String {
    register(app, username).await;
    sqlx::query("UPDATE users SET role = 'admin' WHERE username = ?1")
        .bind(username)
        .execute(pool)
        .await
        .unwrap();
    let resp = app
        .clone()
        .oneshot(json_post(
            "/api/auth/login",
            &format!(r#"{{"username":"{username}","password":"secret123"}}"#),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "管理员重新登录");
    body_json(resp).await["token"]
        .as_str()
        .expect("admin token")
        .to_string()
}

async fn register(app: &axum::Router, username: &str) -> String {
    let resp = app
        .clone()
        .oneshot(json_post(
            "/api/auth/register",
            &format!(r#"{{"username":"{username}","password":"secret123"}}"#),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "注册 {username}");
    body_json(resp).await["token"]
        .as_str()
        .expect("token")
        .to_string()
}

#[tokio::test]
async fn healthz_returns_ok_without_auth() {
    let (app, _pool, dir) = test_app("healthz").await;
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    assert_eq!(body["ok"], true, "healthz: {body}");
    assert!(body["content_cache"].is_object(), "healthz: {body}");
    for key in [
        "hits",
        "misses",
        "hit_rate",
        "saves",
        "evictions",
        "evicted_rows",
    ] {
        assert!(
            body["content_cache"][key].is_number(),
            "缺少 content_cache.{key}: {body}"
        );
    }
    let _ = std::fs::remove_dir_all(dir);
}

// 馆藏监控：/api/healthz 暴露分层占用（不设上限）；临时缓存清理仅管理员。
#[tokio::test]
async fn cache_usage_and_trim_are_admin_only() {
    let (app, pool, dir) = test_app("cache-trim").await;
    let token = register_admin(&app, &pool, "trimmer").await;

    let resp = app
        .clone()
        .oneshot(authed_get("/api/healthz", &token))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    assert_eq!(body["cache"]["collection"]["books"], 0, "{body}");
    assert_eq!(body["cache"]["temp"]["books"], 0, "{body}");
    assert!(body["cache"]["books"].is_array(), "缺少按书占用: {body}");

    let resp = app
        .clone()
        .oneshot(authed_post("/api/book/cache/trim", "{}", &token))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    assert_eq!(body["ok"], true, "trim: {body}");
    assert_eq!(body["deleted"], 0, "空缓存无需清理: {body}");
    assert_eq!(
        body["used_bytes_before"], body["used_bytes_after"],
        "未删除时前后占用应一致: {body}"
    );

    // 普通用户不能清理全局缓存、回收临时缓存，也不能发起整本抓取。
    let user = register(&app, "cacheuser").await;
    for (uri, payload) in [
        ("/api/book/cache/trim", "{}"),
        ("/api/book/cache/clear", "{}"),
        ("/api/book/cache/clear", r#"{"book_id":"book-1"}"#),
        ("/api/book/cache-all", r#"{"book_url":"book-1"}"#),
    ] {
        let resp = app
            .clone()
            .oneshot(authed_post(uri, payload, &user))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN, "{uri} {payload}");
    }

    // 管理员可以进入整本抓取流程；空目录应返回业务错误而不是 403。
    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/book/cache-all",
            r#"{"book_url":"book-1"}"#,
            &token,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    let _ = std::fs::remove_dir_all(dir);
}

// 响应编码层只挂在 `/k`：/k/login 的 HTML 走 gzip，API 热路径（/healthz）保持 identity。
#[tokio::test]
async fn kindle_pages_are_gzipped_but_api_stays_identity() {
    let (app, _pool, dir) = test_app("gzip").await;
    let plain = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/k/login")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(
        plain.headers().get(header::CONTENT_ENCODING).is_none(),
        "未声明 accept-encoding 时不应压缩"
    );
    let gz = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/k/login")
                .header(header::ACCEPT_ENCODING, "gzip")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(gz.status(), StatusCode::OK);
    assert_eq!(
        gz.headers()
            .get(header::CONTENT_ENCODING)
            .map(|v| v.to_str().unwrap()),
        Some("gzip")
    );
    assert!(
        gz.headers().contains_key(header::VARY),
        "压缩响应应带 Vary，避免缓存串味"
    );
    // API 热路径不压缩：压缩层只挂在 /k，避免 /healthz 与搜索结果多付 gzip CPU。
    let api = app
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .header(header::ACCEPT_ENCODING, "gzip")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(
        api.headers().get(header::CONTENT_ENCODING).is_none(),
        "API 热路径不应带 content-encoding"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn protected_api_rejects_missing_token() {
    let (app, _pool, dir) = test_app("auth").await;
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/api/sources")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn register_login_and_read_sources() {
    let (app, _pool, dir) = test_app("login").await;
    let token = register(&app, "alice").await;

    // 注册返回的 token 可直接访问只读接口。
    let resp = app
        .clone()
        .oneshot(authed_get("/api/sources", &token))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(body_json(resp).await, Value::Array(Vec::new()));

    // 再走一次登录，确认口令哈希与 token 签发链路。
    let resp = app
        .clone()
        .oneshot(json_post(
            "/api/auth/login",
            r#"{"username":"alice","password":"secret123"}"#,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let login_token = body_json(resp).await["token"]
        .as_str()
        .expect("token")
        .to_string();
    let resp = app
        .oneshot(authed_get("/api/sources", &login_token))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn regular_user_cannot_write_sources() {
    let (app, _pool, dir) = test_app("forbidden").await;
    let token = register(&app, "bob").await;

    let mut req = json_post("/api/sources", "{}");
    req.headers_mut().insert(
        header::AUTHORIZATION,
        format!("Bearer {token}").parse().expect("auth header"),
    );
    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn admin_sources_crud_and_export() {
    let (app, pool, dir) = test_app("sources-crud").await;
    let token = register_admin(&app, &pool, "dave").await;
    let url = "https://smoke.example";
    let body = format!(
        r#"{{"book_source_url":"{url}","book_source_name":"Smoke Source","search_url":"{url}/search?q={{{{key}}}}"}}"#
    );

    let resp = app
        .clone()
        .oneshot(authed_post("/api/sources", &body, &token))
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::OK,
        "保存书源: {}",
        response_text(resp).await
    );

    let resp = app
        .clone()
        .oneshot(authed_get("/api/sources", &token))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let list = body_json(resp).await;
    assert!(
        list.as_array()
            .is_some_and(|a| a.iter().any(|s| s["book_source_url"] == url)),
        "列表应包含新建书源: {list}"
    );

    let resp = app
        .clone()
        .oneshot(authed_get("/api/sources/export", &token))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let exported = body_json(resp).await;
    assert!(
        exported
            .as_array()
            .is_some_and(|a| a.iter().any(|s| s["bookSourceUrl"] == url)),
        "导出应包含新建书源: {exported}"
    );

    let resp = app
        .clone()
        .oneshot(authed_delete(
            "/api/sources/delete?url=https%3A%2F%2Fsmoke.example",
            &token,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let resp = app
        .oneshot(authed_get("/api/sources", &token))
        .await
        .unwrap();
    let list = body_json(resp).await;
    assert_eq!(list, Value::Array(Vec::new()), "删除后列表应为空");

    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn settings_validation_and_roundtrip() {
    let (app, _pool, dir) = test_app("settings").await;
    let token = register(&app, "erin").await;

    let resp = app
        .clone()
        .oneshot(authed_get("/api/settings", &token))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let defaults = body_json(resp).await;
    assert_eq!(defaults["font_size"], 18, "默认字号: {defaults}");
    assert_eq!(defaults["theme"], "light", "默认主题: {defaults}");

    let resp = app
        .clone()
        .oneshot(authed_post("/api/settings", r#"{"font_size":99}"#, &token))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "越界字号应被拒绝");

    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/settings",
            r#"{"font_size":20,"line_height":1.8,"theme":"sepia"}"#,
            &token,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let resp = app
        .oneshot(authed_get("/api/settings", &token))
        .await
        .unwrap();
    let saved = body_json(resp).await;
    assert_eq!(saved["font_size"], 20);
    assert_eq!(saved["theme"], "sepia");
    assert_eq!(saved["line_height"], 1.8);

    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn bookshelf_progress_roundtrip() {
    let (app, _pool, dir) = test_app("progress").await;
    let token = register(&app, "frank").await;
    let book = "https://book.example/smoke-1";

    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/bookshelf",
            &format!(r#"{{"book_id":"{book}","name":"Smoke Book","author":"Tester"}}"#),
            &token,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/bookshelf/progress",
            &format!(
                r#"{{"book_id":"{book}","chapter_index":3,"position":0.5,"total_chapters":10}}"#
            ),
            &token,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "写入进度");

    let resp = app
        .clone()
        .oneshot(authed_get(
            "/api/bookshelf/progress?book_id=https%3A%2F%2Fbook.example%2Fsmoke-1",
            &token,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let progress = body_json(resp).await;
    assert_eq!(progress["chapter_index"], 3, "进度: {progress}");
    assert_eq!(progress["position"], 0.5, "进度: {progress}");

    let resp = app
        .oneshot(authed_get("/api/bookshelf", &token))
        .await
        .unwrap();
    let shelf = body_json(resp).await;
    assert!(
        shelf
            .as_array()
            .is_some_and(|a| a.iter().any(|b| b["book_id"] == book)),
        "书架应包含新书: {shelf}"
    );

    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn search_job_lifecycle_without_sources() {
    let (app, _pool, dir) = test_app("search-job").await;
    let token = register(&app, "gina").await;

    let resp = app
        .clone()
        .oneshot(authed_get("/api/search/start?key=smoke", &token))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let started = body_json(resp).await;
    let job_id = started["job_id"].as_str().expect("job_id").to_string();
    assert_eq!(started["source_total"], 0, "没有书源: {started}");

    let resp = app
        .clone()
        .oneshot(authed_get(
            &format!("/api/search/result?job_id={job_id}&page=1"),
            &token,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let result = body_json(resp).await;
    assert_eq!(
        result["books"].as_array().map(Vec::len),
        Some(0),
        "空源搜索应返回空结果: {result}"
    );
    assert_eq!(result["status"], "done", "空源任务应立即结束: {result}");

    // 任务列表：内存 + 数据库合并后应能看到刚结束的任务。
    let resp = app
        .clone()
        .oneshot(authed_get("/api/search/jobs", &token))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let jobs = body_json(resp).await;
    assert!(
        jobs["jobs"].as_array().is_some_and(|a| a
            .iter()
            .any(|j| j["job_id"] == job_id.as_str() && j["status"] == "done")),
        "任务列表应包含刚结束的任务: {jobs}"
    );

    // 已完成任务取消是幂等的（不报错、不改变状态）。
    let resp = app
        .clone()
        .oneshot(authed_post(
            &format!("/api/search/jobs/cancel?job_id={job_id}"),
            "",
            &token,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(body_json(resp).await["already_finished"], true);

    // 移除后：列表与结果接口都不再返回（内存与数据库同时删除）。
    let resp = app
        .clone()
        .oneshot(authed_delete(
            &format!("/api/search/jobs?job_id={job_id}"),
            &token,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(body_json(resp).await["removed"], true);

    let resp = app
        .clone()
        .oneshot(authed_get(
            &format!("/api/search/result?job_id={job_id}&page=1"),
            &token,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);

    let resp = app
        .oneshot(authed_get("/api/search/jobs", &token))
        .await
        .unwrap();
    let jobs = body_json(resp).await;
    assert!(
        jobs["jobs"]
            .as_array()
            .is_none_or(|a| a.iter().all(|j| j["job_id"] != job_id.as_str())),
        "移除后列表不应再包含任务: {jobs}"
    );

    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn kindle_redirects_to_login_without_session() {
    let (app, _pool, dir) = test_app("kindle-auth").await;

    let resp = app
        .clone()
        .oneshot(Request::builder().uri("/k").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        resp.headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok()),
        Some("/k/login")
    );

    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/k/login")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), 256 * 1024)
        .await
        .unwrap();
    let html = String::from_utf8_lossy(&body);
    assert!(html.contains("<form"), "登录页应包含表单: {html}");

    // 手机视口：登录页必须跟着 vw/vh 走（旧实现固定 1072 宽，右侧被裁）
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/k/login?vw=390&vh=844")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), 256 * 1024)
        .await
        .unwrap();
    let html = String::from_utf8_lossy(&body);
    assert!(html.contains("content=\"width=390,"), "{html}");
    assert!(html.contains("height:844px"), "文档高跟随 vh：{html}");
    assert!(html.contains("width=\"318\""), "表单宽度取内容宽：{html}");
    assert!(
        html.contains("font-size:16px;line-height:26px"),
        "正文字号按统一比例缩到 50%：{html}"
    );
    assert!(
        !html.contains("width=\"928\""),
        "手机不得渲染 928 宽表单：{html}"
    );

    let _ = std::fs::remove_dir_all(dir);
}

/// `/k` 搜索必须走后台任务：首请求 303 到 `job=`，任务页从快照渲染，
/// 完成后不再自动刷新，且翻页/字号链接都保留 job，避免每次翻页重新搜索。
#[tokio::test]
async fn kindle_search_creates_job_and_renders_snapshot() {
    let (app, _pool, dir) = test_app("kindle-search-job").await;
    let username = "ksearch";
    register(&app, username).await;

    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/k/login")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(format!(
                    "username={username}&password=secret123"
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::SEE_OTHER);
    let cookie = resp
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .expect("登录应写入 k_session")
        .split(';')
        .next()
        .unwrap()
        .to_string();
    assert!(cookie.starts_with("k_session="), "cookie: {cookie}");

    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/k/search?key=abc")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::SEE_OTHER);
    let location = resp
        .headers()
        .get(header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .expect("搜索应 303 到任务页")
        .to_string();
    assert!(
        location.starts_with("/k/search?job="),
        "首请求应创建任务: {location}"
    );

    // 空库没有可搜索的源：任务立即完成，任务页应直接渲染快照结论。
    let mut last = String::new();
    let mut rendered = false;
    for _ in 0..20 {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(&location)
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        last = String::from_utf8_lossy(&bytes).to_string();
        if last.contains("当前没有可搜索的源") {
            rendered = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(rendered, "任务页未渲染结果快照: {last}");
    assert!(
        !last.contains("http-equiv=\"refresh\""),
        "任务完成后不应继续自动刷新"
    );
    assert!(last.contains("job="), "任务页链接必须保留 job 参数: {last}");

    // 不存在的任务必须走共享库查询并给出明确文案（而不是数据库错误页）。
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/k/search?job=missing-job")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let html = String::from_utf8_lossy(&bytes);
    assert!(
        html.contains("搜索任务不存在或已过期"),
        "不存在的任务应给出过期文案: {html}"
    );

    let _ = std::fs::remove_dir_all(dir);
}

/// 目录/正文冒烟用的固定抓取实现：不联网，按 URL 返回 fixture HTML。
struct MockFetcher {
    /// 正文 URL（/c1）被真实抓取的次数，用于验证 single-flight 合并。
    content_calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl boranlib::web_book::Fetcher for MockFetcher {
    fn fetch<'a>(
        &'a self,
        url: &'a str,
        _method: &'a str,
        _headers: &'a std::collections::HashMap<String, String>,
        _body: Option<&'a str>,
        _source_key: &'a str,
        _timeout: Option<std::time::Duration>,
        _limit: boranlib::req::SourceLimit,
    ) -> boranlib::web_book::FetchFuture<'a> {
        Box::pin(async move {
            if url == "https://mock.example/c1" {
                self.content_calls
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                // 留出并发窗口，确保并发请求真的重叠，single-flight 才可被验证。
                tokio::time::sleep(std::time::Duration::from_millis(80)).await;
            }
            let html = match url {
                "https://mock.example/book/1" => {
                    "<html><body><ul>\
                     <li class=\"c\"><a href=\"/c1\">第一章</a></li>\
                     <li class=\"c\"><a href=\"/c2\">第二章</a></li>\
                     </ul></body></html>"
                }
                // 详情页本身没有章节列表，目录地址在 `ruleBookInfo.tocUrl` 里。
                "https://mock.example/book/2" => {
                    "<html><body><div class=\"toc\"><a href=\"/book/2/toc\">目录</a></div></body></html>"
                }
                "https://mock.example/book/2/toc" => {
                    "<html><body><ul>\
                     <li class=\"c\"><a href=\"/c1\">第一章</a></li>\
                     <li class=\"c\"><a href=\"/c2\">第二章</a></li>\
                     </ul></body></html>"
                }
                "https://mock.example/c1" => {
                    "<html><body><div id=\"content\"><p>正文一</p><p>正文二</p></div></body></html>"
                }
                other => anyhow::bail!("unexpected url: {other}"),
            };
            Ok(html.to_string())
        })
    }
}

#[tokio::test]
async fn toc_and_content_routes_with_injected_fetcher() {
    let dir = temp_dir("toc-content");
    let cfg = test_config(&dir);
    let shared = db::init_shared(&cfg).await.expect("初始化共享库");
    let library = db::init_library(&cfg).await.expect("初始化馆藏库");
    let app = routes::build_router_with_fetcher(
        shared.clone(),
        library,
        cfg,
        std::sync::Arc::new(MockFetcher {
            content_calls: Default::default(),
        }),
    );
    let token = register_admin(&app, &shared, "erin").await;

    let source = r#"{
        "book_source_url":"https://mock.example",
        "book_source_name":"Mock",
        "rule_toc":{
            "chapter_list":"class.c",
            "chapter_name":"tag.a@text",
            "chapter_url":"tag.a@href"
        },
        "rule_content":{"content":"id.content@html"}
    }"#;
    let resp = app
        .clone()
        .oneshot(authed_post("/api/sources", source, &token))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "导入书源");

    let toc_uri = "/api/book/toc?source=https%3A%2F%2Fmock.example\
        &book_url=https%3A%2F%2Fmock.example%2Fbook%2F1&use_replace=0";
    let resp = app
        .clone()
        .oneshot(authed_get(toc_uri, &token))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "目录路由");
    let toc = body_json(resp).await;
    let chapters = toc.as_array().expect("目录为数组");
    assert_eq!(chapters.len(), 2, "fixture 两章: {toc}");
    assert_eq!(chapters[0]["title"], "第一章");
    assert_eq!(chapters[0]["url"], "https://mock.example/c1");
    assert_eq!(chapters[1]["url"], "https://mock.example/c2");

    let content_uri = "/api/book/content?source=https%3A%2F%2Fmock.example\
        &chapter_url=https%3A%2F%2Fmock.example%2Fc1\
        &book_url=https%3A%2F%2Fmock.example%2Fbook%2F1&use_replace=0";
    let resp = app
        .clone()
        .oneshot(authed_get(content_uri, &token))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "正文路由");
    let content = body_json(resp).await;
    assert!(
        content.get("content").is_none(),
        "正文响应不再返回 content 字段: {content}"
    );
    let blocks = content["blocks"].as_array().expect("正文应返回 blocks");
    assert!(!blocks.is_empty(), "blocks 不应为空: {content}");
    let text = blocks_text(&content);
    assert!(
        text.contains("正文一"),
        "正文应包含 fixture 内容: {content}"
    );

    // 书籍地址是必需上下文：只传章节不再服务端反查，直接返回明确错误码。
    let resp = app
        .clone()
        .oneshot(authed_get(
            "/api/book/content?source=https%3A%2F%2Fmock.example\
             &chapter_url=https%3A%2F%2Fmock.example%2Fc1&use_replace=0",
            &token,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "缺少 book_url");
    let err = body_json(resp).await;
    assert_eq!(err["error"], "missing_book_url", "{err}");

    let _ = std::fs::remove_dir_all(dir);
}

/// 首次打开新书时目录接口先于详情完成：`toc_url` 只能由详情规则给出，
/// 目录接口必须自己补一次详情，不能把详情页当目录页解析出 0 章。
#[tokio::test]
async fn toc_resolves_toc_url_from_book_info_when_missing() {
    let dir = temp_dir("toc-from-info");
    let cfg = test_config(&dir);
    let shared = db::init_shared(&cfg).await.expect("初始化共享库");
    let library = db::init_library(&cfg).await.expect("初始化馆藏库");
    let app = routes::build_router_with_fetcher(
        shared.clone(),
        library.clone(),
        cfg,
        std::sync::Arc::new(MockFetcher {
            content_calls: Default::default(),
        }),
    );
    let token = register_admin(&app, &shared, "grace").await;

    let source = r#"{
        "book_source_url":"https://mock.example",
        "book_source_name":"Mock",
        "rule_book_info":{"toc_url":"class.toc@tag.a@href"},
        "rule_toc":{
            "chapter_list":"class.c",
            "chapter_name":"tag.a@text",
            "chapter_url":"tag.a@href"
        }
    }"#;
    let resp = app
        .clone()
        .oneshot(authed_post("/api/sources", source, &token))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "导入书源");

    let toc_uri = "/api/book/toc?source=https%3A%2F%2Fmock.example\
        &book_url=https%3A%2F%2Fmock.example%2Fbook%2F2&use_replace=0";
    let resp = app
        .clone()
        .oneshot(authed_get(toc_uri, &token))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "目录路由");
    let toc = body_json(resp).await;
    let chapters = toc.as_array().expect("目录为数组");
    assert_eq!(chapters.len(), 2, "应补详情后从目录页解析两章: {toc}");
    assert_eq!(chapters[0]["url"], "https://mock.example/c1");

    let toc_url: Option<String> =
        sqlx::query_scalar("SELECT toc_url FROM library_books WHERE book_url = ?1")
            .bind("https://mock.example/book/2")
            .fetch_optional(&library)
            .await
            .unwrap();
    assert_eq!(
        toc_url.as_deref(),
        Some("https://mock.example/book/2/toc"),
        "详情解析出的目录地址应回写书目"
    );

    // 试读请求带 source 时必须把来源落库：试读不再排整本任务，worker 不会回填，
    // 刷新页面或从馆藏/详情打开时只能靠这条记录拿到 sourceId。
    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/library/preview",
            r#"{"book_url":"https://mock.example/book/2","source":"https://mock.example"}"#,
            &token,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "试读");
    let (origin, origin_name): (Option<String>, Option<String>) =
        sqlx::query_as("SELECT origin, origin_name FROM library_books WHERE book_url = ?1")
            .bind("https://mock.example/book/2")
            .fetch_one(&library)
            .await
            .unwrap();
    assert_eq!(
        origin.as_deref(),
        Some("https://mock.example"),
        "试读应落库来源"
    );
    assert_eq!(origin_name.as_deref(), Some("Mock"), "试读应落库来源名");

    let _ = std::fs::remove_dir_all(dir);
}

/// 8 个并发同章请求：只有第一个真正抓取，其余等待后命中缓存。
#[tokio::test]
async fn concurrent_content_requests_share_one_fetch() {
    let dir = temp_dir("content-single-flight");
    let cfg = test_config(&dir);
    let shared = db::init_shared(&cfg).await.expect("初始化共享库");
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let library = db::init_library(&cfg).await.expect("初始化馆藏库");
    let app = routes::build_router_with_fetcher(
        shared.clone(),
        library.clone(),
        cfg,
        std::sync::Arc::new(MockFetcher {
            content_calls: calls.clone(),
        }),
    );
    let token = register_admin(&app, &shared, "frank").await;

    let source = r#"{
        "book_source_url":"https://mock.example",
        "book_source_name":"Mock",
        "rule_content":{"content":"id.content@html"}
    }"#;
    let resp = app
        .clone()
        .oneshot(authed_post("/api/sources", source, &token))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "导入书源");

    // 目录是正文唯一副本：先有书目录，首次抓取的正文才落得下来，
    // 后续并发请求才能在闸门后重查目录命中。
    sqlx::query(
        "INSERT INTO library_books (book_url, origin, tier, last_accessed_at) \
         VALUES ('https://mock.example/book/1', 'https://mock.example', 'temp', 1)",
    )
    .execute(&library)
    .await
    .unwrap();
    let store = Store::new(&dir);
    seed_meta(
        &store,
        "https://mock.example/book/1",
        boranlib::library_store::meta::Seed {
            title: Some("并发书".into()),
            ..Default::default()
        },
    )
    .await;
    let chapters = vec![BookChapter {
        url: "https://mock.example/c1".into(),
        title: Some("第一章".into()),
        book_url: Some("https://mock.example/book/1".into()),
        index: 0,
        ..Default::default()
    }];
    store_write::sync_toc(&library, &store, "https://mock.example/book/1", &chapters)
        .await
        .unwrap();

    let uri = "/api/book/content?source=https%3A%2F%2Fmock.example\
        &chapter_url=https%3A%2F%2Fmock.example%2Fc1\
        &book_url=https%3A%2F%2Fmock.example%2Fbook%2F1&use_replace=0"
        .to_string();
    let mut handles = Vec::new();
    for _ in 0..8 {
        let app = app.clone();
        let token = token.clone();
        let uri = uri.clone();
        handles.push(tokio::spawn(async move {
            let resp = app.oneshot(authed_get(&uri, &token)).await.unwrap();
            assert_eq!(resp.status(), StatusCode::OK, "并发正文请求");
            let body = body_json(resp).await;
            assert!(
                body.get("content").is_none(),
                "正文响应不再返回 content 字段: {body}"
            );
            let blocks = body["blocks"].as_array().expect("正文应返回 blocks");
            assert!(!blocks.is_empty(), "blocks 不应为空: {body}");
            let text = blocks_text(&body);
            assert!(text.contains("正文一"), "正文内容: {body}");
        }));
    }
    for h in handles {
        h.await.unwrap();
    }
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "并发同章只应抓取一次"
    );

    let _ = std::fs::remove_dir_all(dir);
}

/// 试读只按需缓存：不排整本任务；读一章才落一章；入馆才排整本任务。
#[tokio::test]
async fn preview_caches_only_read_chapters() {
    let dir = temp_dir("preview-on-demand");
    let cfg = test_config(&dir);
    let shared = db::init_shared(&cfg).await.expect("初始化共享库");
    let library = db::init_library(&cfg).await.expect("初始化馆藏库");
    let app = routes::build_router_with_fetcher(
        shared.clone(),
        library.clone(),
        cfg,
        std::sync::Arc::new(MockFetcher {
            content_calls: Default::default(),
        }),
    );
    let token = register_admin(&app, &shared, "grace").await;

    let source = r#"{
        "book_source_url":"https://mock.example",
        "book_source_name":"Mock",
        "rule_toc":{
            "chapter_list":"class.c",
            "chapter_name":"tag.a@text",
            "chapter_url":"tag.a@href"
        },
        "rule_content":{"content":"id.content@html"}
    }"#;
    let resp = app
        .clone()
        .oneshot(authed_post("/api/sources", source, &token))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "导入书源");

    let book_url = "https://mock.example/book/1";
    let body = serde_json::json!({
        "book_url": book_url,
        "source": "https://mock.example",
        "name": "按需试读书",
    });
    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/library/preview",
            &body.to_string(),
            &token,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "试读路由");
    let previewed = body_json(resp).await;
    assert_eq!(previewed["tier"], "temp", "{previewed}");
    assert_eq!(previewed["fill"], "on_demand", "{previewed}");
    assert_eq!(previewed["queued"], false, "{previewed}");
    assert!(previewed["job_id"].is_null(), "{previewed}");

    let jobs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM library_jobs WHERE book_url = ?1")
        .bind(book_url)
        .fetch_one(&library)
        .await
        .unwrap();
    assert_eq!(jobs, 0, "试读不应排整本下载任务");

    let cached: i64 =
        sqlx::query_scalar("SELECT cached_chapters FROM library_books WHERE book_url = ?1")
            .bind(book_url)
            .fetch_one(&library)
            .await
            .unwrap();
    assert_eq!(cached, 0, "试读本身不缓存正文");

    // 打开目录：目录落进书目录，但不应写入正文。
    let toc_uri = "/api/book/toc?source=https%3A%2F%2Fmock.example\
        &book_url=https%3A%2F%2Fmock.example%2Fbook%2F1&use_replace=0";
    let resp = app
        .clone()
        .oneshot(authed_get(toc_uri, &token))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "目录路由");

    // 只读第一章：按需抓取并落盘，计数 +1。
    let content_uri = "/api/book/content?source=https%3A%2F%2Fmock.example\
        &chapter_url=https%3A%2F%2Fmock.example%2Fc1\
        &book_url=https%3A%2F%2Fmock.example%2Fbook%2F1&use_replace=0";
    let resp = app
        .clone()
        .oneshot(authed_get(content_uri, &token))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "正文路由");
    let content = body_json(resp).await;
    let text = blocks_text(&content);
    assert!(text.contains("正文一"), "正文内容: {content}");

    let cached: i64 =
        sqlx::query_scalar("SELECT cached_chapters FROM library_books WHERE book_url = ?1")
            .bind(book_url)
            .fetch_one(&library)
            .await
            .unwrap();
    assert_eq!(cached, 1, "读一章只缓存这一章");

    let jobs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM library_jobs WHERE book_url = ?1")
        .bind(book_url)
        .fetch_one(&library)
        .await
        .unwrap();
    assert_eq!(jobs, 0, "按需阅读不应产生整本任务");

    // 入馆：切 collection 并排整本任务。
    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/library/collect",
            &serde_json::json!({
                "book_url": book_url,
                "source": "https://mock.example",
                "name": "按需试读书",
            })
            .to_string(),
            &token,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "入馆路由");
    let collected = body_json(resp).await;
    assert_eq!(collected["tier"], "collection", "{collected}");
    assert_eq!(collected["fill"], "full", "{collected}");
    assert_eq!(collected["queued"], true, "{collected}");
    let jobs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM library_jobs WHERE book_url = ?1")
        .bind(book_url)
        .fetch_one(&library)
        .await
        .unwrap();
    assert_eq!(jobs, 1, "入馆应排一张整本任务");

    let _ = std::fs::remove_dir_all(dir);
}

/// 目录单一权威：详情页与整本缓存都直接使用书目录。
#[tokio::test]
async fn dir_toc_is_authoritative() {
    let dir = temp_dir("dir-toc-authority");
    let cfg = test_config(&dir);
    let shared = db::init_shared(&cfg).await.expect("初始化共享库");
    let library = db::init_library(&cfg).await.expect("初始化馆藏库");
    let app = routes::build_router_with_fetcher(
        shared.clone(),
        library.clone(),
        cfg,
        std::sync::Arc::new(MockFetcher {
            content_calls: Default::default(),
        }),
    );
    let token = register_admin(&app, &shared, "heidi").await;

    let source = r#"{
        "book_source_url":"https://mock.example",
        "book_source_name":"Mock",
        "rule_toc":{
            "chapter_list":"class.c",
            "chapter_name":"tag.a@text",
            "chapter_url":"tag.a@href"
        },
        "rule_content":{"content":"id.content@html"}
    }"#;
    let resp = app
        .clone()
        .oneshot(authed_post("/api/sources", source, &token))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "导入书源");

    let book_url = "https://mock.example/book/1";
    sqlx::query(
        "INSERT INTO library_books (book_url, origin, tier, last_accessed_at) \
         VALUES (?1, 'https://mock.example', 'collection', 1)",
    )
    .bind(book_url)
    .execute(&library)
    .await
    .unwrap();
    let store = Store::new(&dir);
    seed_meta(
        &store,
        book_url,
        boranlib::library_store::meta::Seed {
            title: Some("目录权威".into()),
            ..Default::default()
        },
    )
    .await;
    let chapters = vec![
        BookChapter {
            url: "https://mock.example/c1".into(),
            title: Some("第一章".into()),
            book_url: Some(book_url.into()),
            index: 0,
            ..Default::default()
        },
        BookChapter {
            url: "https://mock.example/c2".into(),
            title: Some("第二章".into()),
            book_url: Some(book_url.into()),
            index: 1,
            ..Default::default()
        },
    ];
    store_write::sync_toc(&library, &store, book_url, &chapters)
        .await
        .unwrap();

    // 空目录不覆盖：书源解析失败（0 章）时不能把已有目录清空。
    boranlib::service::toc::save_toc(&library, &store, &library, book_url, &[])
        .await
        .unwrap();
    let kept = boranlib::ebook_source::load_dir_toc(&store, book_url)
        .await
        .unwrap()
        .expect("目录仍在");
    assert_eq!(kept.len(), 2, "空目录不得覆盖已有 TOC");

    // 详情页目录来自书目录。
    let uri = format!(
        "/api/library/book?{}",
        url::form_urlencoded::Serializer::new(String::new())
            .append_pair("book_url", book_url)
            .finish()
    );
    let resp = app.clone().oneshot(authed_get(&uri, &token)).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let detail = body_json(resp).await;
    assert_eq!(
        detail["book"]["toc"].as_array().map(Vec::len),
        Some(2),
        "详情页目录应来自书目录: {detail}"
    );

    // 整本缓存也按书目录枚举章节（limit=1 只抓第一章）。
    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/book/cache-all",
            &serde_json::json!({
                "book_url": book_url,
                "source": "https://mock.example",
                "limit": 1,
            })
            .to_string(),
            &token,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "书目录为空不应导致 400");
    let cached = body_json(resp).await;
    assert_eq!(cached["total_chapters"], 2, "{cached}");
    assert_eq!(cached["attempted"], 1, "{cached}");
    assert_eq!(cached["cached"], 1, "{cached}");

    let _ = std::fs::remove_dir_all(dir);
}

/// 从正文响应拼出可见文本：`content` 字段已移除，断言一律走 `blocks`。
fn blocks_text(body: &serde_json::Value) -> String {
    let mut out = String::new();
    let push = |out: &mut String, v: &serde_json::Value| {
        if let Some(s) = v.as_str() {
            out.push_str(s);
            out.push('\n');
        }
    };
    for b in body["blocks"].as_array().cloned().unwrap_or_default() {
        push(&mut out, &b["text"]);
        push(&mut out, &b["caption"]);
        for it in b["items"].as_array().cloned().unwrap_or_default() {
            push(&mut out, &it["text"]);
        }
        for row in b["rows"].as_array().cloned().unwrap_or_default() {
            for cell in row["cells"].as_array().cloned().unwrap_or_default() {
                push(&mut out, &cell["text"]);
            }
        }
    }
    out
}

async fn response_text(resp: Response) -> String {
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 256 * 1024)
        .await
        .unwrap_or_default();
    format!("{status}: {}", String::from_utf8_lossy(&bytes))
}

#[tokio::test]
async fn admin_can_list_users() {
    let (app, pool, dir) = test_app("admin").await;
    register(&app, "carol").await;
    // 测试里直接提权，避免依赖进程级 ADMIN_USER/ADMIN_PASS 环境变量。
    sqlx::query("UPDATE users SET role = 'admin' WHERE username = 'carol'")
        .execute(&pool)
        .await
        .unwrap();

    let resp = app
        .clone()
        .oneshot(json_post(
            "/api/auth/login",
            r#"{"username":"carol","password":"secret123"}"#,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let token = body_json(resp).await["token"]
        .as_str()
        .expect("token")
        .to_string();

    let resp = app
        .oneshot(authed_get("/api/admin/users", &token))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let users = body_json(resp).await;
    assert!(
        users["users"].as_array().is_some_and(|a| !a.is_empty()),
        "管理员列表应至少包含自己: {users}"
    );

    let _ = std::fs::remove_dir_all(dir);
}

/// 只读角色：只能看书架、不能借阅；管理员可新建账号、分配书籍、改角色。
#[tokio::test]
async fn readonly_role_is_shelf_only_and_admin_can_assign() {
    let dir = temp_dir("readonly");
    let cfg = test_config(&dir);
    let shared = db::init_shared(&cfg).await.expect("初始化共享库");
    let library = db::init_library(&cfg).await.expect("初始化馆藏库");
    let app = routes::build_router(shared.clone(), library.clone(), cfg);
    let admin = register_admin(&app, &shared, "roadmin").await;

    let store = Store::new(&dir);
    for (idx, url) in ["https://ro.test/a", "https://ro.test/b"]
        .iter()
        .enumerate()
    {
        sqlx::query(
            "INSERT INTO library_books (book_url, tier, collected_at, last_accessed_at) \
             VALUES (?1, 'collection', 1, 0)",
        )
        .bind(url)
        .execute(&library)
        .await
        .unwrap();
        seed_meta(
            &store,
            url,
            boranlib::library_store::meta::Seed {
                title: Some(format!("测试书 {}", idx + 1)),
                ..Default::default()
            },
        )
        .await;
    }

    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/admin/users",
            r#"{"username":"reader","password":"secret123","role":"readonly"}"#,
            &admin,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "管理员新建只读账号");
    let reader_id: i64 = sqlx::query_scalar("SELECT id FROM users WHERE username = 'reader'")
        .fetch_one(&shared)
        .await
        .unwrap();

    let resp = app
        .clone()
        .oneshot(json_post(
            "/api/auth/login",
            r#"{"username":"reader","password":"secret123"}"#,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let ro = body_json(resp).await["token"]
        .as_str()
        .expect("readonly token")
        .to_string();

    // 只读：不能浏览全馆藏、不能借书、不能看未分配书籍的详情。
    let resp = app
        .clone()
        .oneshot(authed_get("/api/library/books", &ro))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN, "只读不能浏览全馆藏");
    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/bookshelf",
            r#"{"book_id":"https://ro.test/a"}"#,
            &ro,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN, "只读不能自行借阅");
    let resp = app
        .clone()
        .oneshot(authed_get(
            "/api/library/book?book_url=https%3A%2F%2Fro.test%2Fa",
            &ro,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN, "只读不能看未分配书籍");
    let resp = app
        .clone()
        .oneshot(authed_get("/api/library/catalog", &ro))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(body_json(resp).await["total"], 0, "只读初始书架为空");

    // 管理员分配一本后，只读目录与详情只看到这一本。
    let assign = format!(r#"{{"user_id":{reader_id},"add":["https://ro.test/a"]}}"#);
    let resp = app
        .clone()
        .oneshot(authed_post("/api/admin/users/shelf", &assign, &admin))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(body_json(resp).await["added"], 1);

    let resp = app
        .clone()
        .oneshot(authed_get("/api/library/catalog", &ro))
        .await
        .unwrap();
    let catalog = body_json(resp).await;
    assert_eq!(catalog["total"], 1, "{catalog}");
    assert_eq!(catalog["items"][0]["book_url"], "https://ro.test/a");
    let resp = app
        .clone()
        .oneshot(authed_get(
            "/api/library/book?book_url=https%3A%2F%2Fro.test%2Fb",
            &ro,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN, "未分配书籍仍不可见");
    let resp = app
        .clone()
        .oneshot(authed_get(
            "/api/book/content?book_url=https%3A%2F%2Fro.test%2Fb&chapter_url=https%3A%2F%2Fro.test%2Fb%2F1",
            &ro,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN, "未分配书籍正文不可读");

    // 角色变更：不能改自己；改成普通读者后旧 token 失效，重新登录可借书。
    let admin_id: i64 = sqlx::query_scalar("SELECT id FROM users WHERE username = 'roadmin'")
        .fetch_one(&shared)
        .await
        .unwrap();
    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/admin/users/role",
            &format!(r#"{{"user_id":{admin_id},"role":"user"}}"#),
            &admin,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "不能改自己的角色");

    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/admin/users/role",
            &format!(r#"{{"user_id":{reader_id},"role":"user"}}"#),
            &admin,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(body_json(resp).await["relogin_required"], true);
    let resp = app
        .clone()
        .oneshot(authed_get("/api/library/books", &ro))
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::UNAUTHORIZED,
        "改角色后旧 token 失效"
    );

    let resp = app
        .clone()
        .oneshot(json_post(
            "/api/auth/login",
            r#"{"username":"reader","password":"secret123"}"#,
        ))
        .await
        .unwrap();
    let user = body_json(resp).await["token"]
        .as_str()
        .expect("user token")
        .to_string();
    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/bookshelf",
            r#"{"book_id":"https://ro.test/b"}"#,
            &user,
        ))
        .await
        .unwrap();
    let status = resp.status();
    assert_eq!(
        status,
        StatusCode::OK,
        "普通读者可自行借阅: {}",
        response_text(resp).await
    );

    let _ = std::fs::remove_dir_all(dir);
}

/// 馆藏浏览/管理：普通账号只读、管理员可入馆/移出/删除；列表按书名 keyset 分页。
#[tokio::test]
async fn library_browse_and_admin_actions() {
    let dir = temp_dir("library");
    let cfg = test_config(&dir);
    let shared = db::init_shared(&cfg).await.expect("初始化共享库");
    let library = db::init_library(&cfg).await.expect("初始化馆藏库");
    let app = routes::build_router(shared.clone(), library.clone(), cfg);
    let user = register(&app, "libuser").await;
    let admin = register_admin(&app, &shared, "libadmin").await;

    // 三本书：两本馆藏（入馆时间不同）+ 一本临时（没有入馆时间）。
    let store = Store::new(&dir);
    for (idx, (url, tier, collected)) in [
        ("https://lib.test/a", "collection", Some(300i64)),
        ("https://lib.test/b", "collection", Some(200)),
        ("https://lib.test/c", "temp", None),
    ]
    .into_iter()
    .enumerate()
    {
        sqlx::query(
            "INSERT INTO library_books (book_url, tier, collected_at, last_accessed_at) \
             VALUES (?1, ?2, ?3, 0)",
        )
        .bind(url)
        .bind(tier)
        .bind(collected)
        .execute(&library)
        .await
        .unwrap();
        seed_meta(
            &store,
            url,
            boranlib::library_store::meta::Seed {
                title: Some(format!("测试书 {}", idx + 1)),
                ..Default::default()
            },
        )
        .await;
    }

    // 普通账号可看占用，但不能管理。
    let resp = app
        .clone()
        .oneshot(authed_get("/api/library/stats", &user))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "普通账号读占用");
    let stats = body_json(resp).await;
    assert_eq!(stats["collection"]["books"], 2, "{stats}");
    assert_eq!(stats["temp"]["books"], 1, "{stats}");
    assert!(stats["disk"]["floor_bytes"].as_i64().unwrap_or(0) > 0);

    // 按书占用要从书目录取真实书名，而不是回退成 book_url/哈希。
    sqlx::query("UPDATE library_books SET content_bytes = ?2 WHERE book_url = ?1")
        .bind("https://lib.test/a")
        .bind(4096i64)
        .execute(&library)
        .await
        .unwrap();
    let resp = app
        .clone()
        .oneshot(authed_get("/api/healthz", &user))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let health = body_json(resp).await;
    assert_eq!(
        health["cache"]["books"][0]["name"], "测试书 1",
        "占用榜应显示书名: {health}"
    );
    assert_eq!(health["cache"]["books"][0]["bytes"], 4096, "{health}");

    // 书目录取不到书名时，用当前账号 book_meta 里的名字兜底，仍不显示 URL/哈希。
    sqlx::query(
        "INSERT INTO library_books (book_url, tier, content_bytes) \
         VALUES ('https://lib.test/legacy', 'collection', 8192)",
    )
    .execute(&library)
    .await
    .unwrap();
    let uid: i64 = sqlx::query_scalar("SELECT id FROM users WHERE username = 'libuser'")
        .fetch_one(&shared)
        .await
        .unwrap();
    let user_db = db::user_pool(&test_config(&dir), uid).await.unwrap();
    sqlx::query(
        "INSERT INTO book_meta (book_url, name) VALUES ('https://lib.test/legacy', '旧缓存书')",
    )
    .execute(&user_db)
    .await
    .unwrap();
    let resp = app
        .clone()
        .oneshot(authed_get("/api/healthz", &user))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let health = body_json(resp).await;
    assert_eq!(
        health["cache"]["books"][0]["name"], "旧缓存书",
        "书目录缺书名时应回退账号书库: {health}"
    );
    sqlx::query("DELETE FROM library_books WHERE book_url = 'https://lib.test/legacy'")
        .execute(&library)
        .await
        .unwrap();
    sqlx::query("DELETE FROM book_meta WHERE book_url = 'https://lib.test/legacy'")
        .execute(&user_db)
        .await
        .unwrap();

    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/library/collect",
            r#"{"book_url":"https://lib.test/a"}"#,
            &user,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN, "普通账号不能入馆");

    let resp = app
        .clone()
        .oneshot(authed_get("/api/library/jobs", &user))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN, "普通账号不能看采购单");

    // 书名分页：第一页取 2 本，第二页继续；本用例没有目录，走 library.db 回退。
    let resp = app
        .clone()
        .oneshot(authed_get(
            "/api/library/books?tier=all&sort=title&limit=2",
            &user,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let page1 = body_json(resp).await;
    assert_eq!(page1["sort"], "title", "{page1}");
    let urls1: Vec<&str> = page1["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v["book_url"].as_str())
        .collect();
    assert_eq!(urls1, vec!["https://lib.test/a", "https://lib.test/b"]);
    let cursor = page1["next_cursor"]
        .as_str()
        .expect("还有下一页")
        .to_string();

    let resp = app
        .clone()
        .oneshot(authed_get(
            &format!("/api/library/books?tier=all&sort=title&limit=2&cursor={cursor}"),
            &user,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let page2 = body_json(resp).await;
    let urls2: Vec<&str> = page2["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v["book_url"].as_str())
        .collect();
    assert_eq!(urls2, vec!["https://lib.test/c"], "临时书不能漏行");
    assert!(page2["next_cursor"].is_null(), "{page2}");

    // 试读 = 临时入馆：普通账号可用，只留在 temp 层，不要求管理员。
    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/library/preview",
            r#"{"book_url":"https://lib.test/preview","name":"试读测试"}"#,
            &user,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "普通账号可以试读");
    let previewed = body_json(resp).await;
    assert_eq!(previewed["tier"], "temp", "{previewed}");
    assert_eq!(previewed["already_collected"], false, "{previewed}");
    assert_eq!(previewed["queued"], false, "没有书源不排队: {previewed}");
    let tier: String = sqlx::query_scalar("SELECT tier FROM library_books WHERE book_url = ?1")
        .bind("https://lib.test/preview")
        .fetch_one(&library)
        .await
        .unwrap();
    assert_eq!(tier, "temp", "试读不能把书切到馆藏");

    // 已在馆藏的书再试读：只提示已入馆，不降级。
    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/library/preview",
            r#"{"book_url":"https://lib.test/a"}"#,
            &user,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let previewed = body_json(resp).await;
    assert_eq!(previewed["tier"], "collection", "{previewed}");
    assert_eq!(previewed["already_collected"], true, "{previewed}");

    // 管理员入馆：无书源时只标记馆藏，不排队下载。
    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/library/collect",
            r#"{"book_url":"https://lib.test/new"}"#,
            &admin,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let collected = body_json(resp).await;
    assert_eq!(collected["newly_collected"], true, "{collected}");
    assert_eq!(collected["queued"], false, "没有书源不排队: {collected}");

    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/library/release",
            r#"{"book_url":"https://lib.test/new"}"#,
            &admin,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(body_json(resp).await["released"], true);

    // 仍在馆藏的书不能直接删除。
    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/library/delete",
            r#"{"book_url":"https://lib.test/a"}"#,
            &admin,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "馆藏需先移出");

    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/library/delete",
            r#"{"book_url":"https://lib.test/new"}"#,
            &admin,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(body_json(resp).await["deleted_books"], 1);

    let resp = app
        .clone()
        .oneshot(authed_get("/api/library/jobs", &admin))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let _ = std::fs::remove_dir_all(dir);
}

/// CBZ 导入：上传 → 解压成漫画目录 → commit 入库 → 漫画读路径与图片代理可用。
#[tokio::test]
async fn cbz_import_creates_readable_comic() {
    let dir = temp_dir("cbz-import");
    let cfg = test_config(&dir);
    let shared = db::init_shared(&cfg).await.expect("初始化共享库");
    let library = db::init_library(&cfg).await.expect("初始化馆藏库");
    let app = routes::build_router(shared.clone(), library.clone(), cfg);
    let admin = register_admin(&app, &shared, "cbzadmin").await;
    let store = Store::new(&dir);
    store.create_layout().unwrap();

    let source = dir.join("My Comic.cbz");
    write_cbz(
        &source,
        &[
            ("pages/01.png", png_bytes(8, 12)),
            ("pages/02.png", png_bytes(9, 13)),
            (
                "ComicInfo.xml",
                r#"<ComicInfo><Title>冒烟漫画</Title><Writer>画师</Writer></ComicInfo>"#
                    .as_bytes()
                    .to_vec(),
            ),
        ],
    );
    let bytes = std::fs::read(&source).unwrap();

    let resp = app
        .clone()
        .oneshot(cbz_upload("My Comic.cbz", bytes.clone(), &admin))
        .await
        .unwrap();
    let status = resp.status();
    let body = body_json(resp).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["book"]["kind"], "comic", "{body}");
    assert_eq!(body["book"]["title"], "冒烟漫画", "{body}");
    assert_eq!(body["book"]["page_count"], 2, "{body}");

    let commit_body = serde_json::json!({
        "token": body["token"],
        "mode": "new",
    })
    .to_string();
    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/library/import/commit",
            &commit_body,
            &admin,
        ))
        .await
        .unwrap();
    let status = resp.status();
    let body = body_json(resp).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["created"], true, "{body}");
    let book_url = body["book_url"].as_str().expect("book_url").to_string();

    let row: (i64, String) =
        sqlx::query_as("SELECT book_source_type, tier FROM library_books WHERE book_url = ?1")
            .bind(&book_url)
            .fetch_one(&library)
            .await
            .unwrap();
    assert_eq!(row.0, 2);
    assert_eq!(row.1, "collection");

    let opened = store
        .open_comic(&book_url)
        .await
        .unwrap()
        .expect("漫画目录");
    assert_eq!(opened.meta.chapters.len(), 1);
    assert_eq!(opened.meta.chapters[0].pages.len(), 2);
    assert!(opened.dir.join("oread.json").is_file());
    assert!(opened.dir.join("ComicInfo.xml").is_file());

    // 馆藏漫画没有书源：前端会省略 source，目录接口仍须可用（回归：缺 source 报 400）。
    let toc_uri = format!(
        "/api/book/toc?{}",
        url::form_urlencoded::Serializer::new(String::new())
            .append_pair("book_url", &book_url)
            .finish()
    );
    let resp = app
        .clone()
        .oneshot(authed_get(&toc_uri, &admin))
        .await
        .unwrap();
    let status = resp.status();
    let toc = body_json(resp).await;
    assert_eq!(status, StatusCode::OK, "{toc}");
    assert_eq!(toc.as_array().map(Vec::len), Some(1), "{toc}");

    let encoded = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("book_url", &book_url)
        .finish();
    let resp = app
        .clone()
        .oneshot(authed_get(
            &format!("/api/comic/chapter?{encoded}&index=1"),
            &admin,
        ))
        .await
        .unwrap();
    let status = resp.status();
    let chapter = body_json(resp).await;
    assert_eq!(status, StatusCode::OK, "{chapter}");
    assert_eq!(chapter["count"], 2, "{chapter}");
    assert_eq!(chapter["local"], true, "{chapter}");
    let first = chapter["images"][0]["url"].as_str().expect("首图 URL");
    assert!(first.starts_with("oread-img://"), "{first}");

    let resp = app
        .clone()
        .oneshot(authed_get(
            &format!(
                "/api/book/image?{}",
                url::form_urlencoded::Serializer::new(String::new())
                    .append_pair("url", first)
                    .finish()
            ),
            &admin,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()["content-type"], "image/png");
    let image = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    assert!(!image.is_empty());

    // 同一文件再传一次：文件 SHA-256 命中查重。
    let resp = app
        .clone()
        .oneshot(cbz_upload("My Comic.cbz", bytes, &admin))
        .await
        .unwrap();
    let status = resp.status();
    let body = body_json(resp).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let dup_kinds: Vec<&str> = body["duplicates"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| d["kind"].as_str())
        .collect();
    assert!(dup_kinds.contains(&"file"), "{dup_kinds:?}");
    let cancel = serde_json::json!({
        "token": body["token"],
        "mode": "cancel",
    })
    .to_string();
    let resp = app
        .clone()
        .oneshot(authed_post("/api/library/import/commit", &cancel, &admin))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    // 覆盖导入：换一本漫画覆盖刚导入的书，沿用原 book_url、修订号递增、旧目录进回收站。
    let replacement = dir.join("Replacement.cbz");
    write_cbz(
        &replacement,
        &[
            ("01.png", png_bytes(16, 20)),
            (
                "ComicInfo.xml",
                r#"<ComicInfo><Title>覆盖后的漫画</Title><Writer>新画师</Writer></ComicInfo>"#
                    .as_bytes()
                    .to_vec(),
            ),
        ],
    );
    let replacement_bytes = std::fs::read(&replacement).unwrap();
    let resp = app
        .clone()
        .oneshot(cbz_upload("Replacement.cbz", replacement_bytes, &admin))
        .await
        .unwrap();
    let status = resp.status();
    let body = body_json(resp).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let overwrite = serde_json::json!({
        "token": body["token"],
        "mode": "overwrite",
        "target_book_url": book_url.as_str(),
    })
    .to_string();
    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/library/import/commit",
            &overwrite,
            &admin,
        ))
        .await
        .unwrap();
    let status = resp.status();
    let body = body_json(resp).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["overwritten"], true, "{body}");
    assert_eq!(body["created"], false, "{body}");
    assert_eq!(body["book_url"], book_url.as_str(), "{body}");

    let opened = store
        .open_comic(&book_url)
        .await
        .unwrap()
        .expect("覆盖后漫画目录");
    assert_eq!(opened.meta.title, "覆盖后的漫画");
    assert_eq!(opened.meta.author.as_deref(), Some("新画师"));
    assert_eq!(opened.meta.revision, 2);
    let pages: usize = opened.meta.chapters.iter().map(|c| c.pages.len()).sum();
    assert_eq!(pages, 1);

    let _ = std::fs::remove_dir_all(dir);
}

/// 漫画导出：info 报页数，cbz 返回 ZIP；纯文本书用 409 明确拒绝。
#[tokio::test]
async fn comic_cbz_export_info_and_download() {
    let dir = temp_dir("export-cbz");
    let cfg = test_config(&dir);
    let shared = db::init_shared(&cfg).await.expect("初始化共享库");
    let library = db::init_library(&cfg).await.expect("初始化馆藏库");
    let app = routes::build_router(shared.clone(), library.clone(), cfg);
    let user = register(&app, "cbzuser").await;

    sqlx::query(
        "INSERT INTO library_books (book_url, tier, book_source_type, \
         collected_at, last_accessed_at) \
         VALUES ('https://c.test/book', 'collection', 2, 1, 1)",
    )
    .execute(&library)
    .await
    .unwrap();
    let store = Store::new(&dir);
    seed_meta(
        &store,
        "https://c.test/book",
        boranlib::library_store::meta::Seed {
            title: Some("漫画书".into()),
            author: Some("画师".into()),
            is_comic: true,
            ..Default::default()
        },
    )
    .await;
    let chapters = vec![
        BookChapter {
            url: "https://c.test/ch1".into(),
            title: Some("第一话".into()),
            book_url: Some("https://c.test/book".into()),
            index: 0,
            ..Default::default()
        },
        BookChapter {
            url: "https://c.test/ch2".into(),
            title: Some("第二话".into()),
            book_url: Some("https://c.test/book".into()),
            index: 1,
            ..Default::default()
        },
    ];
    store_write::sync_toc(&library, &store, "https://c.test/book", &chapters)
        .await
        .unwrap();
    boranlib::library_store::index::sync_book(&store, "https://c.test/book").await;
    for (url, pages) in [
        ("https://c.test/ch1", vec![b"one".to_vec(), b"two".to_vec()]),
        ("https://c.test/ch2", vec![b"three".to_vec()]),
    ] {
        let pages: Vec<store_write::ComicPageInput> = pages
            .into_iter()
            .map(|data| store_write::ComicPageInput {
                data,
                mime: "image/jpeg".into(),
                width: None,
                height: None,
                source_url: None,
            })
            .collect();
        store_write::save_comic_pages(&store, "https://c.test/book", url, &pages)
            .await
            .unwrap();
    }

    let resp = app
        .clone()
        .oneshot(authed_get(
            "/api/book/export/cbz/info?book_url=https%3A%2F%2Fc.test%2Fbook",
            &user,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let info = body_json(resp).await;
    assert_eq!(info["total_pages"], 3, "{info}");
    assert_eq!(info["available_pages"], 3);
    assert_eq!(info["image_chapters"], 2);
    assert_eq!(info["complete"], true);

    let resp = app
        .clone()
        .oneshot(authed_get(
            "/api/book/export/cbz?book_url=https%3A%2F%2Fc.test%2Fbook",
            &user,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()["content-type"],
        "application/vnd.comicbook+zip"
    );
    assert_eq!(resp.headers()["x-written-pages"], "3");
    let bytes = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    assert!(bytes.starts_with(b"PK\x03\x04"), "CBZ 必须是 ZIP");

    // 纯文本书（没有图片章节）明确 409。
    sqlx::query(
        "INSERT INTO library_books (book_url, tier, last_accessed_at) \
         VALUES ('https://c.test/text', 'collection', 1)",
    )
    .execute(&library)
    .await
    .unwrap();
    let resp = app
        .clone()
        .oneshot(authed_get(
            "/api/book/export/cbz?book_url=https%3A%2F%2Fc.test%2Ftext",
            &user,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);

    let _ = std::fs::remove_dir_all(dir);
}

/// 目录即书：漫画目录命中后，source/toc/chapter/图片代理/meta 全走本地，不需要书源。
#[tokio::test]
async fn comic_reads_from_local_dir_without_source() {
    use boranlib::library_store::{comic, Store, Tier};

    let dir = temp_dir("comic-dir-read");
    let cfg = test_config(&dir);
    let shared = db::init_shared(&cfg).await.expect("初始化共享库");
    let library = db::init_library(&cfg).await.expect("初始化馆藏库");
    let app = routes::build_router(shared.clone(), library.clone(), cfg);
    let user = register(&app, "comicdir").await;

    let book_url = "https://local.test/comic";
    let store = Store::new(&dir);
    store.create_layout().unwrap();
    let book_dir = store.dir_for(Tier::Temp, book_url);
    std::fs::create_dir_all(&book_dir).unwrap();
    std::fs::write(book_dir.join("0001-001.jpg"), b"one").unwrap();
    let mut meta = comic::ComicMeta::new(book_url, "本地漫画");
    meta.author = Some("作者".into());
    meta.chapters.push(comic::ComicChapter {
        id: "ch-0001".into(),
        title: "第一话".into(),
        url: None,
        is_volume: false,
        pages: vec![comic::ComicPage {
            href: "0001-001.jpg".into(),
            mime: "image/jpeg".into(),
            width: Some(100),
            height: Some(200),
            bytes: Some(3),
            source_url: None,
        }],
    });
    comic::write_meta(&book_dir, &meta).await.unwrap();
    let encoded = "https%3A%2F%2Flocal.test%2Fcomic";

    let resp = app
        .clone()
        .oneshot(authed_get(
            &format!("/api/comic/source?book_url={encoded}"),
            &user,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let v = body_json(resp).await;
    assert_eq!(v["comic"], true);
    assert_eq!(v["local"], true);

    let resp = app
        .clone()
        .oneshot(authed_get(
            &format!("/api/book/toc?source=&book_url={encoded}"),
            &user,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let toc = body_json(resp).await;
    assert_eq!(toc.as_array().unwrap().len(), 1);
    assert_eq!(toc[0]["title"], "第一话");

    let resp = app
        .clone()
        .oneshot(authed_get(
            &format!("/api/comic/chapter?book_url={encoded}&index=1"),
            &user,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let chapter = body_json(resp).await;
    assert_eq!(chapter["local"], true);
    assert_eq!(chapter["chapter_title"], "第一话");
    assert_eq!(chapter["count"], 1);
    let local_url = chapter["images"][0]["url"].as_str().unwrap().to_string();
    assert!(local_url.starts_with("oread-img://"), "{local_url}");

    // 图片代理直读目录文件：不需要 source，也不需要回源。
    let resp = app
        .clone()
        .oneshot(authed_get(
            &format!("/api/book/image?url={local_url}"),
            &user,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()["content-type"], "image/jpeg");
    let bytes = axum::body::to_bytes(resp.into_body(), 1024).await.unwrap();
    assert_eq!(&bytes[..], b"one");

    // 批量 meta 同样支持本地 URL。
    let body = format!(r#"{{"urls":["{local_url}"]}}"#);
    let resp = app
        .clone()
        .oneshot(authed_post("/api/book/images/meta", &body, &user))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let meta = body_json(resp).await;
    assert_eq!(meta["count"], 1);
    assert_eq!(meta["items"][0]["ok"], true);
    assert_eq!(meta["items"][0]["bytes"], 3);

    let _ = std::fs::remove_dir_all(dir);
}

/// `/k` 正文目录优先：书目录存在时不需要书源、也不查缓存，直接渲染章节文件。
#[tokio::test]
async fn kindle_reads_text_from_local_dir_without_source() {
    use boranlib::library_store::{ChapterItem, OpfMeta, Store, Tier};

    let dir = temp_dir("kindle-dir-read");
    let cfg = test_config(&dir);
    let shared = db::init_shared(&cfg).await.expect("初始化共享库");
    let library = db::init_library(&cfg).await.expect("初始化馆藏库");
    let app = routes::build_router(shared.clone(), library.clone(), cfg);
    let username = "kindledir";
    register(&app, username).await;

    let book_url = "https://local.test/text";
    let store = Store::new(&dir);
    store.create_layout().unwrap();
    let mut meta = OpfMeta::new(book_url, "本地文字书");
    let item = ChapterItem {
        id: "ch-0001".into(),
        href: "chapters/ch-0001-a.xhtml".into(),
        title: "本地章节标题".into(),
        url: Some("https://local.test/text/1".into()),
        is_volume: false,
    };
    meta.chapters.push(item.clone());
    let book_dir = store.ensure_skeleton(Tier::Temp, &meta).await.unwrap();
    store
        .write_chapter(
            &book_dir,
            "zh",
            &item,
            &text_blocks(&["目录里的正文段落".into(), "第二段".into()]),
        )
        .await
        .unwrap();

    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/k/login")
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(format!(
                    "username={username}&password=secret123"
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::SEE_OTHER);
    let cookie = resp
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .expect("登录应写入 k_session")
        .split(';')
        .next()
        .unwrap()
        .to_string();

    let encoded = "https%3A%2F%2Flocal.test%2Ftext";
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/k/toc?book={encoded}&source="))
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let html = String::from_utf8(
        axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("本地章节标题"), "目录应来自书目录: {html}");

    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/k/read?book={encoded}&source=&ch=0"))
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let html = String::from_utf8(
        axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(
        html.contains("目录里的正文段落"),
        "正文应来自书目录: {html}"
    );
    assert!(!html.contains("正文抓取失败"), "不应回源抓取: {html}");

    let _ = std::fs::remove_dir_all(dir);
}

/// 修复包：导出 → 改一章 → 上传校验 → 应用 → 回滚，全程不自动应用。
#[tokio::test]
async fn admin_book_repair_export_apply_and_rollback() {
    use std::io::{Cursor, Read, Write};

    use boranlib::library_store::{text_blocks, ChapterItem, OpfMeta, Store, Tier};
    use zip::write::SimpleFileOptions;

    let dir = temp_dir("book-repair");
    let cfg = test_config(&dir);
    let shared = db::init_shared(&cfg).await.expect("初始化共享库");
    let library = db::init_library(&cfg).await.expect("初始化馆藏库");
    let app = routes::build_router(shared.clone(), library.clone(), cfg);
    let admin = register_admin(&app, &shared, "repairadmin").await;

    let book_url = "https://local.test/repair";
    let encoded = "https%3A%2F%2Flocal.test%2Frepair";
    let store = Store::new(&dir);
    store.create_layout().unwrap();
    let mut meta = OpfMeta::new(book_url, "修复测试书");
    let item = ChapterItem {
        id: "ch-0001".into(),
        href: "chapters/ch-0001-a.xhtml".into(),
        title: "第一章".into(),
        url: Some("https://local.test/repair/1".into()),
        is_volume: false,
    };
    meta.chapters.push(item.clone());
    let book_dir = store.ensure_skeleton(Tier::Temp, &meta).await.unwrap();
    store
        .write_chapter(
            &book_dir,
            "zh",
            &item,
            &text_blocks(&["原始正文段落".into()]),
        )
        .await
        .unwrap();

    let resp = app
        .clone()
        .oneshot(authed_get(
            &format!("/api/library/book/repair/export?book_url={encoded}"),
            &admin,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let package = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();

    // 模拟外部工具：只改章节正文，保留目录结构与 repair.json。
    let mut src = zip::ZipArchive::new(Cursor::new(package)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..src.len() {
        let mut entry = src.by_index(i).unwrap();
        let name = entry.name().unwrap().to_string();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if name.ends_with("ch-0001-a.xhtml") {
            let text = String::from_utf8(data)
                .unwrap()
                .replace("原始正文段落", "AI 修复后的正文");
            data = text.into_bytes();
        }
        out.start_file(name, SimpleFileOptions::default()).unwrap();
        out.write_all(&data).unwrap();
    }
    let fixed = out.finish().unwrap().into_inner();

    let resp = app
        .clone()
        .oneshot(multipart_upload(
            &format!("/api/library/book/repair/import?book_url={encoded}"),
            "fix.zip",
            "application/zip",
            fixed,
            &admin,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    let report = &body["report"];
    assert_eq!(report["issues"].as_array().unwrap().len(), 0, "{report}");
    assert!(report["changes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["path"]
            .as_str()
            .unwrap_or("")
            .ends_with("ch-0001-a.xhtml")));
    let job_id = report["job_id"].as_str().unwrap().to_string();
    let revision = report["current_revision"].as_u64().unwrap();

    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/library/book/repair/apply",
            &serde_json::json!({"job_id": job_id, "revision": revision}).to_string(),
            &admin,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "{:?}", body_json(resp).await);
    let chapter_path = book_dir.join("OEBPS/chapters/ch-0001-a.xhtml");
    let after = std::fs::read_to_string(&chapter_path).unwrap();
    assert!(after.contains("AI 修复后的正文"), "{after}");

    let resp = app
        .clone()
        .oneshot(authed_get(
            &format!("/api/library/book/repair/history?book_url={encoded}"),
            &admin,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let hist = body_json(resp).await;
    let entry = &hist["entries"][0];
    assert_eq!(entry["status"], "applied", "{hist}");
    let history_id = entry["history_id"].as_str().unwrap().to_string();
    let current = hist["current_revision"].as_u64().unwrap();

    let resp = app
        .oneshot(authed_post(
            "/api/library/book/repair/rollback",
            &serde_json::json!({
                "book_url": book_url,
                "history_id": history_id,
                "revision": current,
            })
            .to_string(),
            &admin,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let after = std::fs::read_to_string(&chapter_path).unwrap();
    assert!(after.contains("原始正文段落"), "{after}");

    let _ = std::fs::remove_dir_all(dir);
}

/// AI/外部工具令牌：只能下载包、提交暂存包、查状态；不能碰管理员接口或应用。
#[tokio::test]
async fn repair_agent_token_can_submit_but_not_apply() {
    use std::io::{Cursor, Read, Write};

    use boranlib::library_store::{text_blocks, ChapterItem, OpfMeta, Store, Tier};
    use zip::write::SimpleFileOptions;

    let dir = temp_dir("repair-agent");
    let cfg = test_config(&dir);
    let shared = db::init_shared(&cfg).await.expect("初始化共享库");
    let library = db::init_library(&cfg).await.expect("初始化馆藏库");
    let app = routes::build_router(shared.clone(), library, cfg);
    let admin = register_admin(&app, &shared, "repairagent").await;

    let book_url = "https://local.test/agent";
    let store = Store::new(&dir);
    store.create_layout().unwrap();
    let mut meta = OpfMeta::new(book_url, "令牌修复书");
    let item = ChapterItem {
        id: "ch-0001".into(),
        href: "chapters/ch-0001-a.xhtml".into(),
        title: "第一章".into(),
        url: Some("https://local.test/agent/1".into()),
        is_volume: false,
    };
    meta.chapters.push(item.clone());
    let book_dir = store.ensure_skeleton(Tier::Temp, &meta).await.unwrap();
    store
        .write_chapter(&book_dir, "zh", &item, &text_blocks(&["令牌正文".into()]))
        .await
        .unwrap();

    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/library/book/repair/agent",
            &serde_json::json!({"book_url": book_url}).to_string(),
            &admin,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let grant = body_json(resp).await;
    let package_url = grant["package_url"].as_str().unwrap().to_string();
    let submit_url = grant["submit_url"].as_str().unwrap().to_string();
    let status_url = grant["status_url"].as_str().unwrap().to_string();
    let session_id = grant["session"]["session_id"].as_str().unwrap().to_string();

    // 令牌下载：不带 JWT，只带 URL 里的 token。
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(&package_url)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let package = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();

    let mut src = zip::ZipArchive::new(Cursor::new(package)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..src.len() {
        let mut entry = src.by_index(i).unwrap();
        let name = entry.name().unwrap().to_string();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if name.ends_with("ch-0001-a.xhtml") {
            let text = String::from_utf8(data)
                .unwrap()
                .replace("令牌正文", "令牌修复后正文");
            data = text.into_bytes();
        }
        out.start_file(name, SimpleFileOptions::default()).unwrap();
        out.write_all(&data).unwrap();
    }
    let fixed = out.finish().unwrap().into_inner();

    let resp = app
        .clone()
        .oneshot(multipart_upload(
            &submit_url,
            "fixed.zip",
            "application/zip",
            fixed,
            "",
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let submitted = body_json(resp).await;
    assert_eq!(submitted["session"]["status"], "submitted", "{submitted}");
    assert_eq!(
        submitted["report"]["issues"].as_array().unwrap().len(),
        0,
        "{submitted}"
    );

    // 状态可查，但管理员接口仍然只有 JWT 能进。
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(&status_url)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(body_json(resp).await["session"]["status"], "submitted");

    let job_id = submitted["job_id"].as_str().unwrap();
    let resp = app
        .clone()
        .oneshot(authed_get(
            "/api/library/book/repair/pending?book_url=https%3A%2F%2Flocal.test%2Fagent",
            &admin,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let pending = body_json(resp).await;
    assert!(
        pending["reports"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["job_id"] == job_id),
        "{pending}"
    );

    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/library/book/repair/report?job_id={job_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    // 令牌可以提交正文修改，但不能借修复包改元数据。
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(&package_url)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let package = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    let mut src = zip::ZipArchive::new(Cursor::new(package)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..src.len() {
        let mut entry = src.by_index(i).unwrap();
        let name = entry.name().unwrap().to_string();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if name.ends_with("content.opf") {
            data = String::from_utf8(data)
                .unwrap()
                .replace("令牌修复书", "AI 擅自改名")
                .into_bytes();
        }
        out.start_file(name, SimpleFileOptions::default()).unwrap();
        out.write_all(&data).unwrap();
    }
    let renamed = out.finish().unwrap().into_inner();
    let resp = app
        .clone()
        .oneshot(multipart_upload(
            &submit_url,
            "renamed.zip",
            "application/zip",
            renamed,
            "",
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    let metadata_error = body["report"]["issues"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["code"] == "metadata_changed" && i["severity"] == "error");
    assert!(metadata_error, "AI 令牌修改元数据必须是错误：{body}");

    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/library/book/repair/agent/revoke",
            &serde_json::json!({"session_id": session_id}).to_string(),
            &admin,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let resp = app
        .oneshot(
            Request::builder()
                .uri(&status_url)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);

    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn epub_export_info_and_download() {
    let dir = temp_dir("export-epub");
    let cfg = test_config(&dir);
    let shared = db::init_shared(&cfg).await.expect("初始化共享库");
    let library = db::init_library(&cfg).await.expect("初始化馆藏库");
    let app = routes::build_router(shared.clone(), library.clone(), cfg);
    let user = register(&app, "epubuser").await;

    sqlx::query(
        "INSERT INTO library_books (book_url, tier, collected_at, last_accessed_at) \
         VALUES ('https://e.test/book', 'collection', 1, 1)",
    )
    .execute(&library)
    .await
    .unwrap();
    let store = Store::new(&dir);
    seed_meta(
        &store,
        "https://e.test/book",
        boranlib::library_store::meta::Seed {
            title: Some("文字书".into()),
            author: Some("作者：作者甲".into()),
            ..Default::default()
        },
    )
    .await;
    let chapters = vec![
        BookChapter {
            url: "https://e.test/c1".into(),
            title: Some("第一章".into()),
            book_url: Some("https://e.test/book".into()),
            index: 0,
            ..Default::default()
        },
        BookChapter {
            url: "https://e.test/c2".into(),
            title: Some("第二章".into()),
            book_url: Some("https://e.test/book".into()),
            index: 1,
            ..Default::default()
        },
    ];
    store_write::sync_toc(&library, &store, "https://e.test/book", &chapters)
        .await
        .unwrap();
    boranlib::library_store::index::sync_book(&store, "https://e.test/book").await;
    store_write::save_text_chapter(
        &store,
        "https://e.test/book",
        "https://e.test/c1",
        &text_blocks(&["第一章正文".into()]),
    )
    .await
    .unwrap();

    let resp = app
        .clone()
        .oneshot(authed_get(
            "/api/book/export/epub/info?book_url=https%3A%2F%2Fe.test%2Fbook",
            &user,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let info = body_json(resp).await;
    assert_eq!(info["text_chapters"], 2, "{info}");
    assert_eq!(info["cached_chapters"], 1);
    assert_eq!(info["missing_chapters"], 1);
    assert_eq!(info["complete"], false);

    let resp = app
        .clone()
        .oneshot(authed_get(
            "/api/book/export/epub?book_url=https%3A%2F%2Fe.test%2Fbook",
            &user,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()["content-type"], "application/epub+zip");
    assert_eq!(resp.headers()["x-written-chapters"], "1");
    let bytes = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    assert!(bytes.starts_with(b"PK\x03\x04"), "EPUB 必须是 ZIP");

    // 只有漫画章节的书没有正文目录，明确 409。
    sqlx::query(
        "INSERT INTO library_books (book_url, tier, book_source_type, last_accessed_at) \
         VALUES ('https://e.test/comic', 'collection', 2, 1)",
    )
    .execute(&library)
    .await
    .unwrap();
    let resp = app
        .clone()
        .oneshot(authed_get(
            "/api/book/export/epub?book_url=https%3A%2F%2Fe.test%2Fcomic",
            &user,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);

    let _ = std::fs::remove_dir_all(dir);
}

/// 元数据读写：普通账号可读、只有管理员能改；空补丁与非法值返回 400。
#[tokio::test]
async fn library_metadata_read_and_admin_write() {
    let dir = temp_dir("library-meta");
    let cfg = test_config(&dir);
    let shared = db::init_shared(&cfg).await.expect("初始化共享库");
    let library = db::init_library(&cfg).await.expect("初始化馆藏库");
    let app = routes::build_router(shared.clone(), library.clone(), cfg);
    let user = register(&app, "metauser").await;
    let admin = register_admin(&app, &shared, "metaadmin").await;

    sqlx::query(
        "INSERT INTO library_books (book_url, tier, last_accessed_at) \
         VALUES ('https://m.test/a', 'collection', 0)",
    )
    .execute(&library)
    .await
    .unwrap();
    let store = Store::new(&dir);
    seed_meta(
        &store,
        "https://m.test/a",
        boranlib::library_store::meta::Seed {
            title: Some("银河系漫游指南".into()),
            ..Default::default()
        },
    )
    .await;

    // 普通账号可读；未设置的可空字段返回 null、数组返回空。
    let resp = app
        .clone()
        .oneshot(authed_get(
            "/api/library/book/meta?book_url=https%3A%2F%2Fm.test%2Fa",
            &user,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let meta = body_json(resp).await;
    assert_eq!(meta["meta"]["name"], "银河系漫游指南");
    // OPF 建骨架时带默认语言；其余可空字段仍为 null。
    assert_eq!(meta["meta"]["language"], "zh");
    assert!(meta["meta"]["publisher"].is_null());
    assert!(meta["meta"]["pubdate"].is_null());
    assert!(meta["meta"]["tags"].as_array().unwrap().is_empty());

    // 普通账号不能写馆藏元数据。
    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/library/book/meta",
            r#"{"book_url":"https://m.test/a","language":"zh"}"#,
            &user,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // 管理员写入：标识 scheme 归一为小写，标签去空白。
    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/library/book/meta",
            r#"{"book_url":"https://m.test/a","language":"zh","series_name":"银河系漫游指南","series_index":1.0,"identifiers":[{"scheme":"ISBN","value":"9787532754687"}],"tags":[" 科幻 ","经典"]}"#,
            &admin,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let meta = body_json(resp).await;
    assert_eq!(meta["meta"]["language"], "zh");
    assert_eq!(meta["meta"]["series_index"], 1.0);
    assert_eq!(meta["meta"]["identifiers"][0]["scheme"], "isbn");
    assert_eq!(
        meta["meta"]["tags"],
        serde_json::json!(["科幻", "经典"]),
        "{meta}"
    );

    // 空补丁：400，避免静默成功。
    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/library/book/meta",
            r#"{"book_url":"https://m.test/a"}"#,
            &admin,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    // 不在馆藏里的书：404。
    let resp = app
        .clone()
        .oneshot(authed_get(
            "/api/library/book/meta?book_url=https%3A%2F%2Fm.test%2Fnone",
            &user,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);

    let _ = std::fs::remove_dir_all(dir);
}

/// OPDS 只接受 HTTP Basic；导航/书单/下载都走同一账号，且只列 `tier=collection`。
#[tokio::test]
async fn opds_requires_basic_and_exposes_collection() {
    use base64::Engine as _;

    fn basic_get(uri: &str, user: &str, pass: &str) -> Request<Body> {
        let raw = base64::engine::general_purpose::STANDARD.encode(format!("{user}:{pass}"));
        Request::builder()
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Basic {raw}"))
            .body(Body::empty())
            .unwrap()
    }

    let dir = temp_dir("opds");
    let cfg = test_config(&dir);
    let shared = db::init_shared(&cfg).await.expect("初始化共享库");
    let library = db::init_library(&cfg).await.expect("初始化馆藏库");
    let app = routes::build_router(shared.clone(), library.clone(), cfg);
    let _ = register(&app, "opdsuser").await;

    // 未带凭据：401 且必须给 WWW-Authenticate，否则阅读器不会弹账号框。
    let resp = app
        .clone()
        .oneshot(Request::builder().uri("/opds").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    assert!(resp.headers()["www-authenticate"]
        .to_str()
        .unwrap()
        .contains("Basic"));

    // 错口令：同样 401，不区分用户不存在/口令错误。
    let resp = app
        .clone()
        .oneshot(basic_get("/opds", "opdsuser", "wrong-pass"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    // 正确口令：导航 feed。
    let resp = app
        .clone()
        .oneshot(basic_get("/opds", "opdsuser", "secret123"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(resp.headers()["content-type"]
        .to_str()
        .unwrap()
        .contains("kind=navigation"));
    let body = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let nav = String::from_utf8(body.to_vec()).unwrap();
    assert!(nav.contains("/opds/books?kind=all"), "{nav}");
    assert!(nav.contains("全部馆藏"), "{nav}");

    // 两本馆藏 + 一本临时缓存；临时书不得出现在 OPDS 目录。
    sqlx::query(
        "INSERT INTO library_books (book_url, origin, tier, collected_at, \
         last_accessed_at, cached_chapters) \
         VALUES ('https://o.test/text', 'https://src.test', 'collection', 10, 100, 1)",
    )
    .execute(&library)
    .await
    .unwrap();
    let store = Store::new(&dir);
    seed_meta(
        &store,
        "https://o.test/text",
        boranlib::library_store::meta::Seed {
            title: Some("文字 & 书".into()),
            author: Some("作者：张三".into()),
            language: Some("zh".into()),
            publisher: Some("出版社".into()),
            pubdate: Some("2024-01-02".into()),
            series: Some("系列".into()),
            series_index: Some(2.0),
            ..Default::default()
        },
    )
    .await;
    sqlx::query(
        "INSERT INTO library_books (book_url, tier, collected_at, last_accessed_at, \
         book_source_type, cached_chapters) \
         VALUES ('https://o.test/comic', 'collection', 20, 200, 2, 1)",
    )
    .execute(&library)
    .await
    .unwrap();
    seed_meta(
        &store,
        "https://o.test/comic",
        boranlib::library_store::meta::Seed {
            title: Some("漫画书".into()),
            is_comic: true,
            ..Default::default()
        },
    )
    .await;
    sqlx::query(
        "INSERT INTO library_books (book_url, tier, last_accessed_at) \
         VALUES ('https://o.test/temp', 'temp', 300)",
    )
    .execute(&library)
    .await
    .unwrap();
    sqlx::query("INSERT INTO library_tags (book_url, tag) VALUES ('https://o.test/text', '科幻')")
        .execute(&library)
        .await
        .unwrap();

    // 下载复用导出管线：文字书必须有完整书目录才能导出 EPUB。
    let chapters = vec![BookChapter {
        url: "https://o.test/text/1".into(),
        title: Some("第一章".into()),
        book_url: Some("https://o.test/text".into()),
        index: 0,
        ..Default::default()
    }];
    store_write::sync_toc(&library, &store, "https://o.test/text", &chapters)
        .await
        .unwrap();
    boranlib::library_store::index::sync_book(&store, "https://o.test/text").await;
    store_write::save_text_chapter(
        &store,
        "https://o.test/text",
        "https://o.test/text/1",
        &text_blocks(&["正文".into()]),
    )
    .await
    .unwrap();

    // 第一页 limit=1：最近阅读的漫画在前，且给出 next 游标。
    let resp = app
        .clone()
        .oneshot(basic_get(
            "/opds/books?kind=all&limit=1",
            "opdsuser",
            "secret123",
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(resp.headers()["content-type"]
        .to_str()
        .unwrap()
        .contains("kind=acquisition"));
    let first = String::from_utf8(
        axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(first.contains("漫画书"), "{first}");
    assert!(!first.contains("临时书"), "临时缓存不得进 OPDS: {first}");
    assert!(first.contains("rel=\"next\""), "{first}");
    assert!(first.contains("/opds/download/cbz?book_url="), "{first}");
    assert!(!first.contains("/opds/download/epub"), "{first}");

    // 文字书：IP 元数据、标签、EPUB acquisition 都要出现。
    let resp = app
        .clone()
        .oneshot(basic_get("/opds/books?kind=text", "opdsuser", "secret123"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let text = String::from_utf8(
        axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(text.contains("<title>文字 &amp; 书</title>"), "{text}");
    assert!(
        text.contains("<author><name>张三</name></author>"),
        "{text}"
    );
    assert!(text.contains("<dc:language>zh</dc:language>"), "{text}");
    assert!(
        text.contains("<dc:publisher>出版社</dc:publisher>"),
        "{text}"
    );
    assert!(text.contains("<dc:issued>2024-01-02</dc:issued>"), "{text}");
    assert!(
        text.contains("<category term=\"series:系列\" label=\"系列 #2\"/>"),
        "{text}"
    );
    assert!(text.contains("<category term=\"科幻\""), "{text}");
    assert!(
        text.contains("/opds/download/epub?book_url=https%3A%2F%2Fo.test%2Ftext"),
        "{text}"
    );

    // 下载复用导出管线：Basic 通过后返回真正的 EPUB。
    let resp = app
        .clone()
        .oneshot(basic_get(
            "/opds/download/epub?book_url=https%3A%2F%2Fo.test%2Ftext",
            "opdsuser",
            "secret123",
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()["content-type"], "application/epub+zip");
    let _ = std::fs::remove_dir_all(dir);
}

/// 整机数据迁移：导出包能下载，下载内容能原样通过导入校验并暂存，取消后状态清空。
#[tokio::test]
async fn admin_data_export_download_and_import_staging() {
    let (app, pool, dir) = test_app("data-transfer").await;
    let admin = register_admin(&app, &pool, "dataadmin").await;

    let resp = app
        .clone()
        .oneshot(authed_post("/api/admin/data/export", "", &admin))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let out = body_json(resp).await;
    assert_eq!(out["ok"], true);
    let url = out["download_url"]
        .as_str()
        .expect("download_url")
        .to_string();
    assert!(
        url.starts_with("/api/admin/data/export/download?token="),
        "{url}"
    );
    let file_name = out["file_name"].as_str().expect("file_name").to_string();

    // 下载接口只认短时 token（鉴权中间件白名单），不能带 Bearer。
    let resp = app
        .clone()
        .oneshot(Request::builder().uri(&url).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers()["content-type"], "application/zip");
    let zip = axum::body::to_bytes(resp.into_body(), 256 * 1024 * 1024)
        .await
        .unwrap();
    assert!(zip.starts_with(b"PK"), "导出包应是 ZIP");

    // 同一份包重新导入：校验数据库后暂存，等待重启。
    let resp = app
        .clone()
        .oneshot(multipart_upload(
            "/api/admin/data/import",
            &file_name,
            "application/zip",
            zip.to_vec(),
            &admin,
        ))
        .await
        .unwrap();
    let status = resp.status();
    let body = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let staged: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(staged["restart_required"], true);

    let resp = app
        .clone()
        .oneshot(authed_get("/api/admin/data/import", &admin))
        .await
        .unwrap();
    let status = body_json(resp).await;
    assert_eq!(status["pending"], true);
    assert_eq!(status["import"]["original_name"], file_name);

    let resp = app
        .clone()
        .oneshot(authed_delete("/api/admin/data/import", &admin))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let resp = app
        .clone()
        .oneshot(authed_get("/api/admin/data/import", &admin))
        .await
        .unwrap();
    assert_eq!(body_json(resp).await["pending"], false);

    // 非 ZIP 内容在入口就被拒绝，不会产生暂存目录。
    let resp = app
        .clone()
        .oneshot(multipart_upload(
            "/api/admin/data/import",
            "bad.zip",
            "application/zip",
            b"not a zip".to_vec(),
            &admin,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    // 无效下载 token 被鉴权层拦下。
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/api/admin/data/export/download?token=deadbeef")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    let _ = std::fs::remove_dir_all(dir);
}

/// 存储维护：管理员能读到临时层/磁盘/各类暂存目录；清理只动过期数据，
/// 不碰修复备份与回收站；普通账号无权访问。
#[tokio::test]
async fn admin_library_storage_reports_and_protects_backups() {
    let dir = temp_dir("library-storage");
    let cfg = test_config(&dir);
    let shared = db::init_shared(&cfg).await.expect("初始化共享库");
    let library = db::init_library(&cfg).await.expect("初始化馆藏库");
    let app = routes::build_router(shared.clone(), library, cfg);
    let admin = register_admin(&app, &shared, "storageadmin").await;
    let user = register(&app, "storageuser").await;

    let store = Store::new(&dir);
    store.create_layout().unwrap();
    let root = store.root();
    let job = root.join(".repair/jobs/job-test");
    let backup = root.join(".repair/history/book-test/20260101-job");
    std::fs::create_dir_all(&job).unwrap();
    std::fs::write(job.join("package.zip"), b"still pending").unwrap();
    std::fs::create_dir_all(&backup).unwrap();
    std::fs::write(backup.join("oread.json"), b"{}").unwrap();
    let export = dir.join("exports/1");
    std::fs::create_dir_all(&export).unwrap();
    std::fs::write(export.join("book.epub"), b"export").unwrap();

    let resp = app
        .clone()
        .oneshot(authed_get("/api/library/storage", &user))
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::FORBIDDEN,
        "普通账号不能看存储维护"
    );

    let resp = app
        .clone()
        .oneshot(authed_get("/api/library/storage", &admin))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    assert_eq!(body["ok"], true, "{body}");
    assert!(body["temp"]["ttl_days"].is_u64(), "{body}");
    assert!(body["disk"]["floor_mb"].is_u64(), "{body}");
    let cleanable = body["cleanable"].as_array().unwrap();
    assert!(cleanable
        .iter()
        .any(|b| b["label"] == "修复暂存" && b["entries"] == 1));
    assert!(cleanable
        .iter()
        .any(|b| b["label"] == "导出残留" && b["bytes"] == 6));
    let protected = body["protected"].as_array().unwrap();
    assert!(protected
        .iter()
        .any(|b| b["label"] == "修复备份" && b["entries"] == 1));

    // 未过期的修复暂存与备份都不该被清理掉。
    let resp = app
        .clone()
        .oneshot(authed_post("/api/library/storage/clean", "{}", &admin))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "{:?}", body_json(resp).await);
    assert!(job.join("package.zip").is_file(), "未过期的修复暂存不能删");
    assert!(backup.join("oread.json").is_file(), "修复备份必须受保护");
    assert!(
        export.join("book.epub").is_file(),
        "1 小时内的导出文件不能删"
    );

    let _ = std::fs::remove_dir_all(dir);
}

/// 修复包必须拦截常见但正则容易漏掉的外网/脚本写法（DOM 属性、实体编码）。
#[tokio::test]
async fn repair_rejects_dom_remote_resources_and_encoded_javascript() {
    use std::io::{Cursor, Read, Write};

    use boranlib::library_store::{text_blocks, ChapterItem, OpfMeta, Store, Tier};
    use zip::write::SimpleFileOptions;

    let dir = temp_dir("repair-active-content");
    let cfg = test_config(&dir);
    let shared = db::init_shared(&cfg).await.expect("初始化共享库");
    let library = db::init_library(&cfg).await.expect("初始化馆藏库");
    let app = routes::build_router(shared.clone(), library.clone(), cfg);
    let admin = register_admin(&app, &shared, "repaircontent").await;

    let book_url = "https://local.test/repair-content";
    let encoded = "https%3A%2F%2Flocal.test%2Frepair-content";
    let store = Store::new(&dir);
    store.create_layout().unwrap();
    let mut meta = OpfMeta::new(book_url, "外链修复书");
    let item = ChapterItem {
        id: "ch-0001".into(),
        href: "chapters/ch-0001-a.xhtml".into(),
        title: "第一章".into(),
        url: Some("https://local.test/repair-content/1".into()),
        is_volume: false,
    };
    meta.chapters.push(item.clone());
    let book_dir = store.ensure_skeleton(Tier::Temp, &meta).await.unwrap();
    store
        .write_chapter(&book_dir, "zh", &item, &text_blocks(&["原始正文".into()]))
        .await
        .unwrap();

    let resp = app
        .clone()
        .oneshot(authed_get(
            &format!("/api/library/book/repair/export?book_url={encoded}"),
            &admin,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let package = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();

    const PAYLOAD: &str = r#"<link rel="stylesheet" href="https://evil.example/a.css"/><img srcset="https://evil.example/b.png 1x"/><video poster="https://evil.example/c.jpg"></video><div style="background-image:url(https://evil.example/d.png)">x</div><a href="java&#x73;cript:alert(1)">x</a><img src="https&#58;//evil.example/e.png"/>"#;
    let mut src = zip::ZipArchive::new(Cursor::new(package)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..src.len() {
        let mut entry = src.by_index(i).unwrap();
        let name = entry.name().unwrap().to_string();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if name.ends_with("ch-0001-a.xhtml") {
            let text = String::from_utf8(data)
                .unwrap()
                .replace("</body>", &format!("{PAYLOAD}</body>"));
            data = text.into_bytes();
        }
        out.start_file(name, SimpleFileOptions::default()).unwrap();
        out.write_all(&data).unwrap();
    }
    let package = out.finish().unwrap().into_inner();

    let resp = app
        .clone()
        .oneshot(multipart_upload(
            &format!("/api/library/book/repair/import?book_url={encoded}"),
            "active.zip",
            "application/zip",
            package,
            &admin,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    let report = &body["report"];
    let codes: Vec<&str> = report["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["severity"] == "error")
        .filter_map(|i| i["code"].as_str())
        .collect();
    assert!(codes.contains(&"external_resource"), "{report}");
    assert!(codes.contains(&"active_javascript_url"), "{report}");

    let resp = app
        .clone()
        .oneshot(authed_post(
            "/api/library/book/repair/apply",
            &serde_json::json!({
                "job_id": report["job_id"],
                "revision": report["current_revision"],
            })
            .to_string(),
            &admin,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CONFLICT);
    let after = std::fs::read_to_string(book_dir.join("OEBPS/chapters/ch-0001-a.xhtml")).unwrap();
    assert!(
        after.contains("原始正文"),
        "有错误的修复包不能写入原书：{after}"
    );
    assert!(!after.contains("evil.example"), "{after}");

    let _ = std::fs::remove_dir_all(dir);
}

/// 书籍信息编辑只保留元数据/封面视图；旧的正文与文件编辑路由已下线。
#[tokio::test]
async fn admin_book_info_editor_only_exposes_meta_and_cover() {
    use boranlib::library_store::{text_blocks, ChapterItem, OpfMeta, Store, Tier};

    let dir = temp_dir("book-info-edit");
    let cfg = test_config(&dir);
    let shared = db::init_shared(&cfg).await.expect("初始化共享库");
    let library = db::init_library(&cfg).await.expect("初始化馆藏库");
    let app = routes::build_router(shared.clone(), library.clone(), cfg);
    let admin = register_admin(&app, &shared, "infoadmin").await;

    let book_url = "https://local.test/info-edit";
    let encoded = "https%3A%2F%2Flocal.test%2Finfo-edit";
    let store = Store::new(&dir);
    store.create_layout().unwrap();
    let mut meta = OpfMeta::new(book_url, "信息编辑测试书");
    let item = ChapterItem {
        id: "ch-0001".into(),
        href: "chapters/ch-0001-a.xhtml".into(),
        title: "第一章".into(),
        url: Some("https://local.test/info-edit/1".into()),
        is_volume: false,
    };
    meta.chapters.push(item.clone());
    let book_dir = store.ensure_skeleton(Tier::Temp, &meta).await.unwrap();
    store
        .write_chapter(&book_dir, "zh", &item, &text_blocks(&["正文".into()]))
        .await
        .unwrap();

    let resp = app
        .clone()
        .oneshot(authed_get(
            &format!("/api/library/book/edit?book_url={encoded}"),
            &admin,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = body_json(resp).await;
    assert_eq!(body["kind"], "text");
    assert_eq!(body["meta"]["title"], "信息编辑测试书");
    assert_eq!(body["chapters"].as_array().unwrap().len(), 1);

    // 高级编辑入口已移除，不能再通过旧路由改正文或文件。
    let resp = app
        .clone()
        .oneshot(authed_get(
            &format!("/api/library/book/edit/files?book_url={encoded}"),
            &admin,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    let resp = app
        .oneshot(authed_post(
            "/api/library/book/edit/chapter",
            &serde_json::json!({
                "book_url": book_url,
                "chapter_url": item.url,
                "revision": 0,
                "paragraphs": ["改正文"],
            })
            .to_string(),
            &admin,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);

    let _ = std::fs::remove_dir_all(dir);
}
