/* A small face on QuickJS for the plugin runtime (streams/plugin_runtime.blood).
 *
 * Synchronous host functions call back into Blood (nuvio_js_host). Functions that return a promise are
 * queued; Blood takes them with nuvio_js_op_*, does the work and answers with nuvio_js_resolve.
 * No standard library modules are loaded, so a script can only reach what is defined here.
 */
#ifdef _WIN32
#define _CRT_RAND_S
#define _CRT_SECURE_NO_WARNINGS
#endif
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#ifndef _WIN32
#include <sys/random.h>
#endif
#include "quickjs.h"
#include "scripts.h"

#define NUVIO_STACK_LIMIT (512 * 1024)
#define NUVIO_MEMORY_LIMIT (256 * 1024 * 1024)

/* Exported by Blood. `host` answers with the length of its reply; `take` copies it out. The reply's
 * first byte: 's' text, 't' true, 'f' false, 'e' throw this message, 'u' undefined. */
extern uint64_t nuvio_js_host(uint64_t ctx, const uint8_t *name, size_t name_len, const uint8_t *args, size_t args_len);
extern void nuvio_js_host_take(uint64_t ctx, uint8_t *out, size_t out_len);

typedef struct {
    uint64_t id;
    JSValue resolve;
    JSValue reject;
    uint8_t *data;
    size_t len;
    int taken;
} Op;

typedef struct {
    JSRuntime *rt;
    JSContext *ctx;
    uint64_t host;
    int64_t deadline_ms;
    int interrupted;
    Op *ops;
    size_t op_count, op_cap;
    uint64_t next_id;
} Engine;

typedef struct {
    uint8_t *data;
    size_t len, cap;
    int failed;
} Buf;

