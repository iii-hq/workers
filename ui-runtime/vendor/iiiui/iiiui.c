/*
 * iiiui: see iiiui.h. The host globals live in iiiui_host.c, the bin-v1 encoder in iiiui_bin.c.
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#include "iiiui_internal.h"

/* After QuickJS's headers: <windows.h> defines its own TRUE and FALSE. */
#if defined(_WIN32)
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#else
#include <pthread.h>
#endif

#ifndef CONFIG_VERSION
#error "Bellard's QuickJS needs CONFIG_VERSION (the release date, e.g. \"2026-06-04\")"
#endif
#define IIIUI_ENGINE_NAME "quickjs " CONFIG_VERSION

int64_t iiiui_now_ns(void) {
#if defined(__APPLE__)
    /* Apple's CLOCK_MONOTONIC ticks in microseconds (and counts sleep), so a deadline 1 ns from now
     * (iiiui_vm_set_deadline(vm, 1): "stop it now") would not have passed on the next read. CLOCK_UPTIME_RAW is
     * mach_absolute_time in ns and stops in sleep, as Linux's CLOCK_MONOTONIC does. */
    return (int64_t)clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
#elif defined(_WIN32)
    /* QueryPerformanceCounter ticks in 100 ns on most machines, so a deadline 1 ns from now could still be ahead on the
     * next read, as with Apple's CLOCK_MONOTONIC: each read here, in any thread, returns at least 1 ns more than the one
     * before. */
    static _Atomic int64_t last;
    LARGE_INTEGER count, freq;
    QueryPerformanceCounter(&count);
    QueryPerformanceFrequency(&freq);
    int64_t t = count.QuadPart / freq.QuadPart * 1000000000 + count.QuadPart % freq.QuadPart * 1000000000 / freq.QuadPart;
    int64_t prev = atomic_load_explicit(&last, memory_order_relaxed);
    do {
        if (t <= prev) t = prev + 1;
    } while (!atomic_compare_exchange_weak_explicit(&last, &prev, t, memory_order_relaxed, memory_order_relaxed));
    return t;
#else
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000000000 + ts.tv_nsec;
#endif
}

const char *iiiui_engine(void) { return IIIUI_ENGINE_NAME; }

int iiiui_abi(void) { return IIIUI_ABI; }

/* --- the result buffer --- */

static int out_set(iiiui_vm *vm, const void *data, size_t len) {
    if (len + 1 > vm->out_cap) {
        size_t cap = vm->out_cap ? vm->out_cap : 256;
        while (cap < len + 1) cap *= 2;
        uint8_t *p = realloc(vm->out, cap);
        if (!p) {
            vm->out_len = 0;
            if (vm->out) vm->out[0] = 0;
            return -1;
        }
        vm->out = p;
        vm->out_cap = cap;
    }
    if (len) memcpy(vm->out, data, len);
    vm->out[len] = 0;
    vm->out_len = len;
    return 0;
}

static void out_set_str(iiiui_vm *vm, const char *s) { out_set(vm, s, strlen(s)); }

static void out_clear(iiiui_vm *vm) {
    vm->out_len = 0;
    if (vm->out) vm->out[0] = 0;
}

const uint8_t *iiiui_vm_result(const iiiui_vm *vm, size_t *len) {
    if (!vm) {
        if (len) *len = 0;
        return (const uint8_t *)"";
    }
    if (len) *len = vm->out_len;
    return vm->out ? vm->out : (const uint8_t *)"";
}

/* --- calls into the engine --- */

static void begin(iiiui_vm *vm) {
    out_clear(vm);
    vm->interrupted = 0;
    /* The stack limit counts from the caller's frame, on whichever thread this call runs. */
    JS_UpdateStackTop(vm->rt);
}

static iiiui_status interrupted(iiiui_vm *vm) {
    out_set_str(vm, "InternalError: interrupted");
    return IIIUI_INTERRUPTED;
}

/*
 * Takes the pending exception into the result and classifies it. Out of memory is a best guess: the engine throws
 * InternalError "out of memory" when it can, an InternalError without its message or null when even that runs out,
 * and the message itself may not convert; so a script that throws null also reads as out of memory. A thrown
 * non-Error whose own toString throws is an ordinary exception.
 */
