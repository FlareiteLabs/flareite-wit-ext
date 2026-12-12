; Highlighting, adapted from tree-sitter-wit 1.4.0 queries/highlights.scm.
; For the same node the earlier pattern wins, so the specific patterns come
; before the general ones. Apache-2.0 WITH LLVM-exception: see the LICENSE file in
; ../grammars.

; Comments

[
  (line_comment)
  (block_comment)
] @comment

; Literals

(string_literal) @string
; Package and gate versions: wasi:cli@0.2.0, @since(version = 0.2.0).
(version) @string.special
; A fixed-length list's length: list<u8, 4>.
(uint) @number

; Feature gates and external ids: @since(...), @unstable(...),
; @deprecated(...), @external-id("...").

(since_gate
  [
    "@"
    "since"
  ] @attribute)
(unstable_gate
  [
    "@"
    "unstable"
  ] @attribute)
(deprecated_gate
  [
    "@"
    "deprecated"
  ] @attribute)
(external_id
  [
    "@"
    "external-id"
  ] @attribute)

[
  "feature"
  "version"
] @property

(unstable_gate
  feature: (id) @constant)

; Packages, worlds, and interfaces

(decl_head
  (id) @module)
(world_item
  name: (id) @module)
(interface_item
  name: (id) @module)
(use_path
  (id) @module)
(toplevel_use_item
  alias: (id) @module)

; An imported or exported function; otherwise an interface.
(import_item
  name: (id) @function
  (extern_type
    (func_type)))
(export_item
  name: (id) @function
  (extern_type
    (func_type)))
(import_item
  name: (id) @module)
(export_item
  name: (id) @module)

; Functions

(func_item
  name: (id) @function)
(resource_method
  name: (id) @function)
(resource_method
  "constructor" @constructor)
(named_type
  name: (id) @variable.parameter)

; Types

(type_item
  alias: (id) @type)
(record_item
  name: (id) @type)
(flags_items
  name: (id) @type)
(variant_items
  name: (id) @type)
(enum_items
  name: (id) @type)
(resource_item
  name: (id) @type)
; use types.{error, stream as s}: the names used are types.
(use_names_item
  (id) @type)
(alias_item
  (id) @type)
(handle
  (id) @type)
(ty
  (id) @type)

[
  "u8"
  "u16"
  "u32"
  "u64"
  "s8"
  "s16"
  "s32"
  "s64"
  "f32"
  "f64"
  "char"
  "bool"
  "string"
  "tuple"
  "list"
  "option"
  "result"
  "map"
  "borrow"
  "future"
  "stream"
] @type.builtin

; The missing type in result<_, error>.
"_" @variable.builtin

; Fields and cases

(record_field
  name: (id) @property)
(flags_field) @constant
(enum_case) @constant
(variant_case
  name: (id) @constant)

; Keywords

[
  "package"
  "world"
  "interface"
  "type"
  "resource"
  "record"
  "enum"
  "flags"
  "variant"
  "func"
  "static"
  "async"
  "use"
  "include"
  "import"
  "export"
  "as"
  "with"
] @keyword

; Punctuation

"=" @operator

[
  ";"
  ":"
  ","
  "."
  "@"
  "->"
] @punctuation.delimiter

; Not the third / of a /// doc comment.
(decl_head
  "/" @punctuation.delimiter)
(use_path
  "/" @punctuation.delimiter)

[
  "{"
  "}"
  "("
  ")"
  "<"
  ">"
] @punctuation.bracket
