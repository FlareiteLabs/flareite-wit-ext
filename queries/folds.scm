; Folding regions for WIT. Each capture's first line stays visible when it is
; folded; a last line that closes it (like `}`) stays visible too.
[
  ; Worlds, interfaces, records, flags, variants, enums, and resources.
  (body)
  ; use x.{...} and include x with {...}
  (definitions)
  (nested_package_definition)
  (param_list)
  (block_comment)
] @fold
