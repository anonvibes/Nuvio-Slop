//! Port of plugins/runtime/* (PluginRuntime, JsRuntime, JsBindings, HostModule, HostFunctions,
//! CryptoBridge, FetchBridge, UrlBridge; DomBridge is plugin_dom.rs). The JS engine is QuickJS
//! (rquickjs), as in Kotlin; the three scripts in js/ are copied from JsBindings.kt.
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use rquickjs::function::{Async, Func, Rest};
use rquickjs::{AsyncContext, AsyncRuntime, Ctx, FromJs, Function, Object, Value};
use serde_json::{json, Map};
use tokio_util::sync::CancellationToken;

use crate::app::App;
use crate::core::log::line;

use super::plugin_crypto::*;
use super::plugin_dom::DomBridge;
use super::plugin_models::{PluginRuntimeResult, PluginSubtitleResult};
use super::stream_helpers::{primitive_content, to_stream_clear_keys};

pub const MAX_CONCURRENT_PLUGINS: usize = 10;
pub const PLUGIN_TIMEOUT_MS: u64 = 60_000;
const MAX_PLUGIN_TIMER_DELAY_MS: i64 = 60_000;
const MAX_FETCH_HEADER_VALUE_CHARS: usize = 8 * 1024;
const FETCH_TRUNCATION_SUFFIX: &str = "\n...[truncated]";

const POLYFILL_CODE: &str = include_str!("js/polyfill.js");
const CALL_CODE: &str = include_str!("js/call.js");
const SETTINGS_CALL_CODE: &str = include_str!("js/settings_call.js");

static SCRAPER_SEMAPHORE: Lazy<tokio::sync::Semaphore> = Lazy::new(|| tokio::sync::Semaphore::new(MAX_CONCURRENT_PLUGINS));

/// Kotlin `object PluginRuntime`.
pub struct PluginRuntime;

impl PluginRuntime {
    /// Runs one scraper's `getStreams`. Dropping the future stops the script.
    #[allow(clippy::too_many_arguments)]
    pub async fn execute_plugin(
        app: &Arc<App>,
        code: &str,
        tmdb_id: &str,
        media_type: &str,
        season: Option<i32>,
        episode: Option<i32>,
        scraper_id: &str,
        scraper_settings: &BTreeMap<String, serde_json::Value>,
    ) -> anyhow::Result<Vec<PluginRuntimeResult>> {
        let call_args = json!({"tmdbId": tmdb_id, "mediaType": media_type, "season": season, "episode": episode});
        let script = Script {
            code: code.to_string(),
            scraper_id: scraper_id.to_string(),
            settings_json: serde_json::to_string(scraper_settings)?,
            call_args_json: call_args.to_string(),
            call_code: CALL_CODE,
        };
        let raw = run_bounded(app, script).await?;
        Ok(parse_json_results(&raw))
    }

    /// Kotlin `getPluginSettingsLayout`: None when the plugin's settings script fails.
    pub async fn get_plugin_settings_layout(app: &Arc<App>, code: &str, scraper_id: &str) -> anyhow::Result<Option<String>> {
        let script = Script {
            code: code.to_string(),
            scraper_id: scraper_id.to_string(),
            settings_json: "{}".into(),
            call_args_json: "{}".into(),
            call_code: SETTINGS_CALL_CODE,
        };
        match run_bounded(app, script).await {
            Ok(layout) => Ok(Some(layout)),
            Err(error) if error.is::<tokio::time::error::Elapsed>() => Err(error),
            Err(_) => Ok(None),
        }
    }
}

struct Script {
    code: String,
    scraper_id: String,
    settings_json: String,
    call_args_json: String,
    call_code: &'static str,
}

