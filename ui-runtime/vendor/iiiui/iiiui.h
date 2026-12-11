/*
 * iiiui: the C ABI of a worker UI script VM (projects/worker-native-ui/design.md §3.1, ABI 1).
 *
 * One iiiui_vm is one QuickJS runtime with one context: its own heap, memory limit, stack limit and CPU
 * deadline. A VM is single-threaded: every call except iiiui_vm_set_deadline() must come from the thread
 * that uses it (not necessarily the one that created it). Several VMs may run on several threads.
 *
 * The script and the host talk through one channel each way:
 *   script -> host   the global function __host_send(x), which calls the iiiui_host_fn of the config
 *                    synchronously and returns undefined:
 *                      x an array    the C side encodes it as one bin-v1 message (design §5.8): IIIUI_BIN_V1;
 *                                    the way a worker's script talks to the app (an array of entries);
 *                      x a string    its UTF-8 bytes (a lone surrogate as U+FFFD): IIIUI_TEXT;
 *                      x bytes       an ArrayBuffer or a typed array, as they are: IIIUI_BYTES.
 *   host -> script   iiiui_vm_deliver() calls the script's global function __vm_receive(x), x a string
 *                    (IIIUI_TEXT) or an ArrayBuffer (IIIUI_BYTES).
 *
 * What the global object holds: the engine's ECMAScript built-ins (no std/os modules, no I/O, no Intl, URL,
 * TextEncoder, atob/btoa), __host_send, and with IIIUI_HOST_GLOBALS the host globals (console, timers,
 * queueMicrotask, performance.now). With IIIUI_NO_EVAL, eval() and the Function constructors throw: a worker's
 * bundle is compiled in a throwaway VM without the flag and only its bytecode runs in the app's VM.
 *
 * Platform-neutral (plain C11): the Android app reaches it through JNI, the Apple app can call it from
 * Swift directly. Compiled against Bellard's QuickJS 2026-06-04 (D15).
 */
#ifndef IIIUI_H
#define IIIUI_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define IIIUI_ABI 1

/* bin-v1 (design §5.8): the version byte that starts a message, the nesting limit and the default size limit
 * (the catalog's limits.maxMessageBytes). The outermost array is depth 1; an array or object at depth 65 is
 * refused.
 *
 * The encoder's working memory is outside memory_limit, and bounded: the output buffer (at most max_message_bytes),
 * a string table of at most IIIUI_BIN_V1_MAX_INTERNED strings (16 bytes a slot, at most twice as many slots: 2 MiB)
 * and a cache of as many object keys (8 bytes a slot: 1 MiB). Past IIIUI_BIN_V1_MAX_INTERNED distinct strings in one
 * message the encoder writes each further string as a new one (0x05), which the format allows (a reader enters it in
 * its table all the same); only references are saved. The table's hash is keyed per VM with a random key, so a
 * script can't craft strings that collide, and the encoder checks the deadline every 4096 values (holes count, and
 * an object's members as they are gathered) and before the host gets the message. */
#define IIIUI_BIN_V1_MAGIC 0xB1
#define IIIUI_BIN_V1_MAX_DEPTH 64
#define IIIUI_BIN_V1_MAX_INTERNED 65536
#define IIIUI_MAX_MESSAGE_BYTES ((size_t)8 << 20)

/* The smallest memory_limit iiiui_vm_new accepts (a VM's context alone takes about 150 KiB). */
#define IIIUI_MIN_MEMORY_LIMIT ((size_t)1 << 20)

typedef struct iiiui_vm iiiui_vm;

typedef enum iiiui_status {
    IIIUI_OK = 0,
    IIIUI_EXCEPTION = 1,     /* the script threw; iiiui_vm_result() holds "Name: message\nstack" */
    IIIUI_INTERRUPTED = 2,   /* the deadline passed and the engine stopped the script; the VM stays usable */
    IIIUI_OUT_OF_MEMORY = 3, /* the memory limit was hit (a best guess: a thrown null reads as this too); the VM
                                stays usable, but the script's state may be partial */
    IIIUI_INVALID = 4,       /* a bad argument, bytecode the engine refused, no __vm_receive, or eval/compile
                                on a VM made with IIIUI_NO_EVAL */
} iiiui_status;

typedef enum iiiui_kind {
    IIIUI_TEXT = 0,   /* UTF-8 */
    IIIUI_BYTES = 1,  /* raw bytes */
    IIIUI_BIN_V1 = 2, /* iiiui_host_fn only: one bin-v1 message, encoded by the C side from an array */
} iiiui_kind;

