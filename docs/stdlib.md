---
title: Standard Library
---

# Tynra Standard Library Reference

Tynra has two layers of builtin functions in the current Tynra
implementation:

- **Phase-1 (core builtins)** — slots 0–34 in the canonical builtin table.
  These are bytecode-stable: artifacts compiled against Phase-1 builtins will
  continue to work in future versions. Reordering these slots is a breaking
  change.

- **Phase-2 (stdlib bridge builtins)** — slots 35 onward. These are also
  bytecode-stable within the Phase-2 group. The active direction is to build
  this surface into the runtime/system layer first instead of maintaining a
  large root `stdlib/` tree written in Tynra.

## Capabilities and `unsafe` syntax

Builtins that observe or modify host state are additionally gated at runtime by
module capabilities. The check happens at every builtin dispatch (VM and JIT
alike), so artifact decoding cannot bypass the policy the host applied:

| Capability | Required by |
| --- | --- |
| `filesystem` | `fs_read`, `fs_write`, `fs_exists`, `fs_list_dir` |
| `environment` | `sys_env_has`, `sys_env_get` |
| `threads` | `thread_spawn`, `thread_join` |
| `unsafe_memory` | every builtin marked `unsafe` below (pointer, buffer, and free operations, `fs_read`, `fs_write`, `fs_list_dir`, `closure_captures`, `fd_new`, `alloc_new`) |

`unsafe` syntax (an enclosing `unsafe` block) is a separate source-level
requirement for those builtins and is not itself a capability grant. In
addition, `sys_env_has`/`sys_env_get` reject variable names that are not in the
calling module's environment-read allowlist. See `docs/syntax/modules.md` for
the capability declaration format.

## Current Module Status

The root `stdlib/` module tree has been intentionally removed for now. Use the
bridge builtins directly while the standard-library surface is being rebuilt
into the system.

Historical Tynra module imports looked like this, but they are not the
active verification path in the current checkout:

```tynra
import "vec"    as vec
import "map"    as map
import "io"     as io
import "string" as str
import "sync"   as sync
import "result" as result
import "option" as option
import "sys"    as sys
import "path"   as path
import "fs"     as fs
import "math"   as math
import "logic"  as logic
import "typing" as typing
```

---

## Phase-1 Core Builtins

### Array and collection

#### `len(value) → int`
Returns the number of elements in an array, the byte length of a string, or the
byte length of a buffer.

#### `array(count, fill) → array`
Allocates a new heap array of `count` elements each initialized to `fill`.
`count` must be a non-negative integer and must not exceed 65,536.

#### `push(array, value) → int`
Appends `value` to `array` in place. Returns the new length. Runtime error if
the array would exceed 65,536 elements.

#### `pop(array) → value`
Removes and returns the last element of `array`. Runtime error on an empty array.

---

### Memory: pointer cells

#### `alloc(value) → cell`
Allocates a heap cell initialized to `value`. Returns a cell reference.

#### `load(cell) → value`
Reads the current value of `cell`.

#### `store(cell, value) → value`
Writes `value` to `cell`. Returns `value`.

#### `unsafe free(value) → null`
Releases a heap object. The object must be a live array, struct, string, buffer,
or cell. Any subsequent access to the freed reference, or to any raw pointer
derived from it, is a runtime error. Freeing is shallow — referenced objects
inside a freed aggregate are not freed.

---

### Input queue

#### `read() → int | string`
Consumes the next item from the deterministic input queue. Returns an integer if
the item parses as a decimal integer, otherwise a heap string. Runtime error
when the queue is empty.

#### `read_int() → int`
Consumes the next item, requiring it to be a valid decimal integer. Runtime
error if the item is not numeric or the queue is empty.

#### `read_str() → string`
Consumes the next item as a heap string regardless of content. Runtime error
when the queue is empty.

#### `to_int(value) → int`
Converts a string to its integer representation. Runtime error if the string is
not a valid decimal integer.

---

### Raw buffers

#### `buffer(size) → buffer`
Allocates a zero-initialized byte buffer of `size` bytes. `size` must not exceed
1,048,576 (1 MiB).

#### `unsafe read8(ptr) → int`
Reads one unsigned byte from buffer pointer `ptr`. Little-endian. Runtime error
on out-of-bounds access or non-buffer pointer.

