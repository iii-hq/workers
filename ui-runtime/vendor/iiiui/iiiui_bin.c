/*
 * iiiui: bin-v1, the binary form of a VM -> host message (projects/worker-native-ui/design.md §5.8, D16).
 *
 * __host_send(entries) hands the array to iiiui_bin_encode(), which walks the JSValues and writes:
 *
 *   message := 0xB1 value
 *   value   := 0x80..0xFF            integer 0..127 (byte - 0x80)
 *            | 0x00                  null (and undefined, a function or a symbol inside an array)
 *            | 0x01 | 0x02           false | true
 *            | 0x03 varint           any other safe integer (|n| <= 2^53 - 1), zigzag of 64 bits, LEB128
 *            | 0x04 f64              any other number, IEEE-754 little-endian (-0 included; NaN and ±Infinity are
 *                                    null, as in JSON)
 *            | 0x05 varint bytes     a new string: its UTF-8 length and bytes; a non-empty one takes the next index
 *                                    of the message's string table ("" is always 0x05 0x00 and takes none)
 *            | 0x06 varint           a string seen before in this message: its index
 *            | 0x07 varint value*    an array: its length, then each element
 *            | 0x08 varint (key value)*  an object: its pair count, then each key (0x05/0x06) and value, in
 *                                    Object.keys order; keys and string values share the table
 *
 * As JSON.stringify: an object's members whose value is undefined, a function or a symbol are left out; a
 * non-array object's toJSON() is called (with "" for the key) and its result written instead; a boxed number,
 * string or boolean is its primitive. A BigInt throws TypeError. Lone surrogates become U+FFFD, so the strings are
 * always valid UTF-8. Past IIIUI_BIN_V1_MAX_DEPTH or vm->max_message_bytes it throws RangeError, and nothing is sent.
 *
 * The output buffer is the VM's (vm->bin, kept between messages, never larger than max_message_bytes); the string
 * table and the key cache are per message, capped at IIIUI_BIN_V1_MAX_INTERNED entries (iiiui.h has the bound). They
 * are outside the VM's memory limit; the arrays that gather an object's members are inside it. The table hashes with
 * SipHash-1-3 under the VM's random key, so a script can't make its strings collide, and the encoder checks the
 * deadline every 4096 values (a hole counts as one, and an object's member as it is gathered): a long message is
 * interrupted like a long script, and __host_send checks it again before the host gets the message.
 */
#include <math.h>
#include <stdlib.h>
#include <string.h>

#include "iiiui_internal.h"

/* An object with at most this many keys is gathered on the C stack. */
#define SMALL_OBJECT 16

/* How many values between two looks at the deadline. */
#define DEADLINE_EVERY 4096

/* put_str's index for "" and for a string written without entering the table (it is full). */
#define INDEX_EMPTY UINT32_MAX
#define INDEX_NONE (UINT32_MAX - 1)

typedef struct str_slot {
    uint32_t hash;
    uint32_t index;
    uint32_t len; /* 0 = a free slot (only non-empty strings enter) */
    uint32_t off; /* where the bytes are in the output (max_message_bytes <= UINT32_MAX) */
} str_slot;

typedef struct atom_slot {
    JSAtom atom;    /* JS_ATOM_NULL (0) = a free slot */
    uint32_t index; /* INDEX_EMPTY: the empty string */
} atom_slot;

typedef struct enc {
    iiiui_vm *vm;
    JSContext *ctx;
    uint8_t *p;
    size_t n, cap, max;
    str_slot *strs;
    uint32_t smask, scount, interned; /* scount: the reader's table size so far; interned: the entries here */
    atom_slot *atoms;
    uint32_t amask, acount;
    uint32_t ticks;
    JSAtom length, to_json;
} enc;

/* --- output --- */

static int too_big(enc *e) {
    JS_ThrowRangeError(e->ctx, "__host_send: the message is over %zu bytes", e->max);
    return -1;
}

