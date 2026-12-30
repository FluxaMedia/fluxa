use super::host_functions::{
    BASE64_POLYFILL, CHEERIO_POLYFILL, CRYPTO_POLYFILL, TEXT_ENCODER_POLYFILL,
    register_host_functions,
};
use super::web_compat::WEB_COMPAT_POLYFILL;
use super::{PLUGIN_TIMEOUT_SECS, PluginHttpClient, plugin_memory_limit};
use crate::dom_bridge::DomBridge;
use rquickjs::{AsyncContext, AsyncRuntime, CatchResultExt, Function, Persistent, Promise};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::Duration;

struct QuickJsState {
    runtime: AsyncRuntime,
    context: AsyncContext,
}

thread_local! {
    static QUICKJS_STATE: RefCell<HashMap<String, QuickJsState>> =
        RefCell::new(HashMap::new());
    static SCRAPER_CACHE: RefCell<HashMap<(String, u64), Persistent<Function<'static>>>> =
        RefCell::new(HashMap::new());
}

pub(crate) const MAX_QUICKJS_PLUGIN_CONTEXTS: usize =
    if cfg!(target_os = "android") { 2 } else { 4 };

#[cfg(test)]
pub(crate) fn pooled_contexts() -> usize {
    QUICKJS_STATE.with(|state| state.borrow().len())
}

pub(super) fn keep_driving(runtime: &AsyncRuntime) {
    let drive = runtime.drive();
    tokio::task::spawn_local(async move {
        let mut drive = std::pin::pin!(drive);
        while drive.as_mut().await.is_err() {}
    });
}

pub(super) async fn drain(runtime: &AsyncRuntime) {
    while runtime.idle().await.is_err() {}
}

pub(super) async fn quickjs_context(
    scraper_id: &str,
) -> Result<(AsyncRuntime, AsyncContext, bool), String> {
    if let Some((runtime, context)) = QUICKJS_STATE.with(|state| {
        state
            .borrow()
            .get(scraper_id)
            .map(|state| (state.runtime.clone(), state.context.clone()))
    }) {
        return Ok((runtime, context, false));
    }

    let runtime = AsyncRuntime::new().map_err(|e| e.to_string())?;
    let context = AsyncContext::full(&runtime)
        .await
        .map_err(|e| e.to_string())?;
    let evicted = QUICKJS_STATE.with(|state| {
        let mut state = state.borrow_mut();
        let mut evicted = None;
        if state.len() >= MAX_QUICKJS_PLUGIN_CONTEXTS
            && let Some(key) = state.keys().next().cloned()
        {
            SCRAPER_CACHE.with(|cache| {
                cache.borrow_mut().retain(|(id, _), _| id != &key);
            });
            evicted = state.remove(&key);
        }
        state.insert(
            scraper_id.to_string(),
            QuickJsState {
                runtime: runtime.clone(),
                context: context.clone(),
            },
        );
        evicted
    });
    if let Some(old) = evicted {
        drain(&old.runtime).await;
        old.runtime.run_gc().await;
        drop(old.context);
        drop(old.runtime);
    }
    Ok((runtime, context, true))
}

pub(super) fn setup_script() -> String {
    let prelude = r#"
                    globalThis.global = globalThis;
                    globalThis.window = globalThis;
                    globalThis.self = globalThis;
                    "#;
    let tail = r#"globalThis.fetch = function(url, options) {
                        options = options || {};
                        var requestUrl = url && url.href ? String(url.href) : String(url);
                        var method = String(options.method || 'GET').toUpperCase();
                        var headersJson = JSON.stringify(__normalize_fetch_headers(options.headers));
                        var body = null;
                        var bodyIsBase64 = false;
                        if (options.body !== undefined && options.body !== null) {
                            var raw = options.body;
                            if (raw instanceof ArrayBuffer) raw = new Uint8Array(raw);
                            if (ArrayBuffer.isView(raw)) {
                                body = Buffer.from(new Uint8Array(raw.buffer, raw.byteOffset, raw.byteLength)).toString('base64');
                                bodyIsBase64 = true;
                            } else {
                                body = String(raw);
                            }
                        }
                        var followRedirects = options.redirect !== 'manual';
                        if (options.signal && options.signal.aborted) return Promise.reject(new Error('AbortError'));
                        return __native_fetch_async(requestUrl, method, headersJson, body, followRedirects, bodyIsBase64).then(function(raw) {
                            if (options.signal && options.signal.aborted) throw new Error('AbortError');
                            var parsed = JSON.parse(raw);
                            var response = {
                                ok: parsed.ok,
                                status: parsed.status,
                                statusText: parsed.statusText || '',
                                url: parsed.url || requestUrl,
                                headers: new Headers(parsed.headers || {}),
                                text: function() { return globalThis.__SYNC_BODY ? parsed.body : Promise.resolve(parsed.body); },
                                json: function() {
                                    var value = null;
                                    try {
                                        if (parsed.body !== null && parsed.body !== undefined && parsed.body !== '') value = JSON.parse(parsed.body);
                                    } catch (e) {}
                                    return globalThis.__SYNC_BODY ? value : Promise.resolve(value);
                                },
                                arrayBuffer: function() {
                                    var bytes = parsed.bodyBase64 ? Buffer.from(parsed.bodyBase64, 'base64') : Buffer.from(parsed.body || '', 'utf8');
                                    var buffer = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
                                    return globalThis.__SYNC_BODY ? buffer : Promise.resolve(buffer);
                                },
                                clone: function() { return response; }
                            };
                            return response;
                        });
                    };
                    var require = function(name) {
                        if (name.indexOf('cheerio') !== -1) return cheerio;
                        if (name === 'crypto-js') return CryptoJS;
                        throw new Error('module not available: ' + name);
                    };
                    "#;
    [
        prelude,
        WEB_COMPAT_POLYFILL,
        BASE64_POLYFILL,
        TEXT_ENCODER_POLYFILL,
        CRYPTO_POLYFILL,
        CHEERIO_POLYFILL,
        tail,
    ]
    .join("\n")
}

