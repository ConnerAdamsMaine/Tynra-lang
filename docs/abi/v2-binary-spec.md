# Tynra v2 deterministic binary ABI

Status: experimental v2.0 draft  
Canonical header: `crates/tynra_core/include/tynra_v2.h`

## 1. Scope and invariants

The protocol transports exactly one request or response frame per raw ABI
call. It uses no native C layout on the wire. Every multibyte integer and every
IEEE-754 bit pattern is little-endian, independent of host endianness.

Implementations must parse fields from their documented byte offsets. Casting
wire bytes to a C struct, Rust `repr(C)` struct, or packed struct is forbidden.
All additions, multiplications, integer conversions, and pointer-range checks
must be checked before a slice is formed or VM state is accessed.

The v2.0 implementation limit is 67,108,864 bytes per complete frame. A host
may enforce a smaller documented limit.

## 2. Frame header

```text
     0                   1                   2                   3
     0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1
    +-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
00  |                    magic = ASCII "TLV2"                       |
    +-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
04  | schema_major | schema_minor | header_length |     opcode      |
    +-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
0C  |                            flags                              |
    +-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
10  |                            status                             |
    +-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
14  |                        payload_length                         |
    +-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
18  |                                                               |
    +                        correlation_id                         +
1C  |                                                               |
    +-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
```

| Offset | Size | Type | Field | Rule |
| ---: | ---: | --- | --- | --- |
| `0x00` | 4 | bytes | magic | Exactly `54 4c 56 32` (`TLV2`). |
| `0x04` | 2 | u16 | schema_major | Exactly 2 for this specification. |
| `0x06` | 2 | u16 | schema_minor | Decoder accepts a supported minor version only. |
| `0x08` | 2 | u16 | header_length | Exactly 32 in v2.0. |
| `0x0a` | 2 | u16 | opcode | Operation identifier. |
| `0x0c` | 4 | u32 | flags | Bit 0 is `RESPONSE`; remaining bits must be zero. |
| `0x10` | 4 | u32 | status | Zero in requests; response result in responses. |
| `0x14` | 4 | u32 | payload_length | Bytes following the header, excluding the header. |
| `0x18` | 8 | u64 | correlation_id | Opaque host value copied into the response. |

The complete frame length is exactly `header_length + payload_length`. There
is no trailing frame padding and no concatenation of frames inside one call.
A request has `flags == 0` and `status == 0`. A response has flag bit 0 set and
mirrors the request's opcode and correlation ID.

## 3. Status model

The C function result reports whether the boundary operation itself completed.
`TYNRA_STATUS_OK` means a syntactically valid response frame was written. The
response header's status field reports protocol, application, or VM failure.
Consequently an unknown but well-formed opcode produces a response frame whose
status is `TYNRA_STATUS_UNKNOWN_OPCODE`, while the C function returns OK.

Boundary failures that prevent a trustworthy response—invalid pointers,
overlap, an invalid frame, an invalid runtime handle, or insufficient output
capacity—are returned directly. No response is produced for them.

| Code | Name | Meaning |
| ---: | --- | --- |
| 0 | `OK` | Success. |
| 1 | `INVALID_ARGUMENT` | Invalid ABI descriptor, length, pointer rule, or overlap. |
| 2 | `INVALID_FRAME` | Malformed, truncated, noncanonical, or overlong wire data. |
| 3 | `UNSUPPORTED_VERSION` | Unsupported schema major or minor. |
| 4 | `UNKNOWN_OPCODE` | Opcode is not implemented. |
| 5 | `BUFFER_TOO_SMALL` | Output is unchanged; `out_written` is the minimum safe dispatch capacity. |
| 6 | `INVALID_HANDLE` | Zero, malformed, inactive, or foreign handle. |
| 7 | `STALE_HANDLE` | Slot exists but its generation does not match. |
| 8 | `OUT_OF_MEMORY` | Runtime or optional pool capacity is exhausted. |
| 9 | `VM_TRAP` | Tynra execution trapped. |
| 10 | `INTERNAL` | Runtime invariant or synchronization failure. |
| 11 | `PANIC` | A Rust panic was caught before crossing the C ABI. |
| 12 | `BUSY` | Resource has outstanding children, such as owned buffers. |
| 13 | `INVALID_ARTIFACT` | Binary artifact container or verified bytecode is invalid. |

When a response status is nonzero, its payload begins with this fixed detail:

```text
offset  size  field
0x00      2   domain          (1 = protocol, 2 = VM, 3 = host integration)
0x02      2   reserved        (zero)
0x04      4   detail_code
0x08      8   fault_offset    (UINT64_MAX when no byte offset applies)
0x10      N   optional opcode-defined detail
```