#### `unsafe write8(ptr, value) → int`
Writes `value` as one unsigned byte. Returns the stored value.

#### `unsafe read16(ptr) → int` / `unsafe write16(ptr, value) → int`
Two-byte little-endian unsigned load/store.

#### `unsafe read32(ptr) → int` / `unsafe write32(ptr, value) → int`
Four-byte little-endian unsigned load/store.

---

### Raw pointers

#### `ptr(value) → pointer`
Creates an object pointer to `value` (must be a heap object).

#### `ptr(array, index) → pointer`
Creates a pointer to element `index` of `array`.

#### `ptr(buffer, offset) → pointer`
Creates a byte pointer at byte offset `offset` of `buffer`.

#### `fieldptr(struct, field_name) → pointer`
Creates a pointer to the named field of `struct`. `field_name` must be a string
literal matching a declared field name.

#### `ptr_addr(value) → int`
Returns the numeric heap address of a heap object. Not stable across runs.

#### `unsafe ptr_at(address) → pointer`
Reconstructs an object pointer from a raw numeric address. The address must have
been returned by `ptr_addr` on a live object in the same run.

#### `unsafe ptr_add(ptr, offset) → pointer`
Advances an array-element or buffer pointer by `offset` positions or bytes.
Runtime error on object or field pointers.

#### `unsafe ptr_load(ptr) → value`
Dereferences a raw pointer. Validates kind, generation, and bounds before access.

#### `unsafe ptr_store(ptr, value) → value`
Stores `value` through a raw pointer. Returns `value`.

#### `ptr_type(ptr) → string`
Returns the explicit cast type tag if set (`cast_ptr` was called), otherwise the
pointer kind string.

#### `is_null(ptr) → bool`
Returns `true` if `ptr` is the null raw pointer, `false` otherwise. Note that
`is_null` returns a boolean while the adjacent `ptr_eq`/`ptr_ne` return the
integers `1`/`0`; the mixed convention is a known wart pending a deliberate
owner decision (do not rely on implicit interchange between the two forms).

#### `ptr_eq(left, right) → int` / `ptr_ne(left, right) → int`
Raw-pointer equality/inequality. Use these for pointer comparisons; the ordinary
`==` and `!=` operators work only on integers.

#### `ptr_base(ptr) → int`
Returns the numeric heap address of the base object.

#### `ptr_offset(ptr) → int`
Returns the element or byte offset within the base object.

#### `ptr_kind(ptr) → string`
Returns the pointer kind: `"null"`, `"object"`, `"array"`, `"buffer"`, or
`"field"`.

#### `ptr_field(ptr) → string | null`
Returns the field name for a field pointer, or `null` for other kinds.

#### `cast_ptr(ptr, type_name) → pointer`
Records a type annotation tag on `ptr`. Does not change runtime behavior; used
for debugging and tools. `type_name` must be a string literal.

---

## Phase-2 Stdlib Bridge Builtins

These are called directly or through the stdlib modules.

### Dynamic arrays (`vec`)

#### `vec_new() → array`
Allocates an empty dynamic array (equivalent to `[]`).

#### `vec_clear(v) → int`
Removes all elements from `v` without freeing the array object itself. Returns 0.
Releases the heap byte budget for the element values.

---

### Hash maps (`map`)

Maps keep insertion-ordered key/value entries in Ralloc-owned storage and a
canonical key index for average constant-time lookup. Keys may be integers,
strings, heap objects, or raw pointers (pointers are checked for staleness at
map access time). Integer widths compare by numeric value, strings by content,
and heap/pointer identities include their allocation generation.

#### `map_new() → map`
Allocates an empty hash map.

#### `map_set(m, key, value) → value`
Insert or update `key → value`. Returns the inserted `value`. Runtime error if
the map's heap byte budget would be exceeded.

#### `map_get(m, key) → value`
Returns the value for `key`. Runtime error if `key` is not present.

#### `map_has(m, key) → int`
Returns `1` if `key` is in `m`, `0` otherwise.

#### `map_del(m, key) → int`
Removes `key` from `m`. Returns 1 if the key was present, 0 otherwise.

#### `map_len(m) → int`
Returns the number of key-value pairs.

#### `map_keys(m) → array`
Returns a new array containing all keys.