static iiiui_status take_exception(iiiui_vm *vm) {
    JSContext *ctx = vm->ctx;
    JSValue exc = JS_GetException(ctx);
    size_t len = 0;
    const char *msg = JS_IsNull(exc) ? NULL : JS_ToCStringLen(ctx, &len, exc);
    int user_object = !msg && JS_IsObject(exc) && !JS_IsError(ctx, exc);
    if (!msg && !JS_IsNull(exc)) JS_FreeValue(ctx, JS_GetException(ctx)); /* the conversion's own exception */
    iiiui_status st = IIIUI_EXCEPTION;
    if (vm->interrupted) st = IIIUI_INTERRUPTED;
    else if (!msg ? !user_object : strcmp(msg, "InternalError: out of memory") == 0 || strcmp(msg, "InternalError") == 0)
        st = IIIUI_OUT_OF_MEMORY;
    if (msg) out_set(vm, msg, len);
    else if (st == IIIUI_EXCEPTION) out_set_str(vm, "<unprintable exception>");
    else if (st == IIIUI_INTERRUPTED) out_set_str(vm, "InternalError: interrupted");
    else out_set_str(vm, "InternalError: out of memory");
    if (msg) JS_FreeCString(ctx, msg);
    if (JS_IsObject(exc) && st != IIIUI_OUT_OF_MEMORY && !vm->interrupted) {
        JSValue stack = JS_GetPropertyStr(ctx, exc, "stack");
        if (JS_IsString(stack)) {
            size_t slen;
            const char *s = JS_ToCStringLen(ctx, &slen, stack);
            if (s && slen) {
                size_t base = vm->out_len;
                uint8_t *copy = malloc(base + 1 + slen);
                if (copy) {
                    memcpy(copy, vm->out, base);
                    copy[base] = '\n';
                    memcpy(copy + base + 1, s, slen);
                    out_set(vm, copy, base + 1 + slen);
                    free(copy);
                }
            }
            if (s) JS_FreeCString(ctx, s);
            else JS_FreeValue(ctx, JS_GetException(ctx));
        } else if (JS_IsException(stack)) {
            JS_FreeValue(ctx, JS_GetException(ctx));
        }
        JS_FreeValue(ctx, stack);
        /* A stack getter the watchdog stopped: the call is interrupted, not the script's exception. */
        if (vm->interrupted) {
            st = IIIUI_INTERRUPTED;
            out_set_str(vm, "InternalError: interrupted");
        }
    }
    JS_FreeValue(ctx, exc);
    iiiui_fix_surrogates(vm->out, vm->out_len);
    return st;
}

/*
 * Ends a call that produced v (consumed): the completion value as a string (nothing for undefined), or the exception.
 * Converting the value can run the script's code (a toString): the watchdog or out of memory there is the call's
 * status; an ordinary exception there leaves "<unprintable>". A call the watchdog stopped is interrupted even when
 * it came back with a value: a promise took the error (a Promise executor, the first part of an async function
 * turn it into a rejection) and the code after it ran on.
 */
static iiiui_status finish(iiiui_vm *vm, JSValue v) {
    if (JS_IsException(v)) return take_exception(vm);
    if (vm->interrupted) {
        JS_FreeValue(vm->ctx, v);
        return interrupted(vm);
    }
    iiiui_status st = IIIUI_OK;
    if (JS_IsUndefined(v)) {
        out_clear(vm);
    } else {
        size_t len;
        const char *s = JS_ToCStringLen(vm->ctx, &len, v);
        if (s && vm->interrupted) {
            /* The conversion (a toString) was stopped inside a promise and came back with a string. */
            JS_FreeCString(vm->ctx, s);
            st = interrupted(vm);
        } else if (s) {
            out_set(vm, s, len);
            JS_FreeCString(vm->ctx, s);
            iiiui_fix_surrogates(vm->out, vm->out_len);
        } else {
            st = take_exception(vm);
            if (st == IIIUI_EXCEPTION) {
                out_set_str(vm, "<unprintable>");
                st = IIIUI_OK;
            }
        }
    }
    JS_FreeValue(vm->ctx, v);
    return st;
}

int iiiui_deadline_passed(iiiui_vm *vm) {
    int64_t deadline = atomic_load_explicit(&vm->deadline, memory_order_relaxed);
    if (deadline == 0 || iiiui_now_ns() < deadline) return 0;
    vm->interrupted = 1;
    return 1;
}

void iiiui_throw_interrupted(JSContext *ctx) {
    JS_ThrowInternalError(ctx, "interrupted");
    JS_SetUncatchableException(ctx, 1);
}

/* The watchdog stopped the script: the conversion leaves with the interrupt pending, uncatchable. The conversion met it
 * itself, or an async function it called took it as its promise's rejection (P4) and the conversion went on to return
 * or to throw something catchable: thrown again, in place of what is pending. */
static int rethrow_interrupt(iiiui_vm *vm) {
    JS_FreeValue(vm->ctx, JS_GetException(vm->ctx));
    iiiui_throw_interrupted(vm->ctx);
    return 1;
}

