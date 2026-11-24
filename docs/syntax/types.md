---
title: Syntax - Types
---

# Types

Tynra is dynamically typed. Every value at runtime has one of the
following types. Use `type_of(value)` to inspect the type at runtime.

Runtime algebraic and ownership types are constructible through the stdlib
bridge builtins below and are dynamically checked at runtime.

---

## `int`

Signed integer value. Integer literals produce `i64` by default. Low-level
code can explicitly materialize unsigned `u8`, `u16`, and `u32` values with the
matching constructors.

**Created by:** integer literals (`42`, `-7`), `i64(value)`, `u8(value)`,
`u16(value)`, `u32(value)`, arithmetic expressions, sized buffer reads,
and most builtin return values.

Integer comparisons produce `bool`, not `int`. Native code may represent
Bool internally as machine `0`/`1`, but that does not permit implicit integer
arithmetic or integer return conversion.

**Widths:** `type_of(1)` returns `i64`; `type_of(u8(1))` returns `u8`;
`read8`, `read16`, and `read32` return `u8`, `u16`, and `u32` respectively.

**Mutated:** integers are values, not references. Assigning to a variable
replaces the slot.

**Overflow:** arithmetic traps with `Runtime.Memory_Overflow` when the result
does not fit the active runtime integer width.

**Runtime errors:** divide-by-zero (`/` with a zero right operand).

---

## `string`

Heap-allocated, immutable, UTF-8 byte sequence.

**Created by:** string literals (`"hello"`), `str_concat(a, b)`,
`str_slice(s, start, end)`, `str_from_buffer(buf)`, `read_str()`.

**Read:** `len(s)` returns byte length; `s[i]` returns the Unicode scalar at
index `i` as a one-character string; `str_byte_at(s, i)` returns a byte value;
and `str_char_at(s, i)` is the explicit Unicode-scalar form.

**Mutated:** strings are immutable. To build a new string, use
`str_concat` or `str_slice`.

**Runtime errors:** negative or out-of-bounds indexes, indexes too large for
the host index type, and invalid string slice bounds. Bounds are checked at
runtime; the compiler does not prove string or array indexes safe.

**Ownership:** copying a string variable aliases the same heap object.
Free with `unsafe free(text)` when done. Aliases refer to the same object
and become stale after it is freed.

---

## `array`

Heap-allocated, mutable, zero-indexed, heterogeneous sequence.

**Created by:** array literals (`[10, 20, 30]`), `array(count, fill)`,
`vec_new()`.

**Read:** `arr[i]` returns the element at index `i`; `len(arr)` returns
the element count.

**Mutated:** `set arr[i] = value` writes element `i`; `push(arr, value)`
appends; `pop(arr)` removes and returns the last element.

**Runtime errors:** out-of-bounds index; `pop` on empty array; exceeding
65,536 elements.

**Ownership:** copying an array variable aliases the same heap array.
Free with `unsafe free(arr)` when done. Freeing is shallow — elements
that are themselves heap objects are not freed.

---

## Runtime algebraic and ownership types

| Type | Construction and access |
| --- | --- |
| `Closure` | `fn(args) { ... }` literals, `closure_new(function_name, captures)`, `closure_function`, `unsafe closure_captures` |
| `Sum` | `sum_new(tag[, payload])`, `sum_tag`, `sum_has_payload`, `sum_unwrap` |
| `TaggedUnion` | `tagged_union_new(tag, payload)`, `tagged_union_tag`, `tagged_union_unwrap` |
| `Dyn` | `dyn_new(type_id, vtable_id, value)`, `dyn_type_id`, `dyn_vtable_id`, `dyn_unwrap` |
| `Box` | `box_new`, `box_get`, `box_set` |
| `Char` / `CharBuffer` | `char_new`, `char_buffer_new` |
| `Record` / `Dictionary` | `record_new(struct_value)`, `dictionary_new(map_value)` |
| `Alloc` / `FileDescriptor` | `unsafe alloc_new(type_name, buffer)`, `unsafe fd_new(fd)` |

