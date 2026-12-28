/* liblaze is the Rust core behind a C ABI. Link it with -llaze.
 *
 * Load once, then run many times. laze_load gives the schemas of .laze files, laze_rules_new the
 * rules of a type and laze_set_new a template set, and laze_instance_new links a set to host code.
 * Each is read-only, so any number of threads may use one at once.
 *
 *   laze_schemas *s = laze_load(files, n, &e);
 *   laze_rules *rules = laze_rules_new(s, book, &e);
 *   laze_arena *a = laze_arena_new(UINT32_MAX), *work = laze_arena_new(UINT32_MAX);
 *   uint32_t at;
 *   if (!laze_decode(s, book, json, a, &at, &e) ||
 *       !laze_check(rules, work, laze_arena_bytes(a), at, NULL, on_violation, ctx, NULL, &e))
 *           ...
 *
 * - An arena holds values, or is the work memory of a call. It is for one thread at a time. Keep it
 *   and clear it between calls, and a warm call allocates nothing. The arenas of one call are not
 *   the same, and none holds bytes that the call reads.
 * - A func that can fail returns true, or a pointer, or else false or NULL with the error in *e,
 *   whose text laze_error_free frees. It leaves *e alone when it succeeds.
 * - Bytes going in are borrowed for the call. Bytes coming out as a laze_bytes in a param are the
 *   caller's, freed with laze_free.
 * - The files that laze_load and laze_set_new take, and the imports of each laze_linked, are
 *   borrowed until what they gave, and all that was made from it, is freed. Free those in any order,
 *   but an instance after each that is linked to one of its exports.
 * - Output leaves in pieces through a laze_write, and input arrives through a laze_read. A
 *   callback that refuses fails the call with the code "refused".
 * - A .laze file is trusted beyond its header: one cut short or changed is undefined behavior.
 *   Values, JSON and CBOR from elsewhere are not, and are checked.
 * - A misuse that the library finds, such as a read of more bytes than it asked for, aborts the
 *   process with a message. */
#ifndef LAZE_H
#define LAZE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

/* Bytes, or UTF-8 text. */
typedef struct {
	const uint8_t *ptr;
	size_t len;
} laze_bytes;

/* Why a call failed. Each field that the error has not is empty or 0. */
typedef struct {
	laze_bytes code;    /* such as "out_of_bounds", "load", "refused" or "cost_limit" */
	laze_bytes package; /* the package at fault */
	laze_bytes label;   /* the template source at fault, */
	uint32_t line, col; /* and the place in it, from 1 */
	uint32_t offset;    /* the byte offset in a value, or in JSON or CBOR */
	laze_bytes pointer; /* the RFC 6901 pointer of the value at fault, or in the package's document */
	laze_bytes message; /* what the code leaves out */
	laze_bytes text;    /* the bytes the text fields point into */
} laze_error;

/* Takes all of the bytes, or returns false to refuse them. */
typedef bool (*laze_write)(void *ctx, const uint8_t *ptr, size_t len);

/* Reads at most len bytes into buf, and returns how many, 0 at the end, or -1 to refuse. */
typedef ptrdiff_t (*laze_read)(void *ctx, uint8_t *buf, size_t len);

/* Takes the value at offset of memory, or returns false to refuse it. */
typedef bool (*laze_put)(void *ctx, laze_bytes memory, uint32_t offset);

/* Takes an error, or a warning if warning, valid for the call, or returns false to refuse it. */
typedef bool (*laze_on_diagnostic)(void *ctx, bool warning, const laze_error *d);

/* Frees what a call gave. */
void laze_free(laze_bytes b);
void laze_error_free(laze_error *e);

/* Arenas ------------------------------------------------------------------------------------- */

/* A buffer that values are allocated in. An offset is from its start, and bytes 0 to 7 hold none. */
typedef struct laze_arena laze_arena;

/* An empty arena that holds at most max bytes. */
laze_arena *laze_arena_new(uint32_t max);
void laze_arena_free(laze_arena *a);

/* Drops every value, and keeps the buffer. a is not the out of a call in progress. */
void laze_arena_clear(laze_arena *a);

/* Drops what lies from offset len on, which is at least 8. It frees what a host allocated for one call.
 * For the out of a call in progress, len is at least the length at the start of the call. */