## 4. Value records

Successful value payloads contain zero or more records. Each record begins on
an eight-byte boundary relative to the containing payload.

```text
offset  size  field
0x00      2   value_tag
0x02      2   value_flags       (always zero)
0x04      4   value_length      (value bytes only)
0x08      8   auxiliary         (tag-specific)
0x10      N   value bytes
          P   zero bytes until the next eight-byte boundary
```

`value_length` excludes both the 16-byte value header and padding. All padding
must be zero. Unknown tags or flags are rejected rather than ignored.

| Tag | Name | Value bytes | Auxiliary |
| ---: | --- | --- | --- |
| 0 | Null | none | zero |
| 1 | Bool | one byte, exactly 0 or 1 | zero |
| 2–5 | u8/u16/u32/u64 | fixed-width LE integer | zero |
| 6–9 | i8/i16/i32/i64 | fixed-width two's-complement LE integer | zero |
| 10–11 | f32/f64 | IEEE-754 binary bits in LE order | zero |
| 12 | Bytes | uninterpreted bytes | zero |
| 13 | UTF-8 | shortest-form valid UTF-8, no terminator | zero |
| 14 | Handle | none | nonzero opaque 64-bit handle |
| 15 | Enum | u32 discriminant, zero u32 reserved, then zero or one value record | schema/type ID |
| 16 | Slice | u64 element count followed by packed elements | fixed-width element tag |
| 17 | Sequence | concatenated value records | record count |
| 18 | Unit | none | zero |

Floating-point values preserve their exact IEEE bit patterns. Protocol
serialization itself performs no textual conversion. Language bindings that
cannot preserve NaN payloads must use the canonical quiet NaNs `0x7fc00000`
and `0x7ff8000000000000` when encoding newly created NaNs.

Slice elements may be Bool, integer, float, or Handle. Their element width is
implied by the auxiliary tag; no per-element padding is present. A sequence is
used for variable-width or heterogeneous values. Nesting is bounded to 32.

A `VM_INVOKE` heap array marshals as one Slice record when its elements are
all scalar values of a single wire type; arrays mixing scalar types, or
carrying strings, buffers, handles or nested aggregates, are not marshalled
and report `INVALID_ARGUMENT`. Handle elements likewise stay unmarshalled:
they are VM-local references (section 6), never wire values. The runtime
carries no element type for an empty array, so empty arrays marshal with the
canonical U8 element tag; decoders must accept any valid element tag when the
count is zero.

Schema minor 1 adds the Unit record (tag 18), the wire image of the language's
`unit` value; it is distinct from Null (tag 0), which models explicit absence.
A decoder that does not implement minor 1 rejects it as an unknown tag.

Schema minor 2 gives `VM_INVOKE` a canonical success envelope: its response
payload is exactly one Sequence record (tag 17) whose auxiliary field is the
record count — zero or one invocation result record followed by one UTF-8
record of the invoked function's stdout. Nothing printed is the zero-length
UTF-8 payload form. The encoded envelope is the response payload measured
against the opcode's result-size budget ([v2-opcodes.md](v2-opcodes.md),
`VM_INVOKE`); stdout printed before a trap is not returned. A decoder that
does not implement minor 2 still sees an ordinary Sequence record; bindings
read the envelope with an opcode-specific success reader.

### Binding requirements

- C and C++ use the fixed-width declarations in `tynra_v2.h`; C++ callers
  receive the same `extern "C"` symbols and must not allow exceptions across
  them.
- Python bindings use `ctypes.c_uint64` (or an equivalent CFFI type) for both
  handle kinds and keep the backing request and response objects alive for the
  entire raw call.
- JavaScript bindings represent handles and other u64 fields as `BigInt` and
  use `DataView` operations with `littleEndian=true`. A Node `Buffer` or typed
  array view must preserve its byte offset when converted to an `ArrayBuffer`
  view.
- Bindings may copy wire bytes into language-managed storage, but neither the
  runtime nor a binding may retain a borrowed C buffer after the call returns.

Reference C, Python, and Node implementations live under
`sdk/bindings/` and are checked against the committed golden vectors.

Schema minor 3 adds `Char` (tag 19): exactly four little-endian bytes
containing a Unicode scalar value as `u32`, with auxiliary zero. Values in the
surrogate range `U+D800`–`U+DFFF` and values above `U+10FFFF` are malformed.
The tag can also serve as a packed Slice element only if a later schema minor
explicitly adds that rule; minor 3 Char values are scalar records only.