int iiiui_conversion_fatal(iiiui_vm *vm) {
    JSContext *ctx = vm->ctx;
    if (vm->interrupted) return rethrow_interrupt(vm);
    JSValue exc = JS_GetException(ctx);
    int oom = JS_IsNull(exc);
    if (!oom && JS_IsObject(exc) && JS_IsError(ctx, exc)) {
        JSValue m = JS_GetPropertyStr(ctx, exc, "message");
        if (vm->interrupted) {
            /* The message getter met the watchdog, threw or not. */
            JS_FreeValue(ctx, m);
            JS_FreeValue(ctx, exc);
            return rethrow_interrupt(vm);
        }
        const char *s = JS_IsString(m) ? JS_ToCString(ctx, m) : NULL;
        if (JS_IsException(m) || (JS_IsString(m) && !s)) {
            JS_FreeValue(ctx, JS_GetException(ctx));
            oom = 1;
        } else if (s && strcmp(s, "out of memory") == 0) {
            oom = 1;
        }
        if (s) JS_FreeCString(ctx, s);
        JS_FreeValue(ctx, m);
    }
    if (oom) {
        JS_Throw(ctx, exc);
        return 1;
    }
    JS_FreeValue(ctx, exc);
    return 0;
}

static int interrupt_handler(JSRuntime *rt, void *opaque) {
    (void)rt;
    return iiiui_deadline_passed(opaque);
}

/* --- the watchdog ---
 * The engine calls interrupt_handler every 10 000 of its steps (a call, a backward jump) and in its builtins' long
 * loops; but one step can be a C call or an operator that works for milliseconds (String() of a big typed array, a
 * big object's spread, === of two long strings), so a loop of them ran seconds past the deadline. One thread for all
 * VMs sleeps until the earliest deadline and then asks the engine to poll at its next step (JS_RequestInterrupt):
 * past its deadline a script runs one step more. It asks again every 1 ms while the deadline has passed: the request
 * is a plain store that can lose a race with the engine's own counter update. */
#define WD_REPEAT_NS 1000000
#define WD_MAX_WAIT_NS 60000000000LL /* a far deadline: wake now and then (a 32-bit time_t can't hold INT64_MAX ns) */

static iiiui_vm *wd_vms;   /* every VM that set a deadline, until it is freed */
static int wd_running;     /* the thread runs (in this process: a fork's child has none) */
static int64_t wd_wake;    /* when the thread wakes next; 0 = when signalled */

static void wd_loop(void);

/* The lock, the condition variable and the thread, on each system's own. */
#if defined(_WIN32)
static SRWLOCK wd_mutex = SRWLOCK_INIT;
static CONDITION_VARIABLE wd_cond = CONDITION_VARIABLE_INIT;

static void wd_init(void) {}
static void wd_lock(void) { AcquireSRWLockExclusive(&wd_mutex); }
static void wd_unlock(void) { ReleaseSRWLockExclusive(&wd_mutex); }
static void wd_signal(void) { WakeConditionVariable(&wd_cond); }

/* Under wd_mutex: waits until `until` (iiiui_now_ns; 0 = none) or a signal. Windows waits whole milliseconds, rounded
 * up, and wakes on its timer's tick (up to ~16 ms late): the engine's own polls stop most scripts sooner. */
static void wd_wait(int64_t until) {
    DWORD ms = INFINITE;
    if (until) {
        int64_t rel = until - iiiui_now_ns();
        ms = rel <= 0 ? 0 : (DWORD)((rel + 999999) / 1000000);
    }
    SleepConditionVariableSRW(&wd_cond, &wd_mutex, ms, 0);
}

static DWORD WINAPI wd_main(LPVOID arg) {
    (void)arg;
    wd_loop();
    return 0;
}

static int wd_start(void) {
    HANDLE t = CreateThread(NULL, 0, wd_main, NULL, 0, NULL);
    if (!t) return -1;
    CloseHandle(t);
    return 0;
}
#else
static pthread_mutex_t wd_mutex = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t wd_cond;
static pthread_once_t wd_once = PTHREAD_ONCE_INIT;

static void wd_prepare(void) { pthread_mutex_lock(&wd_mutex); }
static void wd_parent(void) { pthread_mutex_unlock(&wd_mutex); }
static void wd_child(void) {
    wd_running = 0;
    wd_wake = 0;
    pthread_mutex_unlock(&wd_mutex);
}

static void wd_init_once(void) {
#if defined(__APPLE__)
    pthread_cond_init(&wd_cond, NULL);
#else
    pthread_condattr_t attr;
    pthread_condattr_init(&attr);
    pthread_condattr_setclock(&attr, CLOCK_MONOTONIC);
    pthread_cond_init(&wd_cond, &attr);
    pthread_condattr_destroy(&attr);
#endif
    pthread_atfork(wd_prepare, wd_parent, wd_child);
}

static void wd_init(void) { pthread_once(&wd_once, wd_init_once); }
static void wd_lock(void) { pthread_mutex_lock(&wd_mutex); }
static void wd_unlock(void) { pthread_mutex_unlock(&wd_mutex); }
static void wd_signal(void) { pthread_cond_signal(&wd_cond); }