#[expect(
    clippy::too_many_arguments,
    reason = "FFI scraper contract has eight independently optional wire fields"
)]
pub(super) async fn run(
    client: Arc<dyn PluginHttpClient>,
    code: String,
    context_key: String,
    scraper_id: String,
    scraper_settings_json: String,
    tmdb_id: String,
    media_type: String,
    season: Option<i32>,
    episode: Option<i32>,
) -> Result<String, String> {
    let (qjs_rt, ctx, new_context) = quickjs_context(&context_key).await?;
    qjs_rt.set_memory_limit(plugin_memory_limit()).await;
    qjs_rt.set_max_stack_size(crate::PLUGIN_STACK_LIMIT).await;
    let deadline = std::time::Instant::now() + Duration::from_secs(PLUGIN_TIMEOUT_SECS);
    qjs_rt
        .set_interrupt_handler(Some(Box::new(move || std::time::Instant::now() > deadline)))
        .await;
    if new_context {
        keep_driving(&qjs_rt);
    }

    let dom = DomBridge::new();
    let mut code_hasher = std::collections::hash_map::DefaultHasher::new();
    code.hash(&mut code_hasher);
    let code_key = code_hasher.finish();

    let eval_result: rquickjs::Result<String> = ctx
        .async_with(async |ctx| {
            register_host_functions(&ctx, &dom, client)?;

            if new_context {
                let setup = setup_script();
                ctx.eval::<(), _>(setup).catch(&ctx).map_err(|e| {
                    rquickjs::Error::new_from_js_message("plugin", "setup", e.to_string())
                })?;
            }

            let scraper_settings_arg = if scraper_settings_json.trim().is_empty() {
                "{}".to_string()
            } else {
                scraper_settings_json.clone()
            };
            let cache_key = (context_key.clone(), code_key);
            let function = SCRAPER_CACHE.with(|cache| {
                let mut cache = cache.borrow_mut();
                if let Some(function) = cache.get(&cache_key) {
                    return function
                        .clone()
                        .restore(&ctx)
                        .map_err(|error| rquickjs::Error::new_from_js_message("plugin", "cache", error.to_string()));
                }

                let script = format!(
                    r#"(function() {{
                        return async function(scraperId, settingsJson, tmdbId, mediaType, season, episode) {{
                            globalThis.SCRAPER_ID = scraperId;
                            try {{
                                globalThis.SCRAPER_SETTINGS = JSON.parse(settingsJson || '{{}}');
                            }} catch (e) {{
                                globalThis.SCRAPER_SETTINGS = {{}};
                            }}
                            var module = {{ exports: {{}} }};
                            var exports = module.exports;
                            (function() {{
                                {code}
                            }})();
                            try {{
                                var getStreams = module.exports.getStreams || globalThis.getStreams;
                                if (!getStreams) return '[]';
                                var streams = await getStreams(tmdbId, mediaType, season, episode);
                                return JSON.stringify(streams || []);
                            }} catch (e) {{
                                console.error('[Fluxa] scraper execution failed: ' + String(e));
                                return '[]';
                            }} finally {{
                                __timer_cancel_all();
                            }}
                        }};
                    }})()"#,
                    code = code,
                );
                let function: Function = ctx.eval(script).catch(&ctx).map_err(|e| {
                    rquickjs::Error::new_from_js_message("plugin", "compile", e.to_string())
                })?;
                if cache.len() >= 32 {
                    cache.clear();
                }
                cache.insert(cache_key, Persistent::save(&ctx, function.clone()));
                Ok(function)
            })?;

            let promise: Promise = function.call((
                scraper_id,
                scraper_settings_arg,
                tmdb_id,
                media_type,
                season,
                episode,
            ))?;
            let result: String = promise.into_future().await.catch(&ctx).map_err(|e| {
                rquickjs::Error::new_from_js_message("plugin", "execute", e.to_string())
            })?;
            Ok(result)
        })
        .await
        .map_err(|e| e.to_string())?;

    let result = eval_result.map_err(|e| e.to_string())?;
    drain(&qjs_rt).await;
    Ok(result)
}