void laze_arena_truncate(laze_arena *a, uint32_t len);

/* The arena's bytes, from offset 0. They move when the arena grows. */
laze_bytes laze_arena_bytes(const laze_arena *a);

/* The same bytes, to write to. */
uint8_t *laze_arena_data(laze_arena *a);

/* Allocates size zero bytes at a multiple of align, a power of two, and gives their offset in *at.
 * Returns false if the arena has no room. */
bool laze_arena_alloc(laze_arena *a, uint32_t size, uint32_t align, uint32_t *at);

/* Schemas ------------------------------------------------------------------------------------ */

/* A compiled schema: its .laze file, and the place in a list of each schema it imports, each before
 * it. */
typedef struct {
	laze_bytes file;
	const uint32_t *imports;
	size_t n;
} laze_linked;

/* A list of compiled schemas, loaded. */
typedef struct laze_schemas laze_schemas;

/* A type of a list: the place of its schema, and the index of its node in the schema's layout. That
 * of a declared type is its index among the declarations, which laze_find gives. */
typedef struct {
	uint32_t schema;
	uint32_t index;
} laze_type_ref;

/* Loads a list. Fails if a file's header is not that of a compiled schema of this laze. */
laze_schemas *laze_load(const laze_linked *list, size_t n, laze_error *e);

/* The built-in packages laze:schema, laze:layout, laze:program, laze:bundle and laze:html, at places 0 to
 * 4. */
laze_schemas *laze_built_in(void);
void laze_schemas_free(laze_schemas *s);

/* The number of schemas, and the schema at a place, whose bytes are valid while the list is. */
size_t laze_schemas_len(const laze_schemas *s);
laze_linked laze_schemas_at(const laze_schemas *s, uint32_t place);

/* The index of the type, or of the interface, that the schema at place declares as name, or
 * UINT32_MAX. */
uint32_t laze_find(const laze_schemas *s, uint32_t place, laze_bytes name);
uint32_t laze_find_interface(const laze_schemas *s, uint32_t place, laze_bytes name);

/* Compiles roots against uses and the built-in packages. The list holds the schemas of roots and each
 * package that they use, each after those it imports. Each document is a value of laze:schema#schema at byte
 * 8 of its bytes, which laze_decode gives. Gives the error it finds to f, and then fails with the
 * code "invalid". */
laze_schemas *laze_build(const laze_bytes *roots, size_t n_roots, const laze_bytes *uses, size_t n_uses,
	laze_on_diagnostic f, void *ctx, laze_error *e);

/* Values ------------------------------------------------------------------------------------- */

/* Validates the value of t at offset of memory, and gives the bytes of its regions in *size. */
bool laze_validate(const laze_schemas *s, laze_type_ref t, laze_bytes memory, uint32_t offset, laze_arena *work,
	uint32_t *size, laze_error *e);

/* Copies the valid value of t at offset of memory into a, and gives its offset there. */
bool laze_copy(const laze_schemas *s, laze_type_ref t, laze_bytes memory, uint32_t offset, laze_arena *a, uint32_t *at,
	laze_error *e);

/* Decodes JSON text, in memory or read, as a value of t in a, and gives its offset. A decode that fails
 * leaves a as it was. */
bool laze_decode(const laze_schemas *s, laze_type_ref t, laze_bytes text, laze_arena *a, uint32_t *at, laze_error *e);
bool laze_decode_from(const laze_schemas *s, laze_type_ref t, laze_read read, void *ctx, laze_arena *work,
	laze_arena *a, uint32_t *at, laze_error *e);

/* Encodes the value of t at offset of memory as JSON text, given or written. It validates the value
 * first. */
bool laze_encode(const laze_schemas *s, laze_type_ref t, laze_bytes memory, uint32_t offset, laze_arena *work,
	laze_bytes *text, laze_error *e);
bool laze_encode_to(const laze_schemas *s, laze_type_ref t, laze_bytes memory, uint32_t offset, laze_arena *work,
	laze_write write, void *ctx, laze_error *e);

/* The form of CBOR (laze spec/cbor.md). In a map each field has its name, so a reader may not have the
 * schema. An array is the values of the fields in order, for a reader that has the schema. It is smaller, and
 * faster to write and to read. */
enum { LAZE_CBOR_MAP = 0, LAZE_CBOR_ARRAY = 1 };