typedef enum iiiui_flags {
    IIIUI_NO_EVAL = 1u << 0,      /* a context without the Eval intrinsic: eval() and new Function() throw */
    IIIUI_HOST_GLOBALS = 1u << 1, /* console, setTimeout/clearTimeout/setInterval/clearInterval, queueMicrotask,
                                     performance.now */
} iiiui_flags;

typedef enum iiiui_log_level {
    IIIUI_LOG_DEBUG = 0, /* console.debug */
    IIIUI_LOG_INFO = 1,  /* console.log, console.info */
    IIIUI_LOG_WARN = 2,  /* console.warn */
    IIIUI_LOG_ERROR = 3, /* console.error */
} iiiui_log_level;

/*
 * The host side of __host_send(x). Called on the VM's thread while the script runs; data is valid only during
 * the call, and the function must not call back into the same VM. Return 0, or non-zero to refuse the message
 * (__host_send throws InternalError "__host_send: the host refused the message").
 */
typedef int (*iiiui_host_fn)(void *opaque, const uint8_t *data, size_t len, iiiui_kind kind);

/*
 * console.*: the arguments formatted and joined by spaces, in UTF-8 (a string as it is; an Error as
 * "Name: message" and its stack; another object or an array as JSON.stringify writes it, or String(x) when that
 * throws; anything else as String(x), a symbol as "Symbol(description)"; an argument whose conversion throws as
 * "<unprintable>"), at most 16 KiB (longer lines end in "…"). The watchdog's interrupt or out of memory while
 * converting leaves console.* as it leaves any call, and past the deadline nothing is logged. Called on the VM's
 * thread; utf8 is valid only during the call. opaque is the config's host_opaque.
 */
typedef void (*iiiui_log_fn)(void *opaque, iiiui_log_level level, const uint8_t *utf8, size_t len);

typedef struct iiiui_config {
    size_t memory_limit;      /* bytes of engine heap; 0 = unlimited; below IIIUI_MIN_MEMORY_LIMIT, iiiui_vm_new
                                 refuses (NULL). It applies once the context is built. */
    size_t max_stack_size;    /* bytes of native stack the engine may use; 0 = the engine default (1 MiB) */
    iiiui_host_fn host;       /* NULL: __host_send checks and encodes its argument and drops it */
    void *host_opaque;        /* passed to host and log */
    uint32_t flags;           /* iiiui_flags; 0 = the phase 0 VM (the engine's full context, no host globals) */
    iiiui_log_fn log;         /* NULL: console.* does nothing */
    size_t max_message_bytes; /* the largest bin-v1 message __host_send sends; 0 = IIIUI_MAX_MESSAGE_BYTES; at most
                                 UINT32_MAX */
} iiiui_config;

/* A subset of the engine's JSMemoryUsage. */
typedef struct iiiui_memory {
    int64_t malloc_size;       /* bytes allocated by the engine, allocator overhead included; the memory limit
                                  applies to it */
    int64_t malloc_limit;
    int64_t memory_used_size;  /* bytes the engine accounts as live */
    int64_t malloc_count;
    int64_t atom_count;
    int64_t str_count;
    int64_t obj_count;
    int64_t js_func_count;
    int64_t js_func_code_size;
} iiiui_memory;

/* The engine compiled in, "quickjs 2026-06-04". Bytecode is tied to it and to the ABI. */
const char *iiiui_engine(void);

/* IIIUI_ABI of the library. */
int iiiui_abi(void);

/*
 * NULL when the engine could not allocate the runtime or the context, or when config->memory_limit is below
 * IIIUI_MIN_MEMORY_LIMIT. config may be NULL (all defaults).
 */
iiiui_vm *iiiui_vm_new(const iiiui_config *config);
void iiiui_vm_free(iiiui_vm *vm);

