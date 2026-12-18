/*
 * iiiui: what iiiui.c, iiiui_host.c (the host globals) and iiiui_bin.c (bin-v1) share. Not part of the ABI.
 */
#ifndef IIIUI_INTERNAL_H
#define IIIUI_INTERNAL_H

#include <stdatomic.h>

#include "iiiui.h"
#include "quickjs.h"

/* One setTimeout/setInterval. */
typedef struct iiiui_timer {
    int64_t due;      /* CLOCK_MONOTONIC ns */
    int64_t period;   /* ns; 0 for a timeout */
    uint64_t seq;     /* creation order, for timers due at the same time */
    int32_t id;
    int nesting;      /* HTML's timer nesting level: 1 + that of the timer whose callback (or its jobs) set it */
    int argc;
    JSValue func;
    JSValue *argv;    /* js_malloc'd; NULL when argc is 0 */
} iiiui_timer;

struct iiiui_vm {
    JSRuntime *rt;
    JSContext *ctx;
    JSValue global;            /* the global object, held for the VM's life */
    JSAtom receive_atom;       /* "__vm_receive" */
    iiiui_host_fn host;
    iiiui_log_fn log;
    void *host_opaque;
    uint32_t flags;
    size_t max_message_bytes;
    _Atomic int64_t deadline;  /* CLOCK_MONOTONIC ns; 0 = none */
    /* the watchdog's (iiiui.c), under its mutex */
    struct iiiui_vm *wd_next;
    int wd_linked;
    int interrupted;           /* set when the deadline stopped the current call */
    int64_t created;           /* CLOCK_MONOTONIC ns of iiiui_vm_new, performance.now()'s origin */
    uint8_t *out;              /* the result (always NUL-terminated for convenience) */
    size_t out_len, out_cap;
    /* timers, sorted by (due, seq) */
    iiiui_timer *timers;
    int timer_count, timer_cap;
    int32_t next_timer_id;
    uint64_t next_timer_seq;
    int32_t running_timer;     /* the id of the interval being run, or 0 */
    int timer_nesting;         /* the nesting level of the last timer run, until a message or a script runs */
    int running_cleared;       /* clearInterval(running_timer) was called during its run */
    /* bin-v1: the output buffer, kept between messages */
    uint8_t *bin;
    size_t bin_cap;
    int encoding;              /* __host_send is running (it is not reentrant) */
    uint64_t hash_key[2];      /* the string table's SipHash key, random per VM (no crafted collisions) */
    /* Built-ins taken when the VM is made, before any script can replace them. */
    JSClassID class_number, class_string, class_boolean, class_bigint; /* the boxed primitives */
    JSValue string_fn;         /* String, for String(symbol) in console.* */
    JSValue boolean_value_of;  /* Boolean.prototype.valueOf: a boxed boolean's value without user code */
};

int64_t iiiui_now_ns(void);

/* 1 when the deadline has passed (and marks the call as interrupted). */
int iiiui_deadline_passed(iiiui_vm *vm);

/* Throws the engine's own "interrupted" error, which the script can't catch (as the interrupt handler does). */
void iiiui_throw_interrupted(JSContext *ctx);

/*
 * After a conversion that runs script code (String(x), JSON.stringify, a getter) failed in C: 1 when the exception must
 * leave the C function that tried (the watchdog's interrupt, left pending so it stays uncatchable, or out of memory,
 * thrown again); 0 when it was an ordinary exception, now dropped, and the caller may write a placeholder.
 */
int iiiui_conversion_fatal(iiiui_vm *vm);

/* A lone surrogate as QuickJS writes it (ED A0..BF xx) is not UTF-8: makes each U+FFFD (EF BF BD), in place. */
void iiiui_fix_surrogates(uint8_t *s, size_t len);

/* 1 when s holds a lone surrogate's 3-byte form. */
int iiiui_has_surrogates(const uint8_t *s, size_t len);

/* iiiui_host.c: installs the host globals on the global object; -1 with an exception pending. */
int iiiui_host_globals_install(iiiui_vm *vm);
/* iiiui_host.c: frees every timer (before the context goes). */
void iiiui_timers_free(iiiui_vm *vm);
/* iiiui_host.c: puts t in the sorted array (taking its references); -1 with an exception pending, t untouched. */
int iiiui_timer_insert(iiiui_vm *vm, const iiiui_timer *t);
/* iiiui_host.c: frees the references a timer holds. */
void iiiui_timer_release(iiiui_vm *vm, iiiui_timer *t);

/*
 * iiiui_bin.c: encodes v as one bin-v1 message into vm->bin; *len gets its size. -1 with an exception pending
 * (RangeError past the depth or size limit, TypeError for a BigInt, or whatever a getter or toJSON threw).
 */
int iiiui_bin_encode(iiiui_vm *vm, JSValueConst v, size_t *len);

#endif /* IIIUI_INTERNAL_H */
