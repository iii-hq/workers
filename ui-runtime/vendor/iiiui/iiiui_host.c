/*
 * iiiui: the host globals of a VM made with IIIUI_HOST_GLOBALS (design.md §3.1, §4.1): setTimeout, clearTimeout,
 * setInterval, clearInterval, queueMicrotask, performance.now and console. The timers live here, in C, sorted by due
 * time; the host runs them with iiiui_vm_run_timers() (iiiui.c) when iiiui_vm_next_timer() says one is due.
 */
#include <math.h>
#include <stdlib.h>
#include <string.h>

#include "iiiui_internal.h"

/* A console line longer than this is cut and ends in "…". */
#define LOG_MAX 16384

/* --- timers --- */

void iiiui_timer_release(iiiui_vm *vm, iiiui_timer *t) {
    JS_FreeValue(vm->ctx, t->func);
    for (int i = 0; i < t->argc; i++) JS_FreeValue(vm->ctx, t->argv[i]);
    js_free(vm->ctx, t->argv);
    t->argv = NULL;
    t->argc = 0;
}

void iiiui_timers_free(iiiui_vm *vm) {
    for (int i = 0; i < vm->timer_count; i++) iiiui_timer_release(vm, &vm->timers[i]);
    js_free(vm->ctx, vm->timers);
    vm->timers = NULL;
    vm->timer_count = vm->timer_cap = 0;
}

int iiiui_timer_insert(iiiui_vm *vm, const iiiui_timer *t) {
    if (vm->timer_count == vm->timer_cap) {
        /* js_realloc counts against the VM's memory limit, so a script can't grow it past the heap it has. */
        int cap = vm->timer_cap ? vm->timer_cap * 2 : 16;
        iiiui_timer *p = js_realloc(vm->ctx, vm->timers, sizeof(iiiui_timer) * (size_t)cap);
        if (!p) return -1;
        vm->timers = p;
        vm->timer_cap = cap;
    }
    int at = vm->timer_count;
    while (at > 0 && (vm->timers[at - 1].due > t->due ||
                      (vm->timers[at - 1].due == t->due && vm->timers[at - 1].seq > t->seq)))
        at--;
    memmove(vm->timers + at + 1, vm->timers + at, sizeof(iiiui_timer) * (size_t)(vm->timer_count - at));
    vm->timers[at] = *t;
    vm->timer_count++;
    return 0;
}

/* The delay argument in ns: ToNumber, NaN as 0, truncated to [0, 2^31 - 1] ms. */
static int delay_ns(JSContext *ctx, int argc, JSValueConst *argv, int64_t *out) {
    double ms = 0;
    if (argc >= 2 && !JS_IsUndefined(argv[1]) && JS_ToFloat64(ctx, &ms, argv[1])) return -1;
    if (isnan(ms) || ms < 0) ms = 0;
    if (ms > 2147483647.0) ms = 2147483647.0;
    *out = (int64_t)trunc(ms) * 1000000;
    return 0;
}

/* setTimeout(fn, ms, ...args) (magic 0) and setInterval(fn, ms, ...args) (magic 1). */
static JSValue js_set_timer(JSContext *ctx, JSValueConst this_val, int argc, JSValueConst *argv, int magic) {
    (void)this_val;
    iiiui_vm *vm = JS_GetContextOpaque(ctx);
    /* The insert is O(timers), and 10 000 calls run between two of the engine's interrupt polls. */
    if (iiiui_deadline_passed(vm)) {
        iiiui_throw_interrupted(ctx);
        return JS_EXCEPTION;
    }
    if (argc < 1 || !JS_IsFunction(ctx, argv[0]))
        return JS_ThrowTypeError(ctx, "%s: the callback must be a function", magic ? "setInterval" : "setTimeout");
    int64_t delay;
    if (delay_ns(ctx, argc, argv, &delay)) return JS_EXCEPTION;
    /* An interval below 4 ms is 4 ms, and so is a timeout nested more than 5 deep (set from a timer's callback, or
     * its jobs, set from a timer's...), as in browsers: neither can spin the loop. */
    if ((magic || vm->timer_nesting > 5) && delay < 4000000) delay = 4000000;
    iiiui_timer t = {
        .due = iiiui_now_ns() + delay,
        .period = magic ? delay : 0,
        .seq = vm->next_timer_seq,
        .id = vm->next_timer_id,
        .nesting = vm->timer_nesting < 1000 ? vm->timer_nesting + 1 : 1000,
        .argc = argc > 2 ? argc - 2 : 0,
        .func = JS_DupValue(ctx, argv[0]),
        .argv = NULL,
    };
    if (t.argc) {
        t.argv = js_malloc(ctx, sizeof(JSValue) * (size_t)t.argc);
        if (!t.argv) {
            JS_FreeValue(ctx, t.func);
            return JS_EXCEPTION;
        }
        for (int i = 0; i < t.argc; i++) t.argv[i] = JS_DupValue(ctx, argv[i + 2]);
    }
    if (iiiui_timer_insert(vm, &t) < 0) {
        iiiui_timer_release(vm, &t);
        return JS_EXCEPTION;
    }
    vm->next_timer_seq++;
    vm->next_timer_id = vm->next_timer_id == INT32_MAX ? 1 : vm->next_timer_id + 1;
    return JS_NewInt32(ctx, t.id);
}