/* Makes room for exactly k more bytes, within the size limit. */
static int need(enc *e, size_t k) {
    if (k > e->max || e->n > e->max - k) return too_big(e);
    if (e->n + k <= e->cap) return 0;
    size_t cap = e->cap ? e->cap : 4096;
    while (cap < e->n + k) cap *= 2;
    if (cap > e->max) cap = e->max; /* n + k <= max, checked above */
    uint8_t *p = realloc(e->p, cap);
    if (!p) {
        JS_ThrowOutOfMemory(e->ctx);
        return -1;
    }
    e->p = p;
    e->cap = cap;
    return 0;
}

static size_t varint_size(uint64_t v) {
    size_t k = 1;
    while (v > 127) {
        v >>= 7;
        k++;
    }
    return k;
}

/* Writes without checking: the caller made room. */
static void put_varint(enc *e, uint64_t v) {
    while (v > 127) {
        e->p[e->n++] = (uint8_t)((v & 127) | 128);
        v >>= 7;
    }
    e->p[e->n++] = (uint8_t)v;
}

static int put_tag_varint(enc *e, uint8_t tag, uint64_t v) {
    if (need(e, 1 + varint_size(v))) return -1;
    e->p[e->n++] = tag;
    put_varint(e, v);
    return 0;
}

static int put_byte(enc *e, uint8_t b) {
    if (need(e, 1)) return -1;
    e->p[e->n++] = b;
    return 0;
}

static int put_int(enc *e, int64_t i) {
    if (i >= 0 && i <= 127) return put_byte(e, (uint8_t)(0x80 + i));
    return put_tag_varint(e, 0x03, ((uint64_t)i << 1) ^ (uint64_t)(i >> 63));
}

static int put_double(enc *e, double d) {
    if (!isfinite(d)) return put_byte(e, 0x00);
    if (d == trunc(d) && fabs(d) <= 9007199254740991.0 && !(d == 0 && signbit(d))) return put_int(e, (int64_t)d);
    if (need(e, 9)) return -1;
    uint64_t bits;
    memcpy(&bits, &d, 8);
    e->p[e->n++] = 0x04;
    for (int k = 0; k < 8; k++) e->p[e->n++] = (uint8_t)(bits >> (8 * k));
    return 0;
}

/* --- strings --- */

/* SipHash-1-3 (Aumasson and Bernstein), 64 bits, keyed per VM: the table's hash, which a script can't aim at. */
#define ROTL(x, b) (uint64_t)(((x) << (b)) | ((x) >> (64 - (b))))
#define SIPROUND                                                                                                      \
    do {                                                                                                              \
        v0 += v1, v1 = ROTL(v1, 13), v1 ^= v0, v0 = ROTL(v0, 32);                                                     \
        v2 += v3, v3 = ROTL(v3, 16), v3 ^= v2;                                                                        \
        v0 += v3, v3 = ROTL(v3, 21), v3 ^= v0;                                                                        \
        v2 += v1, v1 = ROTL(v1, 17), v1 ^= v2, v2 = ROTL(v2, 32);                                                     \
    } while (0)

static uint64_t siphash13(const uint64_t key[2], const uint8_t *in, size_t len) {
    uint64_t v0 = 0x736f6d6570736575ull ^ key[0], v1 = 0x646f72616e646f6dull ^ key[1];
    uint64_t v2 = 0x6c7967656e657261ull ^ key[0], v3 = 0x7465646279746573ull ^ key[1];
    const uint8_t *end = in + (len & ~(size_t)7);
    for (; in != end; in += 8) {
        uint64_t m = 0;
        for (int k = 0; k < 8; k++) m |= (uint64_t)in[k] << (8 * k);
        v3 ^= m;
        SIPROUND;
        v0 ^= m;
    }
    uint64_t b = (uint64_t)len << 56;
    for (size_t k = 0; k < (len & 7); k++) b |= (uint64_t)in[k] << (8 * k);
    v3 ^= b;
    SIPROUND;
    v0 ^= b;
    v2 ^= 0xff;
    SIPROUND;
    SIPROUND;
    SIPROUND;
    return v0 ^ v1 ^ v2 ^ v3;
}