/// The script runs on its own blocking thread: QuickJS values cannot move between threads.
async fn run_bounded(app: &Arc<App>, script: Script) -> anyhow::Result<String> {
    let _permit = SCRAPER_SEMAPHORE.acquire().await?;
    let token = CancellationToken::new();
    let _guard = token.clone().drop_guard();
    let app = app.clone();
    let handle = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || {
        handle.block_on(async move {
            let limit = Duration::from_millis(PLUGIN_TIMEOUT_MS);
            tokio::select! {
                _ = token.cancelled() => Err(anyhow::anyhow!("plugin cancelled")),
                result = tokio::time::timeout(limit, run_script(app, script, token.clone())) => match result {
                    Ok(result) => result,
                    Err(elapsed) => Err(anyhow::Error::new(elapsed)),
                },
            }
        })
    })
    .await?
}

/// One argument from a script, read the way Kotlin's `args[i]` was (`toString()`, `as? Number`).
struct Arg {
    text: Option<String>,
    number: Option<f64>,
    flag: Option<bool>,
}

impl<'js> FromJs<'js> for Arg {
    fn from_js(ctx: &Ctx<'js>, value: Value<'js>) -> rquickjs::Result<Self> {
        let number = value.as_number();
        let flag = value.as_bool();
        let text = if value.is_null() || value.is_undefined() {
            None
        } else if let Some(string) = value.as_string() {
            Some(string.to_string().unwrap_or_default())
        } else if let Some(flag) = flag {
            Some(flag.to_string())
        } else if let Some(number) = number {
            Some(number.to_string())
        } else {
            ctx.json_stringify(value)?.map(|s| s.to_string()).transpose()?
        };
        Ok(Self { text, number, flag })
    }
}

fn text(args: &[Arg], index: usize, default: &str) -> String {
    args.get(index).and_then(|a| a.text.clone()).unwrap_or_else(|| default.to_string())
}

fn bytes(args: &[Arg], index: usize) -> anyhow::Result<Vec<u8>> { plugin_hex_to_byte_array(&text(args, index, "")) }

fn thrown(error: anyhow::Error) -> rquickjs::Error {
    rquickjs::Error::new_from_js_message("argument", "result", error.to_string())
}

fn hex_result(result: anyhow::Result<Vec<u8>>) -> rquickjs::Result<String> { result.map(hex::encode).map_err(thrown) }

async fn run_script(app: Arc<App>, script: Script, token: CancellationToken) -> anyhow::Result<String> {
    let runtime = AsyncRuntime::new()?;
    let deadline = Instant::now() + Duration::from_millis(PLUGIN_TIMEOUT_MS);
    let interrupt = token.clone();
    runtime.set_interrupt_handler(Some(Box::new(move || interrupt.is_cancelled() || Instant::now() > deadline))).await;
    let context = AsyncContext::full(&runtime).await?;

    let captured: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let done = Arc::new(tokio::sync::Notify::new());
    let dom = Rc::new(RefCell::new(DomBridge::default()));
    let (sink, notify) = (captured.clone(), done.clone());
    context
        .async_with(async |ctx| {
            let run = (|| -> rquickjs::Result<()> {
                register_host(&ctx, &app, &script, sink, notify)?;
                register_fetch(&ctx, &app)?;
                register_url(&ctx)?;
                register_crypto(&ctx)?;
                register_dom(&ctx, dom)?;
                evaluate(&ctx, POLYFILL_CODE)?;
                evaluate(&ctx, &format!(
                    "var module = {{ exports: {{}} }};\nvar exports = module.exports;\n(function() {{\n{}\n}})();",
                    script.code
                ))?;
                evaluate(&ctx, &script.call_code)
            })();
            if let Err(error) = run {
                // Never the exception text: it can quote URLs.
                let _ = ctx.catch();
                return Err(anyhow::anyhow!("Plugin script failed: {error}"));
            }
            done.notified().await;
            Ok(())
        })
        .await??;
    let result = captured.borrow_mut().take().ok_or_else(|| anyhow::anyhow!("Plugin returned nothing"));
    result
}

fn evaluate(ctx: &Ctx<'_>, source: &str) -> rquickjs::Result<()> {
    let mut options = rquickjs::context::EvalOptions::default();
    options.strict = false;
    ctx.eval_with_options::<Value<'_>, _>(source, options).map(|_| ())
}