/*
 * The CPU watchdog: from now on, a script still running ns_from_now nanoseconds after this call is interrupted
 * (the call that runs it returns IIIUI_INTERRUPTED; the engine's "interrupted" error can't be caught by the
 * script, and a call it stopped is interrupted even when a promise turned the error into a rejection and the call
 * came back normally). The deadline stays until it is set again; 0 clears it. The only call that is safe from any thread:
 * iiiui_vm_set_deadline(vm, 1) stops a running script. iiiui_vm_run_jobs() and iiiui_vm_run_timers() also check
 * it between one job or timer and the next. A thread of the library's (one for all VMs, started by the first
 * deadline) wakes at the deadline, so a script stops within one engine step of it, however long its steps; it asks
 * the engine again every 1 ms while the deadline has passed, so clear the deadline after the call. A deadline past
 * INT64_MAX ns of the clock is that. Returns 0, or -1 when that thread can't start (a thread limit): the deadline
 * still holds, but a script then stops at the engine's own polls, within 10 000 steps of it.
 */
int iiiui_vm_set_deadline(iiiui_vm *vm, uint64_t ns_from_now);

/*
 * Evaluates a classic script (not a module). The result is the completion value as a string (empty when it is
 * undefined), or the error. src need not be NUL-terminated. IIIUI_INVALID on a VM made with IIIUI_NO_EVAL.
 */
iiiui_status iiiui_vm_eval(iiiui_vm *vm, const char *src, size_t len, const char *filename);

/*
 * Compiles a classic script without running it; the result is the engine's bytecode for it. IIIUI_INVALID on a
 * VM made with IIIUI_NO_EVAL: compile in a throwaway VM without the flag.
 */
iiiui_status iiiui_vm_compile(iiiui_vm *vm, const char *src, size_t len, const char *filename);

/*
 * Runs bytecode from iiiui_vm_compile() of the same engine build (any VM of it, with or without IIIUI_NO_EVAL).
 * The engine does not verify bytecode: pass only bytecode this process compiled (or cached keyed by content hash,
 * iiiui_engine() and iiiui_abi()), never bytes from outside. IIIUI_INVALID when the engine refuses it, and
 * IIIUI_OUT_OF_MEMORY when it is good but the heap can't hold it. The result is as for iiiui_vm_eval().
 */
iiiui_status iiiui_vm_run_bytecode(iiiui_vm *vm, const uint8_t *code, size_t len);

/*
 * Calls the script's __vm_receive(x) with a string (IIIUI_TEXT, data in UTF-8) or a fresh ArrayBuffer copy
 * (IIIUI_BYTES). The result is its return value as a string (empty when it returns undefined, which costs
 * nothing), so a script can answer synchronously. Promise jobs the call queues are not run: call
 * iiiui_vm_run_jobs(). IIIUI_INVALID when __vm_receive is not a function.
 */
iiiui_status iiiui_vm_deliver(iiiui_vm *vm, const uint8_t *data, size_t len, iiiui_kind kind);

/*
 * Runs pending promise jobs (microtasks) until there are none, one fails or the deadline passes. *executed
 * (optional) counts the jobs run. A job the watchdog stopped is IIIUI_INTERRUPTED even though its promise took
 * the error as a rejection (a .then, the code after an await), also when it was the last one pending.
 */
iiiui_status iiiui_vm_run_jobs(iiiui_vm *vm, int *executed);

/* 1 when promise jobs are pending, else 0. */
int iiiui_vm_has_jobs(iiiui_vm *vm);

/*
 * IIIUI_HOST_GLOBALS: runs the timers that are due (CLOCK_MONOTONIC) when the call starts, in order of due time
 * (then of creation), one JS call each; a timer they add runs on a later call even when it is already due. It stops
 * at the first that throws (IIIUI_EXCEPTION; the rest stay due) or when the deadline passes between two. An
 * interval is due again its period after it was due (or after now, when that is already past). *executed
 * (optional) counts the timers run. Promise jobs they queue are not run: call iiiui_vm_run_jobs().
 */
iiiui_status iiiui_vm_run_timers(iiiui_vm *vm, int *executed);

/* Nanoseconds until the next timer is due; 0 when one is due now; -1 when there is none. */
int64_t iiiui_vm_next_timer(iiiui_vm *vm);

/*
 * The result of the last eval, compile, run_bytecode, deliver, run_jobs or run_timers: a string, bytecode or an
 * error message. Owned by the VM, valid until the next call on it. Never NULL; *len (optional) gets its length.
 */
const uint8_t *iiiui_vm_result(const iiiui_vm *vm, size_t *len);

/* Runs the cycle collector (QuickJS frees most garbage by reference counting as it goes). */
void iiiui_vm_gc(iiiui_vm *vm);

void iiiui_vm_memory(iiiui_vm *vm, iiiui_memory *out);

#ifdef __cplusplus
}
#endif

#endif /* IIIUI_H */