`Closure` stores a function identity and captures. Invoking a closure uses
normal call syntax (`let f = closure_new("add", [10])`, then `f(7)`).
Captures are prepended to the explicit call arguments.

### Closure literals

`fn(args) { ... }` creates a closure. Captures are automatic and lexical:

```tynra
fn make_counter() {
    let count = 0
    let increment = fn() {
        count = count + 1
        return count
    }
    let decrement = fn() {
        count = count - 1
        return count
    }
    return [increment, decrement]
}

let counters = make_counter()
print counters[0]()   // 1
print counters[0]()   // 2
print counters[1]()   // 1
print counters[0]()   // 2
```

- Closures capture bindings, not copies. Sibling closures created by one
  invocation share each captured binding, mutations persist between calls,
  and mutations in the enclosing function are visible to its closures.
- Each call of the enclosing function creates independent bindings, which
  stay alive after that function returns. Nested closures forward the same
  binding rather than a copy.
- Only bindings that are reassigned somewhere and captured by a nested
  function are stored in shared cells; other captures are copied by value.
  Top-level variables are globals and are always read live.
- Shared captures have no implicit synchronization. Cross-thread sharing
  must follow Tynra's concurrency rules.
- `break` and `continue` inside a closure body cannot target loops of the
  enclosing function, and an enclosing `unsafe` block does not extend into
  the closure body.
- `()` is a postfix operator on any expression, so
  `(fn(x) { return x * 2 })(21)` and `callbacks[0](42)` are valid. A call on
  a new line is not joined to the previous expression. Local bindings
  shadow functions and builtins of the same name in call position.
- Names beginning with `__tynra_closure_` are reserved for compiler-generated
  closure functions and are rejected in declarations and `closure_new`.
- Captured environments are opaque. `closure_captures` requires `unsafe`
  and returns a snapshot of the current captured values.
- Capture counts are validated at construction: a `closure_new` whose
  captures exceed the target function's parameter count fails immediately
  instead of producing a closure that can never be called, and an indirect
  call through a closure reports captured and explicit arguments separately
  when the arity is wrong.
- Source-level captures are validated statically. A free name that is not a
  parameter, an already-declared local, a capture, or a live global fails at
  compile time with a closure-specific message, and a closure over more than
  256 distinct captured bindings is rejected by the compiler.

---

## Generic functions

Function declarations may declare generic parameters. Values remain
**dynamically typed**, so parameters are erased at execution: one function
body serves every runtime instantiation, on the VM and the JIT alike.

```tynra
fn identity<T>(value: T) -> T {
    return value
}
print identity("generic")   // a bare call is valid: types resolve at runtime
```

### Constraint clauses

A generic parameter optionally declares a constraint spelling:

```tynra
fn shared<T: environment_id>(value: T) -> T {
    return value
}
```

Constraints are documentation metadata in v2, not a runtime type table. The
compiler never checks a value against `environment_id` during execution,
keeping the erased execution model intact. The name is retained in `Function`
metadata for tooling, artifact consumers, and the instantiation diagnostics
below.

### Explicit type arguments

A call to a function declared with generic parameters may pass type
arguments: `identity<int, int>(1, 2)`. Arguments are plain identifier
spellings; because values stay dynamically typed, they are validated at
compile time and then erased, leaving an ordinary call. Validation errors
are compile-time diagnostics and never reach the VM or JIT:

- Arity: `Function "pair" declares 2 generic parameter(s), but 1 type
  argument(s) were provided`.
- Constraint spelling: `Type argument "string" does not satisfy the
  constraint "int" of generic parameter "T" on function "identity"`. The
  match is textual; there is no runtime type table, so `f<int, int>` is
  consistent with `T: int` but not with any other spelling.

The syntax is only recognized when the callee name resolves to a function
declared with generic parameters in the current compilation unit. A bare
`f` (without type arguments) always works, and non-generic callees keep the
ordinary expression grammar (`a < b > c` is never a type-argument list).
Module-qualified calls (`ns.f<T>(...)`) do not carry type arguments yet.