fn register_host<'js>(
    ctx: &Ctx<'js>,
    app: &Arc<App>,
    script: &Script,
    sink: Rc<RefCell<Option<String>>>,
    notify: Arc<tokio::sync::Notify>,
) -> rquickjs::Result<()> {
    let globals = ctx.globals();
    globals.set("__plugin_sleep", Function::new(ctx.clone(), Async(|args: Rest<Arg>| {
        let millis = args.0.first().and_then(|a| a.number).map_or(0, |n| (n as i64).clamp(0, MAX_PLUGIN_TIMER_DELAY_MS));
        async move { tokio::time::sleep(Duration::from_millis(millis as u64)).await }
    }))?)?;
    let console = Object::new(ctx.clone())?;
    for level in ["log", "error", "warn", "info", "debug"] {
        let id = script.scraper_id.clone();
        console.set(level, Function::new(ctx.clone(), move |args: Rest<Arg>| {
            let message: Vec<String> = args.0.iter().map(|a| a.text.clone().unwrap_or_else(|| "null".into())).collect();
            line("PluginRuntime", &format!("Plugin:{id} {}", message.join(" ")));
        })?)?;
    }
    globals.set("console", console)?;
    let id = script.scraper_id.clone();
    globals.set("__get_scraper_id", Func::from(move || id.clone()))?;
    let settings = script.settings_json.clone();
    globals.set("__get_scraper_settings", Func::from(move || settings.clone()))?;
    let app = app.clone();
    globals.set("__get_tmdb_api_key", Func::from(move || app.metadata.tmdb_settings_repository.effective_api_key()))?;
    let call_args = script.call_args_json.clone();
    globals.set("__get_call_args", Func::from(move || call_args.clone()))?;
    globals.set("__capture_result", Function::new(ctx.clone(), move |args: Rest<Arg>| {
        let mut slot = sink.borrow_mut();
        if slot.is_none() { *slot = Some(text(&args.0, 0, "[]")); }
        notify.notify_one();
    })?)?;
    Ok(())
}

fn register_fetch<'js>(ctx: &Ctx<'js>, app: &Arc<App>) -> rquickjs::Result<()> {
    // Either side may come first: a plugin can abort before the request has started.
    let aborts: Arc<Mutex<HashMap<String, CancellationToken>>> = Arc::default();
    let globals = ctx.globals();
    let held = aborts.clone();
    globals.set("__native_abort_fetch", Function::new(ctx.clone(), move |args: Rest<Arg>| {
        held.lock().entry(text(&args.0, 0, "")).or_default().cancel();
    })?)?;
    let app = app.clone();
    globals.set("__native_fetch", Function::new(ctx.clone(), Async(move |args: Rest<Arg>| {
        let args = args.0;
        let url = text(&args, 0, "");
        let method = text(&args, 1, "GET");
        let headers = text(&args, 2, "{}");
        let body_kind = text(&args, 3, "none");
        let body = text(&args, 4, "");
        let follow = args.get(5).and_then(|a| a.flag).unwrap_or(true);
        let abort = aborts.lock().entry(text(&args, 6, "")).or_default().clone();
        let app = app.clone();
        async move {
            tokio::select! {
                // The plugin has already rejected its promise; this answer is ignored.
                _ = abort.cancelled() => "{}".to_string(),
                result = perform_fetch(&app, &url, &method, &headers, &body_kind, &body, follow) => match result {
                    Ok(answer) => answer,
                    Err(error) => {
                        line("PluginRuntime", &format!("Fetch bridge error for {method}"));
                        json!({"ok": false, "status": 0, "statusText": error.to_string(), "url": url,
                               "body": "", "bodyBase64": "", "headers": {}}).to_string()
                    }
                },
            }
        }
    }))?)?;
    Ok(())
}