/* How an encode writes CBOR. A NULL stands for options that are all 0. */
typedef struct {
	uint32_t form;
} laze_cbor_encode_options;

/* Decodes CBOR in either form, in memory or read, as a value of t in a, and gives its offset. A decode that
 * fails leaves a as it was. */
bool laze_cbor_decode(const laze_schemas *s, laze_type_ref t, laze_bytes data, laze_arena *a, uint32_t *at,
	laze_error *e);
bool laze_cbor_decode_from(const laze_schemas *s, laze_type_ref t, laze_read read, void *ctx, laze_arena *work,
	laze_arena *a, uint32_t *at, laze_error *e);

/* Encodes the value of t at offset of memory as CBOR, given or written. It validates the value first. */
bool laze_cbor_encode(const laze_schemas *s, laze_type_ref t, laze_bytes memory, uint32_t offset,
	const laze_cbor_encode_options *options, laze_arena *work, laze_bytes *data, laze_error *e);
bool laze_cbor_encode_to(const laze_schemas *s, laze_type_ref t, laze_bytes memory, uint32_t offset,
	const laze_cbor_encode_options *options, laze_arena *work, laze_write write, void *ctx, laze_error *e);

/* Rules -------------------------------------------------------------------------------------- */

/* What a check, a render or a call may spend (laze spec/rules.md Cost, spec/template.md Limits). A
 * NULL stands for the limits for untrusted values, from the size of the values. */
typedef struct {
	uint64_t steps;
	uint64_t bytes;
	uint32_t output; /* bytes that a render writes */
	uint32_t depth;  /* how deeply a render's defines nest, at most 256 */
} laze_limits;

/* What a run spent, also one that stopped at a limit or failed in a template. It is 0 if an arena was full
 * or a callback refused. */
typedef struct {
	uint64_t steps;
	uint64_t bytes;
} laze_spent;

/* The rules of a type and of the types inside it. */
typedef struct laze_rules laze_rules;

/* Takes a violation's rule, message and path, valid for the call, or returns false to refuse it. */
typedef bool (*laze_on_violation)(void *ctx, laze_bytes rule, laze_bytes message, laze_bytes path);

/* Loads the rules of t. */
laze_rules *laze_rules_new(const laze_schemas *s, laze_type_ref t, laze_error *e);
void laze_rules_free(laze_rules *r);

/* Validates the value at offset of memory, then gives f each rule that it breaks, in order. Past a limit
 * it fails with the code "cost_limit" or "memory_limit" and the pointer of the value at fault. spent may
 * be NULL. */
bool laze_check(const laze_rules *r, laze_arena *work, laze_bytes memory, uint32_t offset, const laze_limits *limits,
	laze_on_violation f, void *ctx, laze_spent *spent, laze_error *e);

/* Interfaces --------------------------------------------------------------------------------- */

/* How an argument passes (laze spec/interface.md Calling a member). */
enum {
	LAZE_SCALAR = 0, /* bits: an integer, a float's bits, a bool, a char, an enum's case or flags */
	LAZE_STRING = 1, /* bytes: UTF-8 */
	LAZE_LIST_U8 = 2, /* bytes */
	LAZE_VALUE = 3,  /* the value at offset of bytes, of the param's type. A list is its pointer and count. */
	LAZE_SINK = 4,   /* write and ctx */
	LAZE_VALUES = 5, /* put and ctx */
	LAZE_SOURCE = 6  /* read and ctx */
};

/* An argument. Only the fields of its kind are read. */
typedef struct {
	uint32_t kind;
	uint32_t offset;
	uint64_t bits;
	laze_bytes bytes;
	laze_write write;
	laze_put put;
	laze_read read;
	void *ctx;
} laze_arg;

/* How a call ended. */
enum {
	LAZE_OK = 0,
	LAZE_FAILED = 1,    /* with a message */
	LAZE_TOO_LARGE = 2, /* out has no room */
	LAZE_COST_LIMIT = 3,
	LAZE_MEMORY_LIMIT = 4,
	LAZE_BUSY = 5,   /* the implementation is in another call */
	LAZE_REFUSED = 6 /* a sink or a source refused */
};

/* A call of a member. The caller clears out before each call, and sets out and limits. The implementation
 * sets the rest. */