Schema minor 4 adds typed `Struct` (tag 20) and `Map` (tag 21) records. The
auxiliary field is the field or entry count. Their value bytes are recursively
encoded value records; nested record padding remains relative to the enclosing
payload and must be zero. Aggregate nesting is limited to 32 levels.

A Struct payload consists of exactly `count` field entries in order. Each
entry is an eight-byte field header (`u16 name_length`, six zero reserved
bytes), the nonempty UTF-8 field name, zero bytes to the next eight-byte
boundary, then exactly one value record. Names are limited to 65,535 UTF-8
bytes and must be unique within the Struct. The wire record intentionally does
not carry a runtime type name; native APIs may retain nominal type identity.

A Map payload consists of exactly `count` ordered key/value pairs, each pair
being two consecutive value records. Keys and values use the same tagged value
rules as every other record. The reference runtime's existing map equality and
key eligibility rules apply after import; if equivalent supported keys occur
more than once in an input Map, lookup resolves to the last occurrence. The
wire preserves entry order, including repeated keys. Empty Structs and Maps
are valid.

Tags and field names are compatibility identifiers, not compiler enum
ordinals or native layouts. New value tags require a schema-minor addition;
unknown tags, reserved nonzero bytes, duplicate Struct names, malformed UTF-8,
truncated nested records, count mismatches, and nonzero padding are rejected.
No unknown field may be silently dropped. The frozen JSON C ABI response
schemas are unchanged: existing JSON endpoints continue to represent heap
objects as opaque heap references. Struct/Map contents cross the C boundary
through these explicitly tagged binary records, not by extending a closed
JSON response object. Native Rust callers use the direct typed
`VmHeapValue::Struct` and `VmHeapValue::Map` adapters; they must not serialize
those values to JSON as an intermediate representation.

## 5. Handles and provenance

No VM pointer appears on the wire. `TynraHandle` and `TynraRuntimeHandle` are
opaque nonzero u64 values. The reference implementation divides handles into a
slot component and generation component, but consumers must not inspect them.
Destroying an object invalidates its generation, allowing stale references to
be rejected before VM heap access.

Runtime and object allocations occupy disjoint internal handle domains.
Passing a runtime value to an object operation, or an object value to a runtime
operation, returns `INVALID_HANDLE` without releasing either resource. The
current reference implementation reserves bit 31 of the low slot component for
objects; runtime values leave it clear. The high 32-bit generation component is
unchanged. This encoding remains private, not a client bitfield contract.

Compatibility: domain separation changes generated object numbers, not frame
layouts, handle width, C declarations, symbols or the ABI version. Earlier
untagged object numbers are no longer accepted as object handles. Handles are
live, process-local references: clients must recreate runtimes and objects when
replacing or reloading the library, and must not construct, persist or transfer
handles between library instances. Runtime numeric encoding is unchanged.

Runtime and object slots whose generation reaches `u32::MAX` are permanently
retired on release. Generations never wrap to an earlier identity. Retired
slots are unavailable for allocation; if no usable slots remain, creation
returns `OUT_OF_MEMORY`. This preserves the opaque u64 representation and
trades eventual capacity exhaustion for deterministic stale-handle rejection.

Raw pointers exist only in C ABI buffer descriptors. For every call:

- a null pointer is valid only with a zero length or capacity;
- request, response, and output-length storage must not overlap;
- the runtime borrows host buffers only for the call and never retains them;
- the host must not mutate input or concurrently access output during the call;
- byte buffers require no alignment, but the pointed-to allocation must be live;
- lengths are checked against `usize`, `isize`, the protocol limit, and range
  overflow before Rust slices are formed.

## 6. Ownership and allocation

`tynra_v2_call` uses host-owned request and response allocations. Envelope
parsing and response serialization allocate no transfer buffers. Opcode
execution may allocate explicitly runtime-owned state (for example, a verified
Program) only after response capacity preflight. If response capacity is
insufficient, the function returns `BUFFER_TOO_SMALL`, sets `out_written` to
the minimum safe dispatch capacity, leaves response bytes unchanged, and
performs no opcode side effect. This capacity is exact for non-side-effecting
operations. A side-effecting operation may require a conservative bound large
enough for either its success or error response; on success, `out_written` is
always the actual encoded frame length.

Hosts that prefer runtime-owned transfer storage may explicitly call
`tynra_v2_buffer_acquire`. Such buffers are zero-initialized, tied to one
runtime and owner token, and must be returned exactly once using
`tynra_v2_buffer_release`. A runtime cannot be destroyed while one of its
buffers remains outstanding. A copied or already released descriptor is stale
and must not be dereferenced or released again.

### 6.1 Transfer buffers are experimental (V2-TOKEN-WRAP resolution)