int iiiui_has_surrogates(const uint8_t *s, size_t len) {
    const uint8_t *end = s + len;
    while ((s = memchr(s, 0xED, (size_t)(end - s))) != NULL) {
        if (end - s >= 3 && s[1] >= 0xA0) return 1;
        s++;
    }
    return 0;
}

void iiiui_fix_surrogates(uint8_t *s, size_t len) {
    uint8_t *end = s + len;
    while ((s = memchr(s, 0xED, (size_t)(end - s))) != NULL) {
        if (end - s >= 3 && s[1] >= 0xA0) {
            s[0] = 0xEF;
            s[1] = 0xBF;
            s[2] = 0xBD;
            s += 3;
        } else {
            s++;
        }
    }
}

static int strs_grow(enc *e) {
    uint32_t cap = e->smask ? (e->smask + 1) * 2 : 64;
    str_slot *t = calloc(cap, sizeof(str_slot));
    if (!t) {
        JS_ThrowOutOfMemory(e->ctx);
        return -1;
    }
    for (uint32_t i = 0; e->smask && i <= e->smask; i++) {
        if (!e->strs[i].len) continue;
        uint32_t h = e->strs[i].hash & (cap - 1);
        while (t[h].len) h = (h + 1) & (cap - 1);
        t[h] = e->strs[i];
    }
    free(e->strs);
    e->strs = t;
    e->smask = cap - 1;
    return 0;
}

/*
 * Writes the string s (len UTF-8 bytes, perhaps with lone surrogates): a reference when the table has it, else its
 * definition. *index gets its table index (INDEX_EMPTY for "", INDEX_NONE when the table is full and the string was
 * written without entering it). A string with a lone surrogate may enter twice (it is compared as QuickJS wrote it,
 * stored as fixed); the reader only sees two equal entries.
 */
static int put_str(enc *e, const char *s, size_t len, uint32_t *index) {
    if (len == 0) {
        *index = INDEX_EMPTY;
        if (need(e, 2)) return -1;
        e->p[e->n++] = 0x05;
        e->p[e->n++] = 0x00;
        return 0;
    }
    if (len > e->max) return too_big(e);
    if (e->interned < IIIUI_BIN_V1_MAX_INTERNED && (e->interned + 1) * 2 > e->smask + 1 && strs_grow(e)) return -1;
    uint64_t h64 = siphash13(e->vm->hash_key, (const uint8_t *)s, len);
    uint32_t h = (uint32_t)(h64 ^ (h64 >> 32));
    uint32_t slot = h & e->smask;
    for (; e->strs[slot].len; slot = (slot + 1) & e->smask) {
        str_slot *x = &e->strs[slot];
        if (x->hash == h && x->len == len && memcmp(e->p + x->off, s, len) == 0) {
            *index = x->index;
            return put_tag_varint(e, 0x06, x->index);
        }
    }
    if (need(e, 1 + varint_size(len) + len)) return -1;
    e->p[e->n++] = 0x05;
    put_varint(e, len);
    memcpy(e->p + e->n, s, len);
    iiiui_fix_surrogates(e->p + e->n, len);
    if (e->interned < IIIUI_BIN_V1_MAX_INTERNED) {
        e->strs[slot] = (str_slot){.hash = h, .index = e->scount, .len = (uint32_t)len, .off = (uint32_t)e->n};
        e->interned++;
        *index = e->scount;
    } else {
        *index = INDEX_NONE;
    }
    e->n += len;
    e->scount++;
    return 0;
}

static int put_string_value(enc *e, JSValueConst v) {
    size_t len;
    const char *s = JS_ToCStringLen(e->ctx, &len, v);
    if (!s) return -1;
    uint32_t index;
    int rc = put_str(e, s, len, &index);
    JS_FreeCString(e->ctx, s);
    return rc;
}