#### `map_values(m) → array`
Returns a new array containing all values in key-insertion order.

---

### I/O abstractions (`io`)

Tynra I/O operates on deterministic file-descriptor handles returned by
`io_stdout()`, `io_stderr()`, and `io_stdin()`.

#### `io_stdout() → int`
Returns the standard-output file descriptor (`1`).

#### `io_stderr() → int`
Returns the standard-error file descriptor (`2`).

#### `io_stdin() → int`
Returns the standard-input file descriptor (`0`). Writing to this handle with
`io_write`/`io_writeln` is a runtime error.

#### `io_write(fd, text) → int`
Writes `text` to `fd` without a trailing newline. Returns the number of bytes
written.

#### `io_writeln(fd, text) → int`
Writes `text` followed by a newline. Returns the number of bytes written
(including the newline).

#### `io_read_line() → string`
Reads one line from stdin (the deterministic input queue). Strips the trailing
newline. Runtime error when the queue is empty.

#### `io_flush(fd) → int`
Flushes the output buffer for `fd`. Returns 0.

#### `io_capture_stdout() → string` / `io_capture_stderr() → string`
Returns and clears the captured output buffer. Useful for testing.

---

### String / Unicode (`string`)

All character operations use Unicode scalar values (UTF-8 codepoints). Byte
operations use raw byte offsets.

#### `str_byte_len(s) → int`
UTF-8 byte length of string `s`.

#### `str_char_len(s) → int`
Unicode scalar count of `s`.

#### `str_byte_at(s, byte_index) → int`
Returns the byte value at `byte_index`. The index is a zero-based UTF-8 byte
offset, not a Unicode-scalar position. Negative, too-large, or out-of-bounds
indexes are runtime errors.

#### `str_char_at(s, char_index) → string`
Returns a single-character string containing the Unicode scalar at
`char_index`. Negative, too-large, or out-of-bounds indexes are runtime errors.

#### `str_slice(s, start_char, end_char) → string`
Returns the substring from `start_char` (inclusive) to `end_char` (exclusive),
measured in Unicode scalar positions. Negative, too-large, or reversed bounds
are runtime errors.

#### `str_concat(a, b) → string`
Returns a new string that is the concatenation of `a` and `b`.

#### `str_is_utf8(value) → int`
Returns `1` if `value` is a valid UTF-8 string, `0` otherwise.

#### `str_from_buffer(buf) → string`
Interprets `buf`'s bytes as UTF-8 and returns a new string. Runtime error if
the bytes are not valid UTF-8.

---

### Threading and sync (`sync`)

The current Tynra implementation supports real OS multithreading. Threads
share the same heap; mutex and atomic operations use blocking OS primitives.
`thread_spawn` and `thread_join` require the `threads` capability.

#### `thread_spawn(fn_name, arg...) → thread`
Spawns an OS thread running the named function with the given arguments. The
thread shares the heap with the spawning program. Returns a thread handle. Up
to 63 arguments may be forwarded. Runtime error if `fn_name` does not name a
defined function or if the argument count does not match the function's arity.

#### `thread_join(handle) → value`
Blocks until the thread finishes, then returns the thread's return value.
Thread stdout is collected and printed before the next `print` statement in
the calling program. Calling `thread_join` on an already-joined handle is a
runtime error.

#### `mutex_new() → mutex`
Allocates an unlocked mutex backed by a real OS condvar.

#### `mutex_lock(m) → int`
Blocks until the mutex is acquired. Runtime error on same-thread deadlock
(re-locking a mutex already held by the calling thread).

#### `mutex_unlock(m) → int`
Releases the mutex. Runtime error if the mutex is not locked by the calling
thread.

#### `atomic_new(init) → atomic`
Allocates an `AtomicI64` initialized to `init`.

#### `atomic_load(a) → int`
Reads the current value with sequential-consistency ordering.

#### `atomic_store(a, value) → int`
Stores `value` with sequential-consistency ordering. Returns `value`.

#### `atomic_add(a, delta) → int`
Atomically adds `delta` with sequential-consistency ordering and returns the
new value. Runtime error on overflow.

---

### Result and Option (`result`, `option`)

Results and options are heap structs with a tag field.

#### Result

