# core + bridge: how a ported area uses them

`nuvio.core` = storage, HTTP, time, log, config, startup. `nuvio.bridge` = protocol types, events, server.
Both are the core owner's. You may add your own lines to `../app.blood` and `../routes.blood`.

## Bridge methods
In `<area>/bridge.blood`:

    pub fn method_options(method: str) -> Option<nuvio.bridge.MethodOptions> {
        match method {
            "account.languages" => .Some(nuvio.bridge.MethodOptions.serial()),   // or .beside(), or a literal
            _ => .None,
        }
    }

    pub fn handle(app: nuvio.App, call: nuvio.bridge.Call) -> str
        needs { std.sys.Fs, std.sys.Clock } fails { nuvio.bridge.BridgeError } {
        let id = call.str_param("id")?
        app.core.storage.put_string("nuvio_x", nuvio.core.profile_key("key", 1i32), .Some(id))
        app.bridge.emit("account", "{\"ok\":true}")
        "{}"                                  // the "result" JSON text, same bytes as Rust
    }

Then add one line each to `routes.blood` `method_options` and `dispatch` (and `snapshot_topics`/`snapshot`).
A handler may need any of: Fs, Clock, Random, http.Client, std.tasks.Tasks. Not Stdio or Env (worker threads
cannot use them; read env at startup): log with `app.bridge.log(tag, message)`.
Rust `bridge.register(name, options, handler)` = the two functions above. Blood cannot store a handler.

- Errors: `BridgeError.failed(msg)`, `.invalid(msg)`, `.of(code, msg)`, `.stale()`.
- Params: `call.str_param`, `opt_str`, `bool_param`, `opt_bool`, `i64_param`, `opt_i64`, `opt_array`, `get`.
- Events: `app.bridge.emit(topic, json)`, `emit_for_epoch`, `epoch()`, `bump_epoch()`, `request_shutdown()`.
- A save that does not reach disk turns the call's reply into an error by itself.

## Storage (`app.core.storage`, port of Store)
Methods take the store name first: `get_string(store, key)`, `put_string(store, key, Option<str>)`,
`get/put_boolean`, `get/put_int`, `get/put_float`, `get/put_string_set`, `put_strings(store, [Change])`,
`try_put_string(s)`, `contains`, `entries`, `remove`, `clear_profile_data(id)`, `wipe`, `keep_unreadable`.
Rust `store("x").update(..)` = read with `entries`, then one `put_strings`/`try_put_strings`.

## Nuvio server (`app.core.supabase`, port of SupabaseClient)
`rpc(name, params_json)`, `invoke_function(name, body_json)`, `request(method, path, query, body, headers)`,
`storage_download(bucket, path)`, `PostgrestQuery.from("t").select("*").eq("id", "5").run(app.core.supabase)`.
All return `std.json.Value`, fail `nuvio.core.SupabaseError` (`.message()`, `.status()`), and need
`{ http.Client, std.sys.Fs, std.sys.Clock, std.sys.Random }`. Sign-in: `sign_in_with_password`, `sign_up`,
`sign_out`, `current_session()`, `current_user_id()`, `session_generation()` (changes on sign-in/out/renewal).
Server choice: `active_server_configuration`, `save_custom_server`, `use_official_server`, then
`app.core.apply_server_configuration()`; `discover_server(address)`; `probe_network(real, supabase)`.

## HTTP (`needs { http.Client }`)
`nuvio.core.http_get(url, headers)`, `get_text`, `post_json(url, headers, json_text)`, `send(request)` for
custom `http.ClientRequest`s. No redirects, 30 s. Errors: `HttpError.Status` / `.Network`.
Tests: `provide { http.Client.Stub(config) }`.

## State (Rust StateFlow)
Use a `std.sync.Mutex<T>` field: `m.with { mut v => ... }`. Handlers run on several threads. There are no
collectors: after changing a value, emit the topic (or call the code that cares) yourself. A struct holding
a Mutex must be released: add it to `App.close` (`std.sync.Mutex.into_inner(move m)`).

## Other
`now_millis()`, `now_iso()`, `millis_to_iso`, `iso_to_millis`, `redact`; logging: `app.bridge.log(tag, msg)` (`log_line` is main thread only).

## Tests
    provide { std.sys.MemFs, std.sys.Clock.Fixed } {
        let app = nuvio.App.new(nuvio.core.Core.for_tests(.None)?)
        defer nuvio.App.close(move app)
        ...
    }
MemFs tests run natively (`blood test <dir>`); `--engine vm` refuses them. Native builds need clang 16+.
No system clang? User-local on Ubuntu: `apt-get download clang-21 libclang-common-21-dev libgcc-16-dev`,
`dpkg-deb -x` each into a folder, put `--gcc-install-dir=<folder>/usr/lib/gcc/x86_64-linux-gnu/16` in
`<folder>/usr/lib/llvm-21/bin/clang.cfg`, set `BLOOD_CC` to that `clang` (not a wrapper script).

Before pushing bridge code run `blood build` in `engine/`: `blood check` does not catch a handler that uses
something worker threads may not.

## Also in core
Release dates (`parse_episode_release_local_date`, `.._epoch_ms`, `is_episode_release_aired`,
`days_until_episode_release`), `format_release_date_for_display`, `format_local_time(ms, us_layout)`,
`KotlinRandom.new(seed)`, `BoolSetting`, `SyncedSettings`, `record_diagnostic`.