fn truncate(value: &str) -> String {
    if value.chars().count() <= MAX_FETCH_HEADER_VALUE_CHARS { return value.to_string(); }
    let keep = MAX_FETCH_HEADER_VALUE_CHARS - FETCH_TRUNCATION_SUFFIX.len();
    value.chars().take(keep).collect::<String>() + FETCH_TRUNCATION_SUFFIX
}

async fn perform_fetch(
    app: &Arc<App>,
    url: &str,
    method: &str,
    headers_json: &str,
    body_kind: &str,
    body: &str,
    follow_redirects: bool,
) -> anyhow::Result<String> {
    let mut headers: BTreeMap<String, String> = serde_json::from_str::<Map<String, serde_json::Value>>(headers_json)
        .map(|m| m.iter().filter_map(|(k, v)| primitive_content(v).map(|v| (k.clone(), v))).collect())
        .unwrap_or_default();
    if !headers.keys().any(|k| k.eq_ignore_ascii_case("User-Agent")) {
        let version = crate::core::config::VERSION_NAME;
        let version = if version.trim().is_empty() { "dev" } else { version };
        headers.insert(
            "User-Agent".into(),
            format!("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Nuvio/{version}"),
        );
    }
    let body_bytes = match body_kind {
        "base64" => Some(base64::engine::general_purpose::STANDARD.decode(body)?),
        "none" | "text" => None,
        other => anyhow::bail!("Unsupported fetch body kind: {other}"),
    };
    let response = crate::content::http_request_raw(
        &app.core,
        method,
        url,
        &headers,
        if body_kind == "text" { body } else { "" },
        follow_redirects,
        crate::content::DEFAULT_RAW_HTTP_RESPONSE_MAX_BYTES,
        body_bytes.as_deref(),
    )
    .await?;
    let response_headers: Map<String, serde_json::Value> = response.headers.iter()
        .map(|(k, v)| (k.to_lowercase(), json!(truncate(v))))
        .collect();
    Ok(json!({
        "ok": (200..=299).contains(&response.status),
        "status": response.status,
        "url": response.url,
        "statusText": response.status_text,
        "body": response.body,
        "bodyBase64": base64::engine::general_purpose::STANDARD.encode(&response.body_bytes),
        "headers": response_headers,
    })
    .to_string())
}

fn parse_url(text: &str) -> String {
    let empty = json!({"protocol": "", "host": "", "hostname": "", "port": "", "pathname": "/", "search": "", "hash": ""});
    let Ok(parsed) = url::Url::parse(text) else { return empty.to_string() };
    let host = parsed.host_str().unwrap_or("");
    let port = parsed.port().map(|p| p.to_string()).unwrap_or_default();
    let search = parsed.query().filter(|q| !q.is_empty()).map(|q| format!("?{q}")).unwrap_or_default();
    let hash = parsed.fragment().filter(|f| !f.is_empty()).map(|f| format!("#{f}")).unwrap_or_default();
    let path = if parsed.path().is_empty() { "/" } else { parsed.path() };
    json!({
        "protocol": format!("{}:", parsed.scheme()),
        "host": if port.is_empty() { host.to_string() } else { format!("{host}:{port}") },
        "hostname": host,
        "port": port,
        "pathname": path,
        "search": search,
        "hash": hash,
    })
    .to_string()
}

fn register_url<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<()> {
    ctx.globals().set("__parse_url", Function::new(ctx.clone(), |args: Rest<Arg>| parse_url(&text(&args.0, 0, "")))?)
}