```tynra
let r = result_ok(42)
let e = result_err("not found")
print result_is_ok(r)       # 1
print result_unwrap(r)      # 42
print result_unwrap_err(e)  # "not found"
```

| Function | Description |
| --- | --- |
| `result_ok(v)` | Construct Ok(v) |
| `result_err(v)` | Construct Err(v) |
| `result_is_ok(r)` | 1 if Ok |
| `result_is_err(r)` | 1 if Err |
| `result_unwrap(r)` | Extract Ok value; runtime error on Err |
| `result_unwrap_err(r)` | Extract Err value; runtime error on Ok |

#### Option

```tynra
let some = option_some(99)
let none = option_none()
print option_is_some(some)   # 1
print option_unwrap(some)    # 99
```

| Function | Description |
| --- | --- |
| `option_some(v)` | Construct Some(v) |
| `option_none()` | Construct None |
| `option_is_some(o)` | 1 if Some |
| `option_is_none(o)` | 1 if None |
| `option_unwrap(o)` | Extract Some value; runtime error on None |

---

### System introspection (`sys`)

Args and environment are injected by the runtime at startup and are
deterministic. `sys_env_has` and `sys_env_get` require the `environment`
capability; the named variable must also appear in the calling module's
environment-read allowlist when one is declared.

#### `sys_argc() → int`
Number of program arguments.

#### `sys_argv(index) → string`
Argument at zero-based `index`. Runtime error if out of range.

#### `sys_env_has(name) → int`
Returns `1` if environment variable `name` is set.

#### `sys_env_get(name) → string`
Returns the value of environment variable `name`. Runtime error if not set.

---

### Paths (`path`)

#### `path_join(left, right) → string`
Joins `left` and `right` as path components. If `right` is absolute, returns
`right`. Otherwise joins with `/`.

#### `path_basename(p) → string`
Returns the final component of path `p`.

#### `path_dirname(p) → string`
Returns the parent directory of path `p`.

---

### Filesystem (`fs`)

All four FS builtins require the `filesystem` capability. `fs_read`,
`fs_write`, and `fs_list_dir` additionally require `unsafe` and the
`unsafe_memory` capability; `fs_exists` does not.

#### `unsafe fs_read(path) → buffer`
Reads the file at `path` as a byte buffer. Runtime error if the file does not
exist, cannot be read, or exceeds 1 MiB.

#### `unsafe fs_write(path, buffer) → int`
Writes `buffer` bytes to `path`, creating or truncating the file. Returns the
number of bytes written.

#### `fs_exists(path) → int`
Returns `1` if `path` exists (file or directory), `0` otherwise.

#### `unsafe fs_list_dir(path) → array`
Returns an array of entry name strings for the directory at `path`. Sorted
lexicographically. Runtime error if:
- The path is not a directory.
- Entry count exceeds 65,536.
- Total bytes of all entry names exceed 1 MiB.

---

### Math (`math`)

#### `math_const(name) → int`
Returns a named mathematical constant as an integer approximation.

#### `math_abs(v) → int`
Absolute value.

#### `math_min(a, b) → int` / `math_max(a, b) → int`
Minimum or maximum of two integers.

---

### Logic (`logic`)

Core `&&`, `||`, and `!` operators are preferred inside conditions because
they short-circuit. These functions remain available for explicit stdlib-style
calls and wrappers.

#### `logic_and(a, b) → int`
Returns `1` if both `a` and `b` are non-zero.

#### `logic_or(a, b) → int`
Returns `1` if either `a` or `b` is non-zero.

#### `logic_not(v) → int`
Returns `1` if `v` is zero, `0` otherwise.

#### `logic_xor(a, b) → int`
Returns `1` if exactly one of `a` or `b` is non-zero.

---

### Typing system (`typing`)

The typing system provides runtime type introspection, fixed-width integer
constructors, and legacy checked integer helpers.