/* Under wd_mutex: waits until `until` (iiiui_now_ns; 0 = none) or a signal. */
static void wd_wait(int64_t until) {
    if (!until) {
        pthread_cond_wait(&wd_cond, &wd_mutex);
        return;
    }
#if defined(__APPLE__)
    int64_t rel = until - iiiui_now_ns();
    if (rel < 0) rel = 0;
    struct timespec ts = {(time_t)(rel / 1000000000), (long)(rel % 1000000000)};
    pthread_cond_timedwait_relative_np(&wd_cond, &wd_mutex, &ts);
#else
    struct timespec ts = {(time_t)(until / 1000000000), (long)(until % 1000000000)};
    pthread_cond_timedwait(&wd_cond, &wd_mutex, &ts);
#endif
}

static void *wd_main(void *arg) {
    (void)arg;
    wd_loop();
    return NULL;
}

static int wd_start(void) {
    pthread_attr_t attr;
    pthread_attr_init(&attr);
    pthread_attr_setdetachstate(&attr, PTHREAD_CREATE_DETACHED);
#if defined(__APPLE__)
    pthread_attr_set_qos_class_np(&attr, QOS_CLASS_USER_INTERACTIVE, 0);
#endif
    pthread_t t;
    int rc = pthread_create(&t, &attr, wd_main, NULL) == 0 ? 0 : -1;
    pthread_attr_destroy(&attr);
    return rc;
}
#endif

static void wd_loop(void) {
    wd_lock();
    for (;;) {
        int64_t now = iiiui_now_ns(), next = 0;
        for (iiiui_vm *v = wd_vms; v; v = v->wd_next) {
            int64_t d = atomic_load_explicit(&v->deadline, memory_order_relaxed);
            if (d == 0) continue;
            if (d <= now) {
                JS_RequestInterrupt(v->ctx);
                d = now + WD_REPEAT_NS;
            }
            if (next == 0 || d < next) next = d;
        }
        if (next && next - now > WD_MAX_WAIT_NS) next = now + WD_MAX_WAIT_NS;
        wd_wake = next;
        wd_wait(next);
    }
}

/* 0, or -1 when the thread can't start: the engine's own polls still stop the script, within 10 000 steps. */
static int wd_arm(iiiui_vm *vm, int64_t deadline) {
    wd_init();
    wd_lock();
    if (!vm->wd_linked) {
        vm->wd_next = wd_vms;
        wd_vms = vm;
        vm->wd_linked = 1;
    }
    if (!wd_running && wd_start() == 0) wd_running = 1;
    if (wd_wake == 0 || deadline < wd_wake) wd_signal();
    int rc = wd_running ? 0 : -1;
    wd_unlock();
    return rc;
}

static void wd_forget(iiiui_vm *vm) {
    wd_lock();
    if (vm->wd_linked)
        for (iiiui_vm **p = &wd_vms; *p; p = &(*p)->wd_next)
            if (*p == vm) {
                *p = vm->wd_next;
                break;
            }
    wd_unlock();
}

int iiiui_vm_set_deadline(iiiui_vm *vm, uint64_t ns_from_now) {
    if (!vm) return 0;
    int64_t now = iiiui_now_ns(), d = 0;
    if (ns_from_now != 0) d = ns_from_now > (uint64_t)(INT64_MAX - now) ? INT64_MAX : now + (int64_t)ns_from_now;
    atomic_store_explicit(&vm->deadline, d, memory_order_relaxed);
    if (d == 0) return 0;
    /* "Stop it now" (dispose): at the next step, without waiting for the thread. */
    if (ns_from_now <= 1) JS_RequestInterrupt(vm->ctx);
    return wd_arm(vm, d);
}

/* --- __host_send --- */

static int send_to_host(iiiui_vm *vm, const uint8_t *data, size_t len, iiiui_kind kind) {
    return vm->host ? vm->host(vm->host_opaque, data, len, kind) : 0;
}