fn register_crypto<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<()> {
    let globals = ctx.globals();
    macro_rules! host {
        ($name:literal, |$args:ident| -> $ty:ty $body:block) => {
            globals.set($name, Function::new(ctx.clone(), |$args: Rest<Arg>| -> $ty {
                let $args = $args.0;
                $body
            })?)?;
        };
    }
    fn int(args: &[Arg], index: usize, default: i64) -> i64 {
        args.get(index).and_then(|a| a.number).map_or(default, |n| n as i64)
    }
    host!("__crypto_get_random_values_hex", |a| -> String {
        hex::encode(plugin_get_random_values(int(&a, 0, 0).max(0) as usize))
    });
    host!("__crypto_digest_hex_raw", |a| -> rquickjs::Result<String> {
        hex_result(bytes(&a, 1).and_then(|data| plugin_digest(&text(&a, 0, "SHA256"), &data)))
    });
    host!("__crypto_hmac_hex_raw", |a| -> rquickjs::Result<String> {
        hex_result((|| plugin_hmac(&text(&a, 0, "SHA256"), &bytes(&a, 1)?, &bytes(&a, 2)?))())
    });
    host!("__crypto_pbkdf2_hex", |a| -> rquickjs::Result<String> {
        hex_result((|| {
            plugin_pbkdf2(&bytes(&a, 0)?, &bytes(&a, 1)?, int(&a, 2, 1000), int(&a, 3, 256), &text(&a, 4, "SHA256"))
        })())
    });
    host!("__crypto_aes_encrypt_hex", |a| -> rquickjs::Result<String> {
        hex_result((|| plugin_aes_encrypt(&text(&a, 0, "AES-CBC"), &bytes(&a, 1)?, &bytes(&a, 2)?, &bytes(&a, 3)?))())
    });
    host!("__crypto_aes_decrypt_hex", |a| -> rquickjs::Result<String> {
        hex_result((|| plugin_aes_decrypt(&text(&a, 0, "AES-CBC"), &bytes(&a, 1)?, &bytes(&a, 2)?, &bytes(&a, 3)?))())
    });
    host!("__crypto_sign_hex", |a| -> rquickjs::Result<String> {
        hex_result((|| plugin_sign(&text(&a, 0, ""), &bytes(&a, 1)?, &bytes(&a, 2)?))())
    });
    host!("__crypto_verify_hex", |a| -> rquickjs::Result<bool> {
        (|| plugin_verify(&text(&a, 0, ""), &bytes(&a, 1)?, &bytes(&a, 2)?, &bytes(&a, 3)?))().map_err(thrown)
    });
    // Legacy hex/string bridges.
    host!("__crypto_digest_hex", |a| -> String {
        plugin_digest_hex(&text(&a, 0, "SHA256"), &text(&a, 1, "")).unwrap_or_default()
    });
    host!("__crypto_hmac_hex", |a| -> String {
        plugin_hmac_hex(&text(&a, 0, "SHA256"), &text(&a, 1, ""), &text(&a, 2, "")).unwrap_or_default()
    });
    host!("__crypto_base64_encode", |a| -> String { plugin_base64_encode(&text(&a, 0, "")) });
    host!("__crypto_base64_decode", |a| -> String { plugin_base64_decode(&text(&a, 0, "")).unwrap_or_default() });
    host!("__crypto_utf8_to_hex", |a| -> String { plugin_utf8_to_hex(&text(&a, 0, "")) });
    host!("__crypto_hex_to_utf8", |a| -> String { plugin_hex_to_utf8(&text(&a, 0, "")).unwrap_or_default() });
    Ok(())
}