/* clearTimeout(id) and clearInterval(id): either clears either kind, as in browsers. */
static JSValue js_clear_timer(JSContext *ctx, JSValueConst this_val, int argc, JSValueConst *argv) {
    (void)this_val;
    iiiui_vm *vm = JS_GetContextOpaque(ctx);
    /* The id scan is O(timers): see js_set_timer. */
    if (iiiui_deadline_passed(vm)) {
        iiiui_throw_interrupted(ctx);
        return JS_EXCEPTION;
    }
    if (argc < 1 || !JS_IsNumber(argv[0])) return JS_UNDEFINED;
    int32_t id;
    if (JS_ToInt32(ctx, &id, argv[0])) return JS_EXCEPTION;
    if (id <= 0) return JS_UNDEFINED;
    if (id == vm->running_timer) {
        vm->running_cleared = 1;
        return JS_UNDEFINED;
    }
    for (int i = 0; i < vm->timer_count; i++) {
        if (vm->timers[i].id != id) continue;
        iiiui_timer t = vm->timers[i];
        memmove(vm->timers + i, vm->timers + i + 1, sizeof(iiiui_timer) * (size_t)(vm->timer_count - i - 1));
        vm->timer_count--;
        iiiui_timer_release(vm, &t);
        break;
    }
    return JS_UNDEFINED;
}

/* --- queueMicrotask --- */

static JSValue call_job(JSContext *ctx, int argc, JSValueConst *argv) {
    (void)argc;
    return JS_Call(ctx, argv[0], JS_UNDEFINED, 0, NULL);
}

static JSValue js_queue_microtask(JSContext *ctx, JSValueConst this_val, int argc, JSValueConst *argv) {
    (void)this_val;
    if (argc < 1 || !JS_IsFunction(ctx, argv[0]))
        return JS_ThrowTypeError(ctx, "queueMicrotask: the callback must be a function");
    if (JS_EnqueueJob(ctx, call_job, 1, argv) < 0) return JS_EXCEPTION;
    return JS_UNDEFINED;
}

/* --- performance.now --- */

static JSValue js_performance_now(JSContext *ctx, JSValueConst this_val, int argc, JSValueConst *argv) {
    (void)this_val, (void)argc, (void)argv;
    iiiui_vm *vm = JS_GetContextOpaque(ctx);
    return JS_NewFloat64(ctx, (double)(iiiui_now_ns() - vm->created) / 1e6);
}

/* --- console --- */

typedef struct line {
    char buf[LOG_MAX + 4]; /* room for "…" */
    size_t n;
    int full;
} line;

static void line_add(line *l, const char *s, size_t len) {
    if (l->full) return;
    if (l->n + len > LOG_MAX) {
        /* Cut on a UTF-8 boundary. */
        size_t room = LOG_MAX - l->n;
        while (room > 0 && ((unsigned char)s[room] & 0xC0) == 0x80) room--;
        memcpy(l->buf + l->n, s, room);
        l->n += room;
        memcpy(l->buf + l->n, "\xE2\x80\xA6", 3);
        l->n += 3;
        l->full = 1;
        return;
    }
    memcpy(l->buf + l->n, s, len);
    l->n += len;
}

/*
 * Adds String(v); "<unprintable>" when that throws an ordinary exception. -1 when the conversion met the watchdog or
 * out of memory: console.* must leave with it pending (iiiui_conversion_fatal).
 */
static int line_add_string(iiiui_vm *vm, line *l, JSValueConst v) {
    JSContext *ctx = vm->ctx;
    JSValue str = JS_UNDEFINED;
    if (JS_IsSymbol(v)) {
        /* ToString throws on a symbol; String(symbol) is "Symbol(description)". */
        str = JS_Call(ctx, vm->string_fn, JS_UNDEFINED, 1, &v);
        if (JS_IsException(str)) {
            if (iiiui_conversion_fatal(vm)) return -1;
            line_add(l, "<unprintable>", 13);
            return 0;
        }
        v = str;
    }
    size_t len;
    const char *s = JS_ToCStringLen(ctx, &len, v);
    JS_FreeValue(ctx, str);
    if (!s) {
        if (iiiui_conversion_fatal(vm)) return -1;
        line_add(l, "<unprintable>", 13);
        return 0;
    }
    line_add(l, s, len);
    JS_FreeCString(ctx, s);
    return 0;
}