typedef struct {
	laze_arena *out;           /* takes a result in memory */
	const laze_limits *limits; /* may be NULL */
	uint64_t bits;             /* a scalar result, or the offset in out of a result in memory */
	laze_spent spent;          /* what a template set spent */
	laze_bytes message;        /* why the call failed. It is read right after the call, and may be in out. */
} laze_call;

/* Code that runs the members of an interface: the host's, or an export of an instance. */
typedef struct {
	const laze_schemas *schemas; /* the list, */
	uint32_t schema;             /* the place in it of the interface's schema, */
	uint32_t interface;          /* and the interface's index */
	uint32_t height;             /* 0 for host code that calls no instance */
	uint32_t (*call)(void *ctx, uint32_t member, laze_arg *args, size_t n, laze_call *call);
	void *ctx;
} laze_implementation;

/* Template sets ------------------------------------------------------------------------------ */

/* A template file. */
typedef struct {
	laze_bytes label;
	laze_bytes text;
} laze_source;

/* A link, a package and where its code is, or a param of a generator, its name and value. */
typedef struct {
	laze_bytes name;
	laze_bytes value;
} laze_pair;

/* What a set writes: each value as it is, or escaped for its place in the HTML. */
enum { LAZE_TEXT = 0, LAZE_HTML = 1 };

/* The .laze file of the set of the package at place, from its sources. Gives each error to f, or each
 * warning of a set without errors, and fails with the code "invalid" if there was an error. */
bool laze_compile(const laze_schemas *s, uint32_t place, uint32_t mode, const laze_source *sources, size_t n_sources,
	laze_on_diagnostic f, void *ctx, laze_bytes *file, laze_error *e);

/* Writes the code of the package at place to code, through the set whose .laze file is generator. Gives the
 * path of the code, and that of the package's .laze file if the code reads it, else empty bytes. */
bool laze_generate(laze_bytes generator, const laze_schemas *s, uint32_t place, const laze_pair *links, size_t n_links,
	const laze_pair *params, size_t n_params, laze_write code, void *ctx, laze_bytes *path, laze_bytes *embed,
	laze_error *e);

/* A set, loaded. */
typedef struct laze_set laze_set;

/* A set linked to an implementation of each interface it imports. */
typedef struct laze_instance laze_instance;

/* An interface that an instance exports, valid while the instance is. */
typedef struct laze_export laze_export;

/* Loads a set's .laze file, with a list that holds each package it was compiled with. */
laze_set *laze_set_new(laze_bytes file, const laze_schemas *s, laze_error *e);
void laze_set_free(laze_set *s);

/* An interface of a list: the place of its schema, and its index among the schema's interfaces. */
typedef struct {
	uint32_t schema;
	uint32_t index;
} laze_interface_ref;

/* The interfaces that a set imports, and those that it exports, valid while the set is. Their places are
 * in the set's list, and *n is how many there are. */
const laze_interface_ref *laze_set_imports(const laze_set *s, size_t *n);
const laze_interface_ref *laze_set_exports(const laze_set *s, size_t *n);

/* Links a set to n implementations, one for each interface it imports, in any order, and reads each
 * value member that it uses. The ctx of each is valid until the instance is freed, and any thread that
 * renders may call it. An interface that does not match fails with a code such as
 * "missing_interface", its package, and the pointer of the interface or the member. */
laze_instance *laze_instance_new(const laze_set *s, const laze_implementation *implementations, size_t n, laze_error *e);
void laze_instance_free(laze_instance *i);

/* The export of the interface name, or NULL. */
const laze_export *laze_instance_export(const laze_instance *i, laze_bytes name);

/* The export as an implementation, for another set to import, valid while the export's instance is. */
laze_implementation laze_export_implementation(const laze_export *x);

/* Renders member, the index of a func in its interface, with n arguments, one for each param. The last
 * are the set's sinks: a LAZE_SINK of the output, and for a set of HTML a LAZE_VALUES of its reports, each
 * a laze:html#report. An error in a template has its label, line and col. What a render that fails wrote is
 * not whole. spent may be NULL. */
bool laze_render(const laze_export *x, uint32_t member, laze_arg *args, size_t n, laze_arena *work,
	const laze_limits *limits, laze_spent *spent, laze_error *e);

#endif