fn register_dom<'js>(ctx: &Ctx<'js>, dom: Rc<RefCell<DomBridge>>) -> rquickjs::Result<()> {
    let globals = ctx.globals();
    macro_rules! host {
        ($name:literal, |$dom:ident, $args:ident| -> $ty:ty $body:block) => {{
            let held = dom.clone();
            globals.set($name, Function::new(ctx.clone(), move |$args: Rest<Arg>| -> $ty {
                let $args = $args.0;
                #[allow(unused_mut)]
                let mut $dom = held.borrow_mut();
                $body
            })?)?;
        }};
    }
    host!("__cheerio_load", |d, a| -> String { d.load(&text(&a, 0, "")) });
    host!("__cheerio_select", |d, a| -> String { d.select_in_document(&text(&a, 0, ""), &text(&a, 1, "")) });
    host!("__cheerio_find", |d, a| -> String { d.find(&text(&a, 0, ""), &text(&a, 1, ""), &text(&a, 2, "")) });
    host!("__cheerio_text", |d, a| -> String { d.text(&text(&a, 1, "")) });
    host!("__cheerio_document_html", |d, a| -> String { d.document_html(&text(&a, 0, "")) });
    host!("__cheerio_outer_html", |d, a| -> String { d.outer_html(&text(&a, 1, "")) });
    host!("__cheerio_matches", |d, a| -> bool { d.matches(&text(&a, 0, ""), &text(&a, 1, ""), &text(&a, 2, "")) });
    host!("__cheerio_children", |d, a| -> String { d.children(&text(&a, 0, ""), &text(&a, 1, "")) });
    host!("__cheerio_parent", |d, a| -> String { d.parents(&text(&a, 0, ""), &text(&a, 1, "")) });
    host!("__cheerio_inner_html", |d, a| -> String { d.inner_html(&text(&a, 1, "")) });
    host!("__cheerio_attr", |d, a| -> String { d.attr(&text(&a, 1, ""), &text(&a, 2, "")) });
    host!("__cheerio_next", |d, a| -> String { d.sibling(&text(&a, 0, ""), &text(&a, 1, ""), true) });
    host!("__cheerio_prev", |d, a| -> String { d.sibling(&text(&a, 0, ""), &text(&a, 1, ""), false) });
    Ok(())
}

fn parse_json_results(raw: &str) -> Vec<PluginRuntimeResult> {
    let Ok(serde_json::Value::Array(array)) = serde_json::from_str(raw) else { return Vec::new() };
    let present = |v: &serde_json::Value| primitive_content(v).filter(|s| !s.trim().is_empty());
    let string = |item: &Map<String, serde_json::Value>, key: &str| {
        item.get(key).and_then(present).filter(|s| !s.contains("[object"))
    };
    let headers = |item: &Map<String, serde_json::Value>| -> Option<BTreeMap<String, String>> {
        let map: BTreeMap<String, String> = item.get("headers")?.as_object()?.iter()
            .filter_map(|(k, v)| primitive_content(v).map(|v| (k.clone(), v)))
            .collect();
        (!map.is_empty()).then_some(map)
    };
    let number = |item: &Map<String, serde_json::Value>, key: &str| -> Option<i32> {
        item.get(key).and_then(primitive_content)?.parse().ok()
    };
    array.iter().filter_map(|element| {
        let item = element.as_object()?;
        let url = match item.get("url")? {
            serde_json::Value::Object(inner) => inner.get("url").and_then(present),
            value => present(value),
        }?;
        let subtitles: Option<Vec<PluginSubtitleResult>> = item.get("subtitles").and_then(|s| s.as_array()).map(|list| {
            list.iter().filter_map(|sub| {
                let sub = sub.as_object()?;
                Some(PluginSubtitleResult {
                    url: sub.get("url").and_then(primitive_content)?,
                    language: sub.get("language").and_then(primitive_content).unwrap_or_else(|| "Unknown".into()),
                    name: sub.get("name").and_then(primitive_content),
                    headers: headers(sub),
                })
            }).collect::<Vec<_>>()
        }).filter(|l| !l.is_empty());
        Some(PluginRuntimeResult {
            title: string(item, "title").or_else(|| string(item, "name")).unwrap_or_else(|| "Unknown".into()),
            name: string(item, "name"),
            url,
            quality: string(item, "quality"),
            size: string(item, "size"),
            language: string(item, "language"),
            provider: string(item, "provider"),
            type_: string(item, "type"),
            seeders: number(item, "seeders"),
            peers: number(item, "peers"),
            info_hash: string(item, "infoHash"),
            headers: headers(item),
            subtitles,
            clear_keys: to_stream_clear_keys(
                item.get("behaviorHints").and_then(|h| h.as_object()).and_then(|h| h.get("clearKeys")),
            ),
        })
    }).collect()
}