The transfer-buffer pair is **experimental** in 2.x: stable clients and stable
bindings must not call `tynra_v2_buffer_acquire` or
`tynra_v2_buffer_release`. The following ABA/lifetime argument is the
documented resolution of the audited `V2-TOKEN-WRAP` concern.

**Token scheme.** Each successful `buffer_acquire` draws a transfer token from
a process-wide monotonic counter; zero is reserved and never issued. The
release lookup matches exactly one registry slot on the five-way identity
`active && runtime && token && address && capacity`, then deallocates that
exact allocation and deactivates the slot (its token is retained and never
reused, because every subsequent acquire draws the next counter value).

**ABA/lifetime argument.** A release can deallocate memory only when all five
identity fields match a live slot.

1. *Released-then-recycled slot (classic ABA).* A stale descriptor from a
   released buffer can only match a later allocation in the same slot if the
   new allocation carries the **same token**. Tokens are globally unique per
   allocation until the u64 counter wraps after `2^64 - 1` acquisitions
   (~584 years at 10^9 acquisitions/second), at which point acquisition
   fails closed (the returned zero token is rejected by `release_buffer`
   with `INVALID_ARGUMENT`). Within any feasible workload the stale release
   is therefore rejected with `INVALID_HANDLE` even when the allocator reuses
   the address and capacity.
2. *Forged descriptor against a different live slot.* A fabricated descriptor
   cannot match a live slot it never acquired: the token of one allocation
   never equals the token of another, so a forged mix (foreign token, or a
   guessed address under another slot's token) fails the identity match.
   A forged descriptor that does match is byte-identical to the genuine
   descriptor and therefore grants exactly the one legitimate release the
   owner already had — it cannot free a *second* allocation.
3. *Copies and double release.* Release clears the slot immediately; any
   second release (original or copy) finds no matching live slot and returns
   `INVALID_HANDLE` without deallocating.
4. *Runtime scoping.* The runtime handle participates in the identity match;
   a genuine descriptor released under a different runtime is rejected.
5. *Concurrency.* Registry state (slots, tokens, table) is guarded by one
   process-wide mutex; concurrent acquire/release on one runtime serialize
   their table transitions and draw distinct tokens from the atomic counter.

**Caller obligations (unchanged, documented, not memory-safety bugs in the
implementation).** Mutating the data of a live buffer concurrently with its
release, or dereferencing after release, is host misuse; the implementation
never dereferences caller descriptors beyond the identity match and never
deallocates anything but the allocation recorded in the matched slot.

Boundary and concurrency behavior is pinned by
`crates/tynra_core/tests/buffer_transfer.rs` (released copies, double
release, address/capacity reuse with a stale token, forged-token mix,
cross-runtime release, concurrent acquire/release, null and length-mismatched
descriptors).

VM heap objects remain VM-owned. They cross the boundary only as generation-
checked handles and are released through opcode-defined handle operations, not
through a host allocator or C `free`.

## 7. Initial control opcodes

| Opcode | Name | Request | Response |
| ---: | --- | --- | --- |
| `0x0000` | NOP | empty | empty |
| `0x0001` | ABI_INFO | empty | one u32 value containing `major << 16 | minor` |
| `0x0002` | ECHO | canonical value records | identical value records |

The first reserved VM opcodes are `PROGRAM_LOAD` (`0x1000`), `VM_CREATE`
(`0x1001`), `VM_INVOKE` (`0x1002`), and `HANDLE_RELEASE` (`0x1003`). Their
normative payload schemas and side-effect rules are defined in
[`v2-opcodes.md`](v2-opcodes.md). The reference dispatcher implements
`PROGRAM_LOAD`, `VM_CREATE`, `VM_INVOKE`, and `HANDLE_RELEASE`. Until a
dispatcher implements an opcode, it must return a response carrying
`UNKNOWN_OPCODE`; declaration alone never implies implementation. Remaining
stable VM opcodes occupy `0x1004`–`0x7fff`.
Experimental opcodes occupy `0x8000`–`0xffff` and must not be emitted by stable
bindings.

## 8. Required decoder order

1. Validate ABI descriptors, numeric conversions, and non-overlap.
2. Validate runtime handle generation.
3. Check the 32-byte minimum and frame limit.
4. Check magic, version, header length, request flags, and request status.
5. Checked-add header and payload lengths and require an exact input length.
6. Validate every value record, reserved byte, UTF-8 sequence, count, nesting
   limit, and zero-padding byte.
7. Determine response size and verify output capacity.
8. Only then dispatch an opcode or expose values to the VM.

No panic, C++ exception, Rust reference, allocator object, or borrowed pointer
may cross the ABI boundary.