static int atoms_grow(enc *e) {
    uint32_t cap = e->amask ? (e->amask + 1) * 2 : 64;
    atom_slot *t = calloc(cap, sizeof(atom_slot));
    if (!t) {
        JS_ThrowOutOfMemory(e->ctx);
        return -1;
    }
    for (uint32_t i = 0; e->amask && i <= e->amask; i++) {
        if (!e->atoms[i].atom) continue;
        uint32_t h = (e->atoms[i].atom * 2654435761u) & (cap - 1);
        while (t[h].atom) h = (h + 1) & (cap - 1);
        t[h] = e->atoms[i];
    }
    free(e->atoms);
    e->atoms = t;
    e->amask = cap - 1;
    return 0;
}

/* An object key: the atom's string through the same table, with the atom remembered for the next object. */
static int put_key(enc *e, JSAtom atom) {
    if (e->acount < IIIUI_BIN_V1_MAX_INTERNED && (e->acount + 1) * 2 > e->amask + 1 && atoms_grow(e)) return -1;
    uint32_t slot = (atom * 2654435761u) & e->amask;
    for (; e->atoms[slot].atom; slot = (slot + 1) & e->amask) {
        if (e->atoms[slot].atom != atom) continue;
        uint32_t index = e->atoms[slot].index;
        if (index == INDEX_EMPTY) {
            if (need(e, 2)) return -1;
            e->p[e->n++] = 0x05;
            e->p[e->n++] = 0x00;
            return 0;
        }
        return put_tag_varint(e, 0x06, index);
    }
    JSValue str = JS_AtomToString(e->ctx, atom);
    if (JS_IsException(str)) return -1;
    size_t len;
    const char *s = JS_ToCStringLen(e->ctx, &len, str);
    JS_FreeValue(e->ctx, str);
    if (!s) return -1;
    uint32_t index;
    int rc = put_str(e, s, len, &index);
    JS_FreeCString(e->ctx, s);
    if (rc) return -1;
    /* Remembered only while both tables have room. */
    if (index != INDEX_NONE && e->acount < IIIUI_BIN_V1_MAX_INTERNED) {
        e->atoms[slot] = (atom_slot){.atom = JS_DupAtom(e->ctx, atom), .index = index};
        e->acount++;
    }
    return 0;
}

/* --- values --- */

/* What JSON.stringify leaves out of an object (and writes as null in an array). */
static int skipped(JSContext *ctx, JSValueConst v) {
    return JS_IsUndefined(v) || JS_IsSymbol(v) || (JS_IsObject(v) && JS_IsFunction(ctx, v));
}

/* toJSON, as JSON.stringify calls it on a non-array object: replaces *v (owned) with its result. */
static int apply_to_json(enc *e, JSValue *v) {
    if (!JS_IsObject(*v) || JS_IsFunction(e->ctx, *v)) return 0;
    int is_array = JS_IsArray(e->ctx, *v);
    if (is_array) return is_array < 0 ? -1 : 0;
    JSValue f = JS_GetProperty(e->ctx, *v, e->to_json);
    if (JS_IsException(f)) return -1;
    if (!JS_IsFunction(e->ctx, f)) {
        JS_FreeValue(e->ctx, f);
        return 0;
    }
    JSValue key = JS_NewStringLen(e->ctx, "", 0);
    JSValue r = JS_Call(e->ctx, f, *v, 1, (JSValueConst *)&key);
    JS_FreeValue(e->ctx, key);
    JS_FreeValue(e->ctx, f);
    if (JS_IsException(r)) return -1;
    JS_FreeValue(e->ctx, *v);
    *v = r;
    return 0;
}

static int put_value(enc *e, JSValueConst v, int depth);

/* Counts a visited value, and every DEADLINE_EVERY looks at the deadline: a long message is interrupted like a long
 * script. A hole or a member being gathered counts too: reading it is work, and it may write 1 byte or nothing. */