static int64_t now_ms(void) {
    struct timespec ts;
    timespec_get(&ts, TIME_UTC);
    return (int64_t)ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

static int expired(Engine *e) {
    if (now_ms() > e->deadline_ms) e->interrupted = 1;
    return e->interrupted;
}

static int on_interrupt(JSContext *ctx, void *opaque) {
    (void)ctx;
    return expired(opaque);
}

static void put(Buf *b, const void *data, size_t len) {
    if (b->failed) return;
    if (b->len + len > b->cap) {
        size_t cap = (b->len + len) * 2 + 64;
        uint8_t *grown = realloc(b->data, cap);
        if (!grown) { b->failed = 1; return; }
        b->data = grown;
        b->cap = cap;
    }
    if (len) memcpy(b->data + b->len, data, len);
    b->len += len;
}

static void put_u32(Buf *b, uint32_t v) {
    uint8_t bytes[4] = { (uint8_t)v, (uint8_t)(v >> 8), (uint8_t)(v >> 16), (uint8_t)(v >> 24) };
    put(b, bytes, 4);
}

/* One argument: tag ('0' nothing, 's' string, 'n' number, 'b' boolean, 'j' JSON), length, text. */
static int put_arg(JSContext *ctx, Buf *b, JSValueConst value) {
    uint8_t tag = 's';
    JSValue shown;
    if (JS_IsNull(value) || JS_IsUndefined(value)) {
        put(b, "0", 1);
        put_u32(b, 0);
        return 0;
    }
    if (JS_IsString(value) || JS_IsNumber(value) || JS_IsBool(value)) {
        tag = JS_IsNumber(value) ? 'n' : JS_IsBool(value) ? 'b' : 's';
        shown = JS_DupValue(ctx, value);
    } else {
        tag = 'j';
        shown = JS_JSONStringify(ctx, value, JS_UNDEFINED, JS_UNDEFINED);
        if (JS_IsException(shown)) return -1;
        if (JS_IsUndefined(shown)) {
            put(b, "0", 1);
            put_u32(b, 0);
            return 0;
        }
    }
    size_t len = 0;
    const char *text = JS_ToCStringLen(ctx, &len, shown);
    JS_FreeValue(ctx, shown);
    if (!text) return -1;
    put(b, &tag, 1);
    put_u32(b, (uint32_t)len);
    put(b, text, len);
    JS_FreeCString(ctx, text);
    return 0;
}

static JSValue run_sync(Engine *e, const char *name, size_t name_len, const Buf *args) {
    JSContext *ctx = e->ctx;
    uint64_t len = nuvio_js_host(e->host, (const uint8_t *)name, name_len, args->data, args->len);
    if (len == 0) return JS_UNDEFINED;
    uint8_t *reply = malloc(len);
    if (!reply) return JS_ThrowOutOfMemory(ctx);
    nuvio_js_host_take(e->host, reply, len);
    JSValue out;
    switch (reply[0]) {
    case 's': out = JS_NewStringLen(ctx, (const char *)reply + 1, len - 1); break;
    case 't': out = JS_TRUE; break;
    case 'f': out = JS_FALSE; break;
    case 'e': {
        JSValue error = JS_NewError(ctx);
        JS_SetPropertyStr(ctx, error, "message", JS_NewStringLen(ctx, (const char *)reply + 1, len - 1));
        out = JS_Throw(ctx, error);
        break;
    }
    default: out = JS_UNDEFINED; break;
    }
    free(reply);
    return out;
}

static JSValue queue_op(Engine *e, const char *name, size_t name_len, const Buf *args) {
    JSContext *ctx = e->ctx;
    if (e->op_count == e->op_cap) {
        size_t cap = e->op_cap * 2 + 8;
        Op *grown = realloc(e->ops, cap * sizeof(Op));
        if (!grown) return JS_ThrowOutOfMemory(ctx);
        e->ops = grown;
        e->op_cap = cap;
    }
    Buf data = {0};
    put_u32(&data, (uint32_t)name_len);
    put(&data, name, name_len);
    put(&data, args->data, args->len);
    if (data.failed) { free(data.data); return JS_ThrowOutOfMemory(ctx); }
    JSValue funcs[2];
    JSValue promise = JS_NewPromiseCapability(ctx, funcs);
    if (JS_IsException(promise)) { free(data.data); return promise; }
    Op op = { ++e->next_id, funcs[0], funcs[1], data.data, data.len, 0 };
    e->ops[e->op_count++] = op;
    return promise;
}

static JSValue on_call(JSContext *ctx, JSValueConst this_val, int argc, JSValueConst *argv, int magic,
                       JSValueConst *func_data) {
    Engine *e = JS_GetContextOpaque(ctx);
    (void)this_val;
    size_t name_len = 0;
    const char *name = JS_ToCStringLen(ctx, &name_len, func_data[0]);
    if (!name) return JS_EXCEPTION;
    Buf args = {0};
    JSValue out = JS_UNDEFINED;
    for (int i = 0; i < argc; i++) {
        if (put_arg(ctx, &args, argv[i])) { out = JS_EXCEPTION; break; }
    }
    if (!JS_IsException(out)) {
        if (args.failed) out = JS_ThrowOutOfMemory(ctx);
        else out = magic ? queue_op(e, name, name_len, &args) : run_sync(e, name, name_len, &args);
    }
    free(args.data);
    JS_FreeCString(ctx, name);
    return out;
}

uint64_t nuvio_js_new(uint64_t host, uint64_t timeout_ms) {
    Engine *e = calloc(1, sizeof(Engine));
    if (!e) return 0;
    e->rt = JS_NewRuntime();
    if (!e->rt) { free(e); return 0; }
    e->host = host;
    e->deadline_ms = now_ms() + (int64_t)timeout_ms;
    JS_SetMaxStackSize(e->rt, NUVIO_STACK_LIMIT);
    JS_SetMemoryLimit(e->rt, NUVIO_MEMORY_LIMIT);
    JS_SetInterruptHandler(e->rt, on_interrupt, e);
    e->ctx = JS_NewContext(e->rt);
    if (!e->ctx) { JS_FreeRuntime(e->rt); free(e); return 0; }
    JS_SetContextOpaque(e->ctx, e);
    return (uint64_t)(uintptr_t)e;
}

static Engine *engine(uint64_t h) { return (Engine *)(uintptr_t)h; }

static void drop_error(JSContext *ctx) {
    JSValue error = JS_GetException(ctx);
    JS_FreeValue(ctx, error);
}

/* Defines a global function. `queued`: it returns a promise. */
void nuvio_js_define(uint64_t h, const uint8_t *name, size_t len, int32_t queued) {
    Engine *e = engine(h);
    JSContext *ctx = e->ctx;
    char *copy = malloc(len + 1);
    if (!copy) return;
    memcpy(copy, name, len);
    copy[len] = 0;
    JSValue data = JS_NewStringLen(ctx, copy, len);
    JSValue fn = JS_NewCFunctionData(ctx, on_call, 0, queued ? 1 : 0, 1, &data);
    JSValue global = JS_GetGlobalObject(ctx);
    JS_SetPropertyStr(ctx, global, copy, fn);
    JS_FreeValue(ctx, global);
    JS_FreeValue(ctx, data);
    free(copy);
}

static int32_t eval_text(Engine *e, const char *source, size_t len) {
    JSValue result = JS_Eval(e->ctx, source, len, "<plugin>", JS_EVAL_TYPE_GLOBAL);
    int failed = JS_IsException(result);
    JS_FreeValue(e->ctx, result);
    if (!failed) return 0;
    drop_error(e->ctx);
    return e->interrupted ? -2 : -1;
}

/* 0, -1 when the script threw, -2 when it ran out of time. */
int32_t nuvio_js_eval(uint64_t h, const uint8_t *source, size_t len) {
    char *copy = malloc(len + 1);
    if (!copy) return -1;
    memcpy(copy, source, len);
    copy[len] = 0;
    int32_t status = eval_text(engine(h), copy, len);
    free(copy);
    return status;
}

/* The bundled scripts: 0 polyfill, 1 call getStreams, 2 call onSettings. */
int32_t nuvio_js_eval_bundled(uint64_t h, int32_t which) {
    const unsigned char *source = which == 0 ? nuvio_js_polyfill : which == 1 ? nuvio_js_call : nuvio_js_settings_call;
    return eval_text(engine(h), (const char *)source, strlen((const char *)source));
}

/* Runs the promise jobs that are ready. -2 when out of time. */
int32_t nuvio_js_pump(uint64_t h) {
    Engine *e = engine(h);
    JSContext *ctx = NULL;
    for (;;) {
        if (expired(e)) return -2;
        int ran = JS_ExecutePendingJob(e->rt, &ctx);
        if (ran == 0) return 0;
        if (ran < 0) drop_error(ctx);
    }
}

static Op *next_op(Engine *e) {
    for (size_t i = 0; i < e->op_count; i++)
        if (!e->ops[i].taken) return &e->ops[i];
    return NULL;
}

/* Size of the next queued call not yet taken (8 bytes of id, then name and arguments); 0 when none. */
uint64_t nuvio_js_op_len(uint64_t h) {
    Op *op = next_op(engine(h));
    return op ? op->len + 8 : 0;
}

void nuvio_js_op_take(uint64_t h, uint8_t *out, size_t out_len) {
    Op *op = next_op(engine(h));
    if (!op || out_len < op->len + 8) return;
    for (int i = 0; i < 8; i++) out[i] = (uint8_t)(op->id >> (8 * i));
    memcpy(out + 8, op->data, op->len);
    op->taken = 1;
}

/* Answers a queued call with a string, or undefined when `has_text` is 0. */
void nuvio_js_resolve(uint64_t h, uint64_t id, const uint8_t *text, size_t len, int32_t has_text) {
    Engine *e = engine(h);
    for (size_t i = 0; i < e->op_count; i++) {
        if (e->ops[i].id != id) continue;
        Op op = e->ops[i];
        e->ops[i] = e->ops[--e->op_count];
        JSValue value = has_text ? JS_NewStringLen(e->ctx, (const char *)text, len) : JS_UNDEFINED;
        JSValue result = JS_Call(e->ctx, op.resolve, JS_UNDEFINED, 1, &value);
        if (JS_IsException(result)) drop_error(e->ctx);
        JS_FreeValue(e->ctx, result);
        JS_FreeValue(e->ctx, value);
        JS_FreeValue(e->ctx, op.resolve);
        JS_FreeValue(e->ctx, op.reject);
        free(op.data);
        return;
    }
}

void nuvio_js_free(uint64_t h) {
    Engine *e = engine(h);
    if (!e) return;
    for (size_t i = 0; i < e->op_count; i++) {
        JS_FreeValue(e->ctx, e->ops[i].resolve);
        JS_FreeValue(e->ctx, e->ops[i].reject);
        free(e->ops[i].data);
    }
    free(e->ops);
    JS_FreeContext(e->ctx);
    JS_FreeRuntime(e->rt);
    free(e);
}

/* The system's random bytes, for the plugins' crypto.getRandomValues. 0 when unavailable. */
int32_t nuvio_js_random(uint8_t *out, size_t len) {
#ifdef _WIN32
    for (size_t at = 0; at < len;) {
        unsigned int v = 0;
        if (rand_s(&v) != 0) return 0;
        for (int i = 0; i < 4 && at < len; i++) out[at++] = (uint8_t)(v >> (8 * i));
    }
    return 1;
#else
    for (size_t at = 0; at < len;) {
        ssize_t got = getrandom(out + at, len - at, 0);
        if (got <= 0) return 0;
        at += (size_t)got;
    }
    return 1;
#endif
}