#### `type_of(value) → string`
Returns the runtime type name of the provided `value`.
| Type Category | Returned `string` | Rust Source Variant / Mapping |
| :--- | :--- | :--- |
| **Integers (Signed)** | `"i8"`, `"i16"`, `"i32"`, `"i64"` | `Value::I8`, `I16`, `I32`, `I64` |
| **Integers (Unsigned)** | `"u8"`, `"u16"`, `"u32"`, `"u64"` | `Value::U8`, `U16`, `U32`, `U64` |
| **Floats** | `"fp8"`, `"fp16"`, `"fp32"`, `"fp64"` | `Value::Float{kind}` |
| **Primitives & Logic** | `"bool"`, `"String"`, `"Null"` | `Value::Bool`, `Value::String`, `Value::Null` |
| **Collections & Memory** | `"Array"`, `"Vec"`, `"Buffer"`, `"Cell"`, `"Alloc"`, `"Map"` | `HeapData::Array`, `HeapData::Vec`, `HeapData::Buffer`, `HeapData::Cell`, `HeapData::Alloc`, etc. |
| **Structures & Data** | `"Struct"`, `"Enum"`, `"Result"`, `"Option"` | `Value::Struct` (with reserved `type_name`), `HeapData::Enum` |
| **Execution & Concurrency**| `"Function"`, `"Mutex"`, `"Atomic"`, `"Thread"` | `Value::Function`, `HeapData` variants |
| **Low-Level / System** | `"Pointer"`, `"Reference"`, `"Phantom"`, `"Zst"`, `"Unsafe"` | `Value::Pointer`, `Value::Reference`, `Phantom`, `Zst`, `Unsafe` |

> Array literals report `"Array"`; dynamic vectors created through `vec_new()` report `"Vec"`. Cells created through `alloc()` report `"Cell"`, while raw typed allocations report `"Alloc"`.

#### `type_id(name) → int`
Returns the integer ID for a type name string.

#### `i64(value)`, `u8(value)`, `u16(value)`, `u32(value) → int`
Converts an integer into the requested runtime width. Unsigned conversions trap
with `Runtime.Memory_Overflow` when the value is negative or too large.