/* One argument of console.*; -1 when console.* must leave (see line_add_string). */
static int line_add_value(iiiui_vm *vm, line *l, JSValueConst v) {
    JSContext *ctx = vm->ctx;
    if (JS_IsString(v) || !JS_IsObject(v) || JS_IsFunction(ctx, v)) return line_add_string(vm, l, v);
    if (JS_IsError(ctx, v)) {
        if (line_add_string(vm, l, v)) return -1;
        JSValue stack = JS_GetPropertyStr(ctx, v, "stack");
        int rc = 0;
        if (JS_IsString(stack)) {
            line_add(l, "\n", 1);
            rc = line_add_string(vm, l, stack);
        } else if (JS_IsException(stack)) {
            rc = iiiui_conversion_fatal(vm) ? -1 : 0;
        }
        JS_FreeValue(ctx, stack);
        return rc;
    }
    JSValue json = JS_JSONStringify(ctx, v, JS_UNDEFINED, JS_UNDEFINED);
    int rc;
    if (JS_IsException(json)) {
        /* A cycle, a BigInt, a throwing getter: String(x) instead. */
        rc = iiiui_conversion_fatal(vm) ? -1 : line_add_string(vm, l, v);
    } else {
        rc = line_add_string(vm, l, JS_IsString(json) ? json : v);
    }
    JS_FreeValue(ctx, json);
    return rc;
}

/* console.debug/log/info/warn/error; magic is the iiiui_log_level. */
static JSValue js_console(JSContext *ctx, JSValueConst this_val, int argc, JSValueConst *argv, int magic) {
    (void)this_val;
    iiiui_vm *vm = JS_GetContextOpaque(ctx);
    if (!vm->log) return JS_UNDEFINED;
    line *l = malloc(sizeof(line));
    if (!l) return JS_ThrowOutOfMemory(ctx);
    l->n = 0;
    l->full = 0;
    for (int i = 0; i < argc && !l->full; i++) {
        if (i) line_add(l, " ", 1);
        if (line_add_value(vm, l, argv[i])) {
            /* The watchdog or out of memory: no line, and the exception leaves console.* as it would any call. */
            free(l);
            return JS_EXCEPTION;
        }
    }
    /* Past the deadline nothing is logged: a conversion that an async function's promise saved from the interrupt (P4)
     * came back with the line. As __host_send's array path. */
    if (iiiui_deadline_passed(vm)) {
        free(l);
        iiiui_throw_interrupted(ctx);
        return JS_EXCEPTION;
    }
    iiiui_fix_surrogates((uint8_t *)l->buf, l->n);
    vm->log(vm->host_opaque, (iiiui_log_level)magic, (const uint8_t *)l->buf, l->n);
    free(l);
    return JS_UNDEFINED;
}

/* --- install --- */

static int set_fn(JSContext *ctx, JSValueConst obj, const char *name, JSValue fn) {
    if (JS_IsException(fn)) return -1;
    return JS_SetPropertyStr(ctx, obj, name, fn) < 0 ? -1 : 0;
}

int iiiui_host_globals_install(iiiui_vm *vm) {
    JSContext *ctx = vm->ctx;
    JSValueConst g = vm->global;
    if (set_fn(ctx, g, "setTimeout", JS_NewCFunctionMagic(ctx, js_set_timer, "setTimeout", 2, JS_CFUNC_generic_magic, 0)) ||
        set_fn(ctx, g, "setInterval", JS_NewCFunctionMagic(ctx, js_set_timer, "setInterval", 2, JS_CFUNC_generic_magic, 1)) ||
        set_fn(ctx, g, "clearTimeout", JS_NewCFunction(ctx, js_clear_timer, "clearTimeout", 1)) ||
        set_fn(ctx, g, "clearInterval", JS_NewCFunction(ctx, js_clear_timer, "clearInterval", 1)) ||
        set_fn(ctx, g, "queueMicrotask", JS_NewCFunction(ctx, js_queue_microtask, "queueMicrotask", 1)))
        return -1;

    JSValue perf = JS_NewObject(ctx);
    if (JS_IsException(perf)) return -1;
    if (set_fn(ctx, perf, "now", JS_NewCFunction(ctx, js_performance_now, "now", 0))) {
        JS_FreeValue(ctx, perf);
        return -1;
    }
    if (JS_SetPropertyStr(ctx, g, "performance", perf) < 0) return -1;

    static const struct { const char *name; iiiui_log_level level; } methods[] = {
        {"debug", IIIUI_LOG_DEBUG}, {"log", IIIUI_LOG_INFO}, {"info", IIIUI_LOG_INFO},
        {"warn", IIIUI_LOG_WARN},   {"error", IIIUI_LOG_ERROR},
    };
    JSValue console = JS_NewObject(ctx);
    if (JS_IsException(console)) return -1;
    for (size_t i = 0; i < sizeof(methods) / sizeof(methods[0]); i++) {
        JSValue fn = JS_NewCFunctionMagic(ctx, js_console, methods[i].name, 1, JS_CFUNC_generic_magic, (int)methods[i].level);
        if (set_fn(ctx, console, methods[i].name, fn)) {
            JS_FreeValue(ctx, console);
            return -1;
        }
    }
    return JS_SetPropertyStr(ctx, g, "console", console) < 0 ? -1 : 0;
}