/* __host_send(x): x an array (BIN_V1), a string (TEXT), an ArrayBuffer or a typed array (BYTES). */
static JSValue js_host_send(JSContext *ctx, JSValueConst this_val, int argc, JSValueConst *argv) {
    (void)this_val;
    iiiui_vm *vm = JS_GetContextOpaque(ctx);
    if (argc < 1) return JS_ThrowTypeError(ctx, "__host_send: missing argument");
    JSValueConst x = argv[0];
    int rc = 0;
    int is_array = JS_IsObject(x) ? JS_IsArray(ctx, x) : 0;
    if (is_array < 0) return JS_EXCEPTION;
    if (is_array) {
        /* A getter or a toJSON could call back in while the shared buffer is half written. */
        if (vm->encoding) return JS_ThrowTypeError(ctx, "__host_send: called while encoding a message");
        size_t len;
        vm->encoding = 1;
        int enc = iiiui_bin_encode(vm, x, &len);
        /* An encode that ended past the deadline sends nothing: the script was stopped. */
        if (enc == 0 && iiiui_deadline_passed(vm)) {
            iiiui_throw_interrupted(ctx);
            enc = -1;
        }
        if (enc == 0) rc = send_to_host(vm, vm->bin, len, IIIUI_BIN_V1);
        vm->encoding = 0;
        /* A big message keeps no big buffer behind it, sent or not. */
        if (vm->bin_cap > ((size_t)1 << 20)) {
            free(vm->bin);
            vm->bin = NULL;
            vm->bin_cap = 0;
        }
        if (enc < 0) return JS_EXCEPTION;
    } else if (JS_IsString(x)) {
        size_t len;
        const char *s = JS_ToCStringLen(ctx, &len, x);
        if (!s) return JS_EXCEPTION;
        if (iiiui_has_surrogates((const uint8_t *)s, len)) {
            /* The engine's buffer is its own: fix a copy. */
            uint8_t *copy = malloc(len);
            if (!copy) {
                JS_FreeCString(ctx, s);
                return JS_ThrowOutOfMemory(ctx);
            }
            memcpy(copy, s, len);
            iiiui_fix_surrogates(copy, len);
            rc = send_to_host(vm, copy, len, IIIUI_TEXT);
            free(copy);
        } else {
            rc = send_to_host(vm, (const uint8_t *)s, len, IIIUI_TEXT);
        }
        JS_FreeCString(ctx, s);
    } else {
        size_t size = 0, offset = 0, length = 0;
        const uint8_t *data;
        JSValue buffer = JS_GetTypedArrayBuffer(ctx, x, &offset, &length, NULL);
        if (JS_IsException(buffer)) {
            /* Not a typed array: an ArrayBuffer itself? */
            JS_FreeValue(ctx, JS_GetException(ctx));
            data = JS_GetArrayBuffer(ctx, &size, x);
            if (!data && JS_HasException(ctx)) {
                JS_FreeValue(ctx, JS_GetException(ctx));
                return JS_ThrowTypeError(ctx, "__host_send: expected an array of entries, a string or bytes");
            }
            offset = 0;
            length = size;
        } else {
            data = JS_GetArrayBuffer(ctx, &size, buffer);
            JS_FreeValue(ctx, buffer);
            if (!data && JS_HasException(ctx)) return JS_EXCEPTION;
        }
        rc = send_to_host(vm, data ? data + offset : (const uint8_t *)"", length, IIIUI_BYTES);
    }
    if (rc != 0) return JS_ThrowInternalError(ctx, "__host_send: the host refused the message");
    return JS_UNDEFINED;
}

/* --- the VM --- */

/*
 * The context of a VM with flags: the intrinsics of the engine's own JS_NewContext, minus Eval with
 * IIIUI_NO_EVAL. The RegExp compiler stays (JS_AddIntrinsicRegExp adds it).
 */
static JSContext *new_context(JSRuntime *rt, uint32_t flags) {
    if (flags == 0) return JS_NewContext(rt);
    JSContext *ctx = JS_NewContextRaw(rt);
    if (!ctx) return NULL;
    int eval = !(flags & IIIUI_NO_EVAL);
    if (JS_AddIntrinsicBaseObjects(ctx) ||
        JS_AddIntrinsicDate(ctx) ||
        (eval && JS_AddIntrinsicEval(ctx)) ||
        JS_AddIntrinsicStringNormalize(ctx) ||
        JS_AddIntrinsicRegExp(ctx) ||
        JS_AddIntrinsicJSON(ctx) ||
        JS_AddIntrinsicProxy(ctx) ||
        JS_AddIntrinsicMapSet(ctx) ||
        JS_AddIntrinsicTypedArrays(ctx) ||
        JS_AddIntrinsicPromise(ctx) ||
        JS_AddIntrinsicWeakRef(ctx)) {
        JS_FreeContext(ctx);
        return NULL;
    }
    return ctx;
}

/* The string table's key: random per VM, so a script can't precompute colliding strings. */
static void random_key(iiiui_vm *vm) {
#if defined(__APPLE__) || defined(__ANDROID__) || defined(__FreeBSD__) || defined(__OpenBSD__) || \
    (defined(__GLIBC__) && (__GLIBC__ > 2 || (__GLIBC__ == 2 && __GLIBC_MINOR__ >= 36)))
    arc4random_buf(vm->hash_key, sizeof(vm->hash_key));
#else
    size_t got = 0;
    FILE *f = fopen("/dev/urandom", "rb");
    if (f) {
        got = fread(vm->hash_key, 1, sizeof(vm->hash_key), f);
        fclose(f);
    }
    if (got != sizeof(vm->hash_key)) {
        /* No entropy source: the clock and an address, mixed (still unknown to the script). */
        uint64_t x = (uint64_t)iiiui_now_ns() ^ (uint64_t)(uintptr_t)vm;
        for (int i = 0; i < 2; i++) {
            x += 0x9E3779B97F4A7C15ull;
            uint64_t z = x;
            z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9ull;
            z = (z ^ (z >> 27)) * 0x94D049BB133111EBull;
            vm->hash_key[i] ^= z ^ (z >> 31);
        }
    }
#endif
}

