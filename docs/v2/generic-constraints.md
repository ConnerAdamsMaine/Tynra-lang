---
title: Tynra v2 generic constraint specification
status: normative implementation specification
---

# Generic constraint specification

## 1. Scope and compatibility

This specification completes the existing v2 erased-generic design. Generic
parameters remain compile-time metadata and do not create runtime
instantiations, change `RuntimeValue`, or add runtime type checks. Existing
unconstrained declarations and calls remain valid. Existing single-name
constraints are the one-atom form of the grammar below. Constraint metadata
continues to round-trip through JSON and binary artifacts; its stored spelling
is canonicalized by the compiler and legacy one-name artifact values remain
valid.

The language continues to be dynamically typed. This specification does not
add inference, check ordinary value expressions against parameter annotations,
or change execution behavior on the VM, JIT, or other backends.

## 2. Syntax

A generic parameter may have one Boolean constraint expression:

```tynra
fn select<T: (i64 | String) & !Null>(value: T) { return value }
```

The expression grammar is:

```text
constraint  := disjunction
 disjunction := conjunction ("|" conjunction)*
 conjunction := unary ("&" unary)*
 unary       := "!" unary | "(" constraint ")" | type_name
 type_name   := identifier ("::" identifier)*
```

`!` binds most tightly, then `&`, then `|`. Repeated operators associate
left-to-right. Whitespace is insignificant. A constraint is permitted after
one generic parameter name and before its comma or closing `>`.

Type arguments use the same qualified-name grammar and retain the existing
angle-bracket call form. For example:

```tynra
identity<collections::Point>(value)
```

The lexer recognizes `::` as one token. A qualified module member call uses
`namespace::member(...)`; the existing `namespace.member(...)` spelling
remains accepted as a compatibility form. Qualified generic calls use
`namespace::member<T>(...)`. Type arguments are still only interpreted as
such when the callee resolves to a generic function and the complete argument
list is followed by `(`, preserving comparison-expression parsing elsewhere.

## 3. Predicate and satisfaction semantics

A type name in a constraint is an atomic type-identity predicate. Atoms do not
name capabilities, traits, methods, or structural protocols. No built-in
capability vocabulary is implied. Resolution uses the compiler's existing
visible type declarations and built-in type names; module-qualified names
resolve through the importing module's exported struct and enum types. Unresolved and
non-type names are compile-time errors at the atom's source span.

For an explicit type argument `A`, an atom `B` is true exactly when both names
resolve to the same declared type identity. `!`, `&`, and `|` have ordinary
Boolean semantics. A constrained generic call is accepted exactly when each
argument's resolved type identity satisfies its corresponding constraint.
An unconstrained parameter accepts every otherwise-resolved type argument.

This relation is intentionally nominal. It does not compare runtime values,
inspect struct fields, infer subtyping, or recursively unify generic type
constructors. Until generic type declarations are implemented, a type argument
is one declared type name, optionally module-qualified. No aliases are
currently declared by the language; if aliases are introduced, they must
resolve to the aliased declaration identity before satisfaction is evaluated.

The compiler performs constraint checking only for explicit type arguments,
which is the existing instantiation surface. Bare calls remain valid and
retain erased, dynamic execution semantics. Constraint satisfaction emits no
bytecode and imposes no backend-specific behavior.

## 4. Resolution and diagnostics

The compiler resolves the complete candidate type name before evaluating the
predicate tree. Names are resolved in the lexical module's declaration
environment; a qualified name must identify an exported type in the named
import. A function, namespace, inaccessible declaration, or unknown name is
not a type. Resolution failure is diagnosed at the name span and is distinct
from a well-formed predicate that evaluates to false.

A false expression produces a compile diagnostic identifying the type
argument, generic parameter, callee, and canonical constraint expression.
Arity mismatches retain the established arity diagnostic. Malformed syntax,
duplicate generic parameters, unknown types, and type-argument resolution
failures are compile errors. No failure is deferred to runtime.

## 5. Decidability and resource bounds

Constraint evaluation is propositional evaluation over a finite syntax tree
whose atomic values are decided by nominal type-identity comparison. It is
therefore decidable and linear in the number of expression nodes; it does not
perform theorem proving, trait selection, overload resolution, structural
subtyping, or user-code execution.

The parser and artifact verifier must enforce finite limits before recursive
parsing or evaluation:

- maximum nesting depth: 128;
- maximum predicate nodes per parameter: 1,024;
- maximum source/serialized constraint spelling: 16,384 UTF-8 bytes;
- maximum qualified-name segments: 64.

Exceeding any limit is a deterministic compile/artifact diagnostic, never a
panic, unbounded recursion, or silent truncation. Implementations should
short-circuit Boolean evaluation while retaining name-resolution diagnostics:
all names in a source constraint are resolved during compilation, even if a
runtime-independent Boolean branch could otherwise decide the result.

## 6. Artifacts and versioning

Generic constraints remain represented by the existing per-parameter optional
string table. The compiler writes a canonical expression spelling (no
insignificant whitespace, with parentheses only where required to preserve
precedence). A legacy single identifier is interpreted as one atom. Artifact
readers validate syntax, resource bounds, and balanced delimiters before
verification. This metadata extension does not change the erased bytecode or
fingerprint meaning beyond the already-accounted constraint metadata.

## 7. Required compatibility tests

Implementations must cover legacy unconstrained and one-name forms, every
Boolean operator and precedence, nested parentheses, qualified type
resolution, unknown/private/non-type names, exact type identity, accepted and
rejected composite expressions, arity diagnostics, malformed and over-limit
source/artifact constraints, artifact round-trips, and VM/JIT parity for
unchanged erased execution. Qualified module calls without type arguments and
legacy dot calls must remain valid.