static int tick(enc *e) {
    if (++e->ticks % DEADLINE_EVERY == 0 && iiiui_deadline_passed(e->vm)) {
        iiiui_throw_interrupted(e->ctx);
        return -1;
    }
    return 0;
}

static int put_array(enc *e, JSValueConst v, int depth) {
    if (depth > IIIUI_BIN_V1_MAX_DEPTH) {
        JS_ThrowRangeError(e->ctx, "__host_send: the message nests deeper than %d", IIIUI_BIN_V1_MAX_DEPTH);
        return -1;
    }
    uint32_t len;
    JSValue l = JS_GetProperty(e->ctx, v, e->length);
    if (JS_IsException(l)) return -1;
    int rc = JS_ToUint32(e->ctx, &len, l);
    JS_FreeValue(e->ctx, l);
    if (rc || put_tag_varint(e, 0x07, len)) return -1;
    for (uint32_t i = 0; i < len; i++) {
        JSValue x = JS_GetPropertyUint32(e->ctx, v, i);
        if (JS_IsException(x)) return -1;
        rc = apply_to_json(e, &x);
        if (!rc) rc = skipped(e->ctx, x) ? (tick(e) ? -1 : put_byte(e, 0x00)) : put_value(e, x, depth + 1);
        JS_FreeValue(e->ctx, x);
        if (rc) return -1;
    }
    return 0;
}

static int put_object(enc *e, JSValueConst v, int depth) {
    if (depth > IIIUI_BIN_V1_MAX_DEPTH) {
        JS_ThrowRangeError(e->ctx, "__host_send: the message nests deeper than %d", IIIUI_BIN_V1_MAX_DEPTH);
        return -1;
    }
    JSContext *ctx = e->ctx;
    JSPropertyEnum *tab;
    uint32_t len;
    if (JS_GetOwnPropertyNames(ctx, &tab, &len, v, JS_GPN_STRING_MASK | JS_GPN_ENUM_ONLY)) return -1;
    /* Gather the members first: the count comes before them, and a left-out member doesn't count. */
    JSValue small_vals[SMALL_OBJECT];
    uint32_t small_keys[SMALL_OBJECT];
    JSValue *vals = small_vals;
    uint32_t *keys = small_keys;
    if (len > SMALL_OBJECT) {
        /* In the VM's heap: an object's member count is the script's to choose. */
        vals = js_malloc(ctx, sizeof(JSValue) * len);
        keys = vals ? js_malloc(ctx, sizeof(uint32_t) * len) : NULL;
        if (!vals || !keys) {
            js_free(ctx, vals);
            JS_FreePropertyEnum(ctx, tab, len);
            return -1;
        }
    }
    uint32_t kept = 0;
    int rc = 0;
    for (uint32_t i = 0; i < len; i++) {
        /* Every member counts as it is gathered, kept or left out: reading it is work (its toJSON lookup may walk a
         * long prototype chain), and a kept one is counted again when it is written. */
        if (tick(e)) {
            rc = -1;
            break;
        }
        JSValue x = JS_GetProperty(ctx, v, tab[i].atom);
        if (JS_IsException(x) || apply_to_json(e, &x)) {
            JS_FreeValue(ctx, x);
            rc = -1;
            break;
        }
        if (skipped(ctx, x)) {
            JS_FreeValue(ctx, x);
            continue;
        }
        vals[kept] = x;
        keys[kept++] = i;
    }
    if (!rc) rc = put_tag_varint(e, 0x08, kept);
    for (uint32_t k = 0; k < kept; k++) {
        if (!rc) rc = put_key(e, tab[keys[k]].atom);
        if (!rc) rc = put_value(e, vals[k], depth + 1);
        JS_FreeValue(ctx, vals[k]);
    }
    if (vals != small_vals) {
        js_free(ctx, vals);
        js_free(ctx, keys);
    }
    JS_FreePropertyEnum(ctx, tab, len);
    return rc;
}