/* The class of Object(v): a boxed primitive. */
static JSClassID boxed_class(JSContext *ctx, JSValueConst object_fn, JSValue v) {
    JSValue box = JS_Call(ctx, object_fn, JS_UNDEFINED, 1, (JSValueConst *)&v);
    JS_FreeValue(ctx, v);
    JSClassID id = JS_IsException(box) ? 0 : JS_GetClassID(box);
    JS_FreeValue(ctx, box);
    return id;
}

/* The built-ins the C side uses later, taken before any script can replace them. */
static int take_builtins(iiiui_vm *vm) {
    JSContext *ctx = vm->ctx;
    JSValue object_fn = JS_GetPropertyStr(ctx, vm->global, "Object");
    if (!JS_IsFunction(ctx, object_fn)) {
        JS_FreeValue(ctx, object_fn);
        return -1;
    }
    vm->class_number = boxed_class(ctx, object_fn, JS_NewFloat64(ctx, 0.5));
    vm->class_string = boxed_class(ctx, object_fn, JS_NewString(ctx, "s"));
    vm->class_boolean = boxed_class(ctx, object_fn, JS_NewBool(ctx, 1));
    vm->class_bigint = boxed_class(ctx, object_fn, JS_NewBigInt64(ctx, 1));
    JS_FreeValue(ctx, object_fn);
    vm->string_fn = JS_GetPropertyStr(ctx, vm->global, "String");
    JSValue boolean_fn = JS_GetPropertyStr(ctx, vm->global, "Boolean");
    JSValue proto = JS_GetPropertyStr(ctx, boolean_fn, "prototype");
    vm->boolean_value_of = JS_GetPropertyStr(ctx, proto, "valueOf");
    JS_FreeValue(ctx, proto);
    JS_FreeValue(ctx, boolean_fn);
    if (!vm->class_number || !vm->class_string || !vm->class_boolean || !vm->class_bigint ||
        !JS_IsFunction(ctx, vm->string_fn) || !JS_IsFunction(ctx, vm->boolean_value_of))
        return -1;
    return 0;
}

iiiui_vm *iiiui_vm_new(const iiiui_config *config) {
    /* Below this the engine can fail while it builds the context, and some of its failure paths there are unsafe. */
    if (config && config->memory_limit && config->memory_limit < IIIUI_MIN_MEMORY_LIMIT) return NULL;
    if (config && config->max_message_bytes > UINT32_MAX) return NULL;
    iiiui_vm *vm = calloc(1, sizeof(*vm));
    if (!vm) return NULL;
    vm->created = iiiui_now_ns();
    vm->next_timer_id = 1;
    vm->max_message_bytes = IIIUI_MAX_MESSAGE_BYTES;
    vm->string_fn = JS_UNDEFINED;
    vm->boolean_value_of = JS_UNDEFINED;
    random_key(vm);
    vm->rt = JS_NewRuntime();
    if (!vm->rt) goto fail;
    if (config) {
        if (config->max_stack_size) JS_SetMaxStackSize(vm->rt, config->max_stack_size);
        vm->host = config->host;
        vm->host_opaque = config->host_opaque;
        vm->log = config->log;
        vm->flags = config->flags;
        if (config->max_message_bytes) vm->max_message_bytes = config->max_message_bytes;
    }
    JS_SetInterruptHandler(vm->rt, interrupt_handler, vm);
    vm->ctx = new_context(vm->rt, vm->flags);
    if (!vm->ctx) goto fail;
    JS_SetContextOpaque(vm->ctx, vm);
    vm->global = JS_GetGlobalObject(vm->ctx);
    vm->receive_atom = JS_NewAtom(vm->ctx, "__vm_receive");
    if (take_builtins(vm) < 0) goto fail;
    JSValue send = JS_NewCFunction(vm->ctx, js_host_send, "__host_send", 1);
    if (JS_IsException(send) || JS_SetPropertyStr(vm->ctx, vm->global, "__host_send", send) < 0) goto fail;
    if ((vm->flags & IIIUI_HOST_GLOBALS) && iiiui_host_globals_install(vm) < 0) goto fail;
    /* The heap limit applies from here: the context and the globals are built whatever it is. */
    if (config && config->memory_limit) JS_SetMemoryLimit(vm->rt, config->memory_limit);
    return vm;
fail:
    if (vm->ctx) JS_FreeValue(vm->ctx, JS_GetException(vm->ctx));
    iiiui_vm_free(vm);
    return NULL;
}