Generic declarations and type arguments require running on both backends
identically: the same erased function body executes on the VM and the JIT,
and constraint/parameter metadata roundtrips through JSON and binary
artifacts with unchanged fingerprints.

Literals compile to a single `MakeClosure function_index, capture_count`
instruction; shared bindings use `MakeCell`, `LoadCell` and `StoreCell`.

---

## Generic functions

V2 accepts generic function declarations such as:

```tynra
fn identity<T>(value: T) -> T { return value }
print identity(42)
print identity("text")
```

Generic parameters are currently erased because Tynra has dynamic runtime
values. The compiler records the declared parameters in function metadata and
artifacts, while one runtime body serves all instantiations.

---

## `struct`

Heap-allocated, mutable, named-field record.

**Created by:** struct constructor expression — `StructName(field1, field2, ...)`.
Struct definitions are top-level declarations.

**Read:** `value.field_name` reads a named field.

**Mutated:** `set value.field_name = expr` writes a named field.

**Runtime errors:** accessing a field that does not exist on the struct
definition.

**Ownership:** same as arrays — copying aliases. Free with
`unsafe free(struct_value)`.

---

## `buffer`

Heap-allocated, mutable, zero-initialized byte array. Used for raw
memory operations.

**Created by:** `buffer(size)` — allocates `size` zero bytes. Maximum
size is 1,048,576 (1 MiB).

**Read / mutated:** use raw pointer builtins — `ptr(buf, offset)` to
create a byte pointer, then `unsafe read8/16/32` and
`unsafe write8/16/32` to load and store. All accesses are little-endian
unsigned integers; reads produce `u8`, `u16`, or `u32` runtime values.

**Runtime errors:** out-of-bounds pointer access; buffer exceeds 1 MiB.

**Ownership:** copying a buffer variable aliases the same buffer.
Free with `unsafe free(buf)`.

---

## `cell`

A heap-allocated single-value box. Models an explicit pointer cell.

**Created by:** `alloc(value)` — allocates a cell initialized to `value`.

**Read:** `load(cell)` reads the current value.

**Mutated:** `store(cell, value)` writes `value` and returns it.

**Runtime errors:** using a freed cell.

**Ownership:** copying a cell variable aliases the same cell.
Free with `unsafe free(cell)`.

---

## `pointer` (raw pointer)

A derived alias into a heap object. Can point at an object, an array
element, a struct field, a buffer byte offset, or a cell. `null` is the
null raw pointer literal.

**Created by:**
- `ptr(value)` — object pointer
- `ptr(array, index)` — array element pointer
- `ptr(buffer, offset)` — buffer byte pointer
- `fieldptr(struct_value, "field_name")` — struct field pointer
- `unsafe ptr_at(address)` — reconstruct from numeric address
- `unsafe ptr_add(ptr, offset)` — advance array/buffer pointer
- `null` literal — the null raw pointer

**Read / mutated:** `unsafe ptr_load(ptr)` and `unsafe ptr_store(ptr, value)`.
Multiple unsafe operations can be grouped with `unsafe { ... }`.

**Equality:** use `ptr_eq(a, b)` and `ptr_ne(a, b)`. The `==` and `!=`
operators work only on integers.

**Null check:** `is_null(ptr)` returns `1` for null, `0` otherwise.

**Metadata:** `ptr_kind(ptr)`, `ptr_base(ptr)`, `ptr_offset(ptr)`,
`ptr_field(ptr)`, `ptr_type(ptr)`.

**Runtime errors:** stale base object (freed after pointer was created);
wrong kind; out-of-bounds index or offset; null dereference.

**Ownership:** raw pointers are derived aliases. They do not own the base
object. When the base object is freed, all derived pointers to it become
stale and any access to them is a runtime error.

---

## `null`

The null raw pointer sentinel. Not a type of its own — `null` is a
`pointer` value with a null kind.

**Created by:** the `null` literal keyword.

**Use:** `is_null(ptr)` checks for null. `unsafe ptr_load(null)` is a
runtime error.

---