/* A boxed number, string or boolean as its primitive, as JSON.stringify writes it: 1 when v was one. */
static int put_boxed(enc *e, JSValueConst v, int *rc) {
    iiiui_vm *vm = e->vm;
    JSClassID c = JS_GetClassID(v);
    if (c == vm->class_number) {
        double d;
        *rc = JS_ToFloat64(e->ctx, &d, v) ? -1 : put_double(e, d); /* ToNumber, as JSON (valueOf may be the script's) */
    } else if (c == vm->class_string) {
        JSValue str = JS_ToString(e->ctx, v);
        *rc = JS_IsException(str) ? -1 : put_string_value(e, str);
        JS_FreeValue(e->ctx, str);
    } else if (c == vm->class_boolean) {
        /* The boolean itself, as JSON reads it: through the original valueOf, never the script's. */
        JSValue b = JS_Call(e->ctx, vm->boolean_value_of, v, 0, NULL);
        *rc = JS_IsException(b) ? -1 : put_byte(e, JS_ToBool(e->ctx, b) ? 0x02 : 0x01);
        JS_FreeValue(e->ctx, b);
    } else if (c == vm->class_bigint) {
        JS_ThrowTypeError(e->ctx, "__host_send: a BigInt can't be sent");
        *rc = -1;
    } else {
        return 0;
    }
    return 1;
}

/* v is a value JSON would write (toJSON applied); depth is the depth an array or object here would have. */
static int put_value(enc *e, JSValueConst v, int depth) {
    if (tick(e)) return -1;
    switch (JS_VALUE_GET_NORM_TAG(v)) {
    case JS_TAG_NULL:
    case JS_TAG_UNDEFINED:
        return put_byte(e, 0x00);
    case JS_TAG_BOOL:
        return put_byte(e, JS_VALUE_GET_BOOL(v) ? 0x02 : 0x01);
    case JS_TAG_INT:
        return put_int(e, JS_VALUE_GET_INT(v));
    case JS_TAG_FLOAT64:
        return put_double(e, JS_VALUE_GET_FLOAT64(v));
    case JS_TAG_BIG_INT:
    case JS_TAG_SHORT_BIG_INT:
        JS_ThrowTypeError(e->ctx, "__host_send: a BigInt can't be sent");
        return -1;
    case JS_TAG_OBJECT: {
        if (JS_IsFunction(e->ctx, v)) return put_byte(e, 0x00);
        int rc;
        if (put_boxed(e, v, &rc)) return rc;
        int is_array = JS_IsArray(e->ctx, v);
        if (is_array < 0) return -1;
        return is_array ? put_array(e, v, depth) : put_object(e, v, depth);
    }
    default:
        if (JS_IsString(v)) return put_string_value(e, v);
        return put_byte(e, 0x00); /* a symbol */
    }
}

int iiiui_bin_encode(iiiui_vm *vm, JSValueConst v, size_t *len) {
    enc e = {
        .vm = vm,
        .ctx = vm->ctx,
        .p = vm->bin,
        .cap = vm->bin_cap,
        .max = vm->max_message_bytes,
    };
    e.length = JS_NewAtom(e.ctx, "length");
    e.to_json = JS_NewAtom(e.ctx, "toJSON");
    int rc = put_byte(&e, IIIUI_BIN_V1_MAGIC);
    if (!rc) rc = put_value(&e, v, 1);
    for (uint32_t i = 0; e.amask && i <= e.amask; i++)
        if (e.atoms[i].atom) JS_FreeAtom(e.ctx, e.atoms[i].atom);
    free(e.atoms);
    free(e.strs);
    JS_FreeAtom(e.ctx, e.length);
    JS_FreeAtom(e.ctx, e.to_json);
    vm->bin = e.p;
    vm->bin_cap = e.cap;
    *len = rc ? 0 : e.n;
    return rc;
}