void iiiui_vm_free(iiiui_vm *vm) {
    if (!vm) return;
    wd_forget(vm);
    if (vm->ctx) {
        iiiui_timers_free(vm);
        JS_FreeValue(vm->ctx, vm->string_fn);
        JS_FreeValue(vm->ctx, vm->boolean_value_of);
        if (vm->receive_atom) JS_FreeAtom(vm->ctx, vm->receive_atom);
        JS_FreeValue(vm->ctx, vm->global);
        JS_FreeContext(vm->ctx);
    }
    if (vm->rt) JS_FreeRuntime(vm->rt);
    free(vm->bin);
    free(vm->out);
    free(vm);
}

/* JS_Eval wants src[len] == 0; copy when the caller's buffer is not terminated there. */
static JSValue eval_flags(iiiui_vm *vm, const char *src, size_t len, const char *filename, int flags) {
    const char *name = filename ? filename : "<script>";
    char *copy = malloc(len + 1);
    if (!copy) return JS_ThrowOutOfMemory(vm->ctx);
    memcpy(copy, src, len);
    copy[len] = 0;
    JSValue v = JS_Eval(vm->ctx, copy, len, name, flags);
    free(copy);
    return v;
}

static iiiui_status no_eval(iiiui_vm *vm) {
    out_set_str(vm, "TypeError: this VM has no eval; compile in a VM without IIIUI_NO_EVAL");
    return IIIUI_INVALID;
}

iiiui_status iiiui_vm_eval(iiiui_vm *vm, const char *src, size_t len, const char *filename) {
    if (!vm || (!src && len)) return IIIUI_INVALID;
    begin(vm);
    vm->timer_nesting = 0;
    if (vm->flags & IIIUI_NO_EVAL) return no_eval(vm);
    return finish(vm, eval_flags(vm, src ? src : "", len, filename, JS_EVAL_TYPE_GLOBAL));
}

iiiui_status iiiui_vm_compile(iiiui_vm *vm, const char *src, size_t len, const char *filename) {
    if (!vm || (!src && len)) return IIIUI_INVALID;
    begin(vm);
    if (vm->flags & IIIUI_NO_EVAL) return no_eval(vm);
    JSValue fn = eval_flags(vm, src ? src : "", len, filename, JS_EVAL_TYPE_GLOBAL | JS_EVAL_FLAG_COMPILE_ONLY);
    if (JS_IsException(fn)) return take_exception(vm);
    size_t size = 0;
    uint8_t *code = JS_WriteObject(vm->ctx, &size, fn, JS_WRITE_OBJ_BYTECODE);
    JS_FreeValue(vm->ctx, fn);
    if (!code) return take_exception(vm);
    int rc = out_set(vm, code, size);
    js_free(vm->ctx, code);
    return rc == 0 ? IIIUI_OK : IIIUI_OUT_OF_MEMORY;
}

iiiui_status iiiui_vm_run_bytecode(iiiui_vm *vm, const uint8_t *code, size_t len) {
    if (!vm || !code || !len) return IIIUI_INVALID;
    begin(vm);
    vm->timer_nesting = 0;
    JSValue fn = JS_ReadObject(vm->ctx, code, len, JS_READ_OBJ_BYTECODE);
    if (JS_IsException(fn)) {
        /* Out of memory is that (good bytecode the heap can't hold), not bytecode the engine refused. */
        iiiui_status st = take_exception(vm);
        return st == IIIUI_OUT_OF_MEMORY || st == IIIUI_INTERRUPTED ? st : IIIUI_INVALID;
    }
    if (JS_VALUE_GET_TAG(fn) != JS_TAG_FUNCTION_BYTECODE) {
        JS_FreeValue(vm->ctx, fn);
        out_set_str(vm, "TypeError: not a compiled script");
        return IIIUI_INVALID;
    }
    return finish(vm, JS_EvalFunction(vm->ctx, fn));
}

iiiui_status iiiui_vm_run_jobs(iiiui_vm *vm, int *executed) {
    if (executed) *executed = 0;
    if (!vm) return IIIUI_INVALID;
    begin(vm);
    for (;;) {
        /* A job the watchdog stopped ends well for the engine (its promise takes the error as a rejection): the
         * flag says so, also when it was the last job pending. */
        if (vm->interrupted) return interrupted(vm);
        if (!JS_IsJobPending(vm->rt)) return IIIUI_OK;
        if (iiiui_deadline_passed(vm)) return interrupted(vm);
        JSContext *job_ctx;
        int r = JS_ExecutePendingJob(vm->rt, &job_ctx);
        if (r == 0) return vm->interrupted ? interrupted(vm) : IIIUI_OK;
        if (r < 0) return take_exception(vm);
        if (executed) (*executed)++;
    }
}