#### `fp8(value)`, `fp16(value)`, `fp32(value)`, `fp64(value) → float`
Converts an int or float `value` to the requested float precision, rounding
to the nearest representable value in that format (overflow saturates to the
format's largest finite magnitude rather than producing an infinity — see
`docs/bytecode.md`'s `PUSH_FLOAT` notes for the exact formats). This is the
only way to produce a non-`fp64` float — bare float literals (`1.5`) are
always `fp64`, and `let x: fp32 = ...` type annotations are decorative (see
`docs/syntax/statements.md`'s `let` section) like every other type
annotation in Tynra. Arithmetic (`+ - * /`) between mixed float
precisions rounds the result to the wider operand's precision.

#### `smallest_fit(value) → string`
Returns the smallest integer type name that can represent `value`; non-negative
values prefer unsigned widths.

#### `promote(lhs, rhs) → string`
Returns the name of the smallest type that can represent both `lhs` and `rhs`.

#### `check_int_range(value, type_name) → int`
Returns `value` as a real runtime integer value if it fits in `type_name`.

#### `typed_add(lhs, rhs, type_name) → int`
Adds `lhs + rhs` with overflow checking for `type_name`. Runtime error on
overflow.

#### `typed_sub`, `typed_mul`, `typed_div`, `typed_neg`
Same pattern as `typed_add` for subtraction, multiplication, division, and
negation.

#### `assert(condition)` / `assert(condition, message)`
Runtime error if `condition` is zero. The two-argument form includes `message`
in the error text.

---

## Runtime value types

These Phase-2 builtins construct and inspect the runtime scaffold value kinds
that have language-visible representations: closures, sums, tagged unions,
`dyn` trait values, boxes, chars, char buffers, records, dictionaries, file
descriptor values, and raw typed allocations. They exist so every value the
runtime can hold is also constructible and inspectable from Tynra. The
`type_of` names of the values they produce are given per entry.

### Closures

A closure is a heap value binding a function id to an array of captured
values. Closures produced by `closure_new` (and by function literals) are
called with ordinary call syntax:

```tynra
let add = closure_new("add_with", [10])
print add(7)   # calls add_with(10, 7)
```

#### `closure_new(function_name, captures) → closure`
Creates a closure over the function named by the string `function_name` with
the elements of the `captures` array as bound arguments. `function_name` is
resolved like `thread_spawn`: the function must be callable from the calling
function under the import/export boundary rules, and names beginning with the
compiler-generated closure-function prefix are rejected. Runtime errors if the
name is not resolvable, `captures` is not an array, or the program was not
compiled with a callable table.

Because captures are prepended to every invocation, a closure over a function
that takes `n` parameters takes `n - len(captures)` explicit arguments. One
more capture than the function has parameters can therefore never be
satisfied, and `closure_new` reports that at construction:

```
closure_new: 3 capture(s) exceed the 2 parameter(s) of function "add"; the
closure could never be called
```

Calling a closure with the wrong number of explicit arguments reports captures
and call arguments separately, so the counts add up:

```
Function "add" expects 2 argument(s) in total, got 3 (1 provided by closure
captures, 2 by the call)
```

#### `closure_function(c) → int`
Returns the closure's function id (an index into the compiled program's
function table), not the function's name.

#### `unsafe closure_captures(c) → array`
Returns a new array containing the closure's captured values. Capture cells
are exposed as snapshots of their current contents rather than as cell
references. Requires `unsafe` syntax and the `unsafe_memory` capability.

### Sums and tagged unions

Both are tagged heap values. A sum may carry zero or one payload; a tagged
union always carries exactly one payload. Tags are non-negative integers that
fit in `u32`.

#### `sum_new(tag) → sum` / `sum_new(tag, payload) → sum`
Creates a sum value with the given tag and optional payload. Runtime error if
`tag` is negative or exceeds `u32`.

#### `sum_tag(s) → int`
Returns the sum's tag.

#### `sum_has_payload(s) → int`
Returns `1` if the sum carries a payload, `0` otherwise.

#### `sum_unwrap(s) → value`
Returns the sum's payload. Runtime error if the sum has no payload.

#### `tagged_union_new(tag, payload) → tagged_union`
Creates a tagged union with the given tag and payload. Runtime error if `tag`
is negative or exceeds `u32`.

#### `tagged_union_tag(u) → int`
Returns the tagged union's tag.

#### `tagged_union_unwrap(u) → value`
Returns the tagged union's payload.

### Dyn trait values

A `dyn` value pairs an erased payload with runtime metadata ids supplied by the
compiler (there is no source-level way to name them; see `docs/syntax/types.md`).

#### `dyn_new(type_id, vtable_id, value) → dyn`
Creates a `dyn` value holding `value` with the given type id and vtable id.
`type_id` must fit in `u16` and `vtable_id` in `u32`; runtime error otherwise.

#### `dyn_type_id(d) → int` / `dyn_vtable_id(d) → int`
Return the stored type id or vtable id.

#### `dyn_unwrap(d) → value`
Returns the erased payload.

### Boxes, chars, records, and dictionaries

#### `box_new(value) → box`
Allocates a heap box holding one value. `type_of` reports `"Box"`.

#### `box_get(b) → value`
Returns the box's current value. Runtime error if `b` is not a box.

#### `box_set(b, value) → value`
Replaces the box's value in place. Returns `value`.

#### `char_new(code) → char`
Creates a heap character from a Unicode scalar value given as a non-negative
integer. Runtime error if `code` is negative, exceeds `u32`, or is not a valid
Unicode scalar value (e.g. a surrogate). Printing a char renders the character
itself.

#### `char_buffer_new(codepoints) → char_buffer`
Creates a heap character buffer from an array of Unicode scalar values, each
validated like `char_new`. Printing a char buffer renders the characters as a
string.

#### `record_new(struct_value) → record`
Copies the fields of a struct or record into a new `Record` heap value.
Runtime error if the argument is neither a struct nor a record.

#### `dictionary_new(map_value) → dictionary`
Copies the entries of a map or dictionary into a new `Dictionary` heap value.
Runtime error if the argument is neither a map nor a dictionary.

### File descriptor values and raw allocations

#### `unsafe fd_new(fd) → file_descriptor`
Wraps an integer file descriptor number (must fit in `i32`) in a heap
`FileDescriptor` value. This only creates the value; it does not open, close,
or otherwise touch any host resource. Printing renders as `fd(n)`.

#### `unsafe alloc_new(type_name, buffer) → alloc`
Creates a raw typed allocation by copying `buffer`'s bytes into an `Alloc`
heap value tagged with `type_name`. `type_name` must be a known runtime type
name string (the same names `type_of` reports, plus integer and float width
names such as `"i8"`, `"u32"`, `"fp16"`). The bytes are stored as-is; the byte
count is not validated against the named type's size.