int iiiui_vm_has_jobs(iiiui_vm *vm) { return vm && JS_IsJobPending(vm->rt) ? 1 : 0; }

iiiui_status iiiui_vm_run_timers(iiiui_vm *vm, int *executed) {
    if (executed) *executed = 0;
    if (!vm) return IIIUI_INVALID;
    begin(vm);
    int64_t now = iiiui_now_ns();
    uint64_t seq_limit = vm->next_timer_seq; /* timers added from here on wait for the next call */
    for (;;) {
        /* The first due timer that existed when the call started (the array is sorted by due, then seq). */
        int k = -1;
        for (int i = 0; i < vm->timer_count && vm->timers[i].due <= now; i++)
            if (vm->timers[i].seq < seq_limit) {
                k = i;
                break;
            }
        if (k < 0) return IIIUI_OK;
        if (iiiui_deadline_passed(vm)) return interrupted(vm);
        iiiui_timer t = vm->timers[k];
        memmove(vm->timers + k, vm->timers + k + 1, sizeof(iiiui_timer) * (size_t)(vm->timer_count - k - 1));
        vm->timer_count--;
        vm->running_timer = t.period ? t.id : 0;
        vm->running_cleared = 0;
        vm->timer_nesting = t.nesting;
        JSValue r = JS_Call(vm->ctx, t.func, JS_UNDEFINED, t.argc, (JSValueConst *)t.argv);
        vm->running_timer = 0;
        if (executed) (*executed)++;
        /* Stopped inside a promise the timer made, the call came back normally: interrupted all the same. */
        iiiui_status st = JS_IsException(r) ? take_exception(vm) : vm->interrupted ? interrupted(vm) : IIIUI_OK;
        JS_FreeValue(vm->ctx, r);
        if (t.period && !vm->running_cleared) {
            int64_t after = iiiui_now_ns();
            t.due = t.due + t.period > after ? t.due + t.period : after + t.period;
            t.seq = vm->next_timer_seq++;
            if (iiiui_timer_insert(vm, &t) < 0) {
                /* No memory for the array: the interval stops, and the call says why. */
                JS_FreeValue(vm->ctx, JS_GetException(vm->ctx));
                iiiui_timer_release(vm, &t);
                out_set_str(vm, "InternalError: out of memory");
                return IIIUI_OUT_OF_MEMORY;
            }
        } else {
            iiiui_timer_release(vm, &t);
        }
        if (st != IIIUI_OK) return st;
    }
}

int64_t iiiui_vm_next_timer(iiiui_vm *vm) {
    if (!vm || vm->timer_count == 0) return -1;
    int64_t d = vm->timers[0].due - iiiui_now_ns();
    return d > 0 ? d : 0;
}

iiiui_status iiiui_vm_deliver(iiiui_vm *vm, const uint8_t *data, size_t len, iiiui_kind kind) {
    if (!vm || (!data && len) || (kind != IIIUI_TEXT && kind != IIIUI_BYTES)) return IIIUI_INVALID;
    begin(vm);
    vm->timer_nesting = 0;
    JSContext *ctx = vm->ctx;
    JSValue fn = JS_GetProperty(ctx, vm->global, vm->receive_atom);
    if (JS_IsException(fn)) return take_exception(vm);
    if (!JS_IsFunction(ctx, fn)) {
        JS_FreeValue(ctx, fn);
        out_set_str(vm, "TypeError: __vm_receive is not a function");
        return IIIUI_INVALID;
    }
    JSValue arg = kind == IIIUI_TEXT ? JS_NewStringLen(ctx, data ? (const char *)data : "", len)
                                     : JS_NewArrayBufferCopy(ctx, data, len);
    if (JS_IsException(arg)) {
        JS_FreeValue(ctx, fn);
        return take_exception(vm);
    }
    JSValue r = JS_Call(ctx, fn, JS_UNDEFINED, 1, (JSValueConst *)&arg);
    JS_FreeValue(ctx, arg);
    JS_FreeValue(ctx, fn);
    return finish(vm, r);
}

void iiiui_vm_gc(iiiui_vm *vm) {
    if (vm) JS_RunGC(vm->rt);
}

void iiiui_vm_memory(iiiui_vm *vm, iiiui_memory *out) {
    if (!out) return;
    memset(out, 0, sizeof(*out));
    if (!vm) return;
    JSMemoryUsage u;
    JS_ComputeMemoryUsage(vm->rt, &u);
    out->malloc_size = u.malloc_size;
    out->malloc_limit = u.malloc_limit;
    out->memory_used_size = u.memory_used_size;
    out->malloc_count = u.malloc_count;
    out->atom_count = u.atom_count;
    out->str_count = u.str_count;
    out->obj_count = u.obj_count;
    out->js_func_count = u.js_func_count;
    out->js_func_code_size = u.js_func_code_size;
}
