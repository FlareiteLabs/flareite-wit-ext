; What Go to Symbol lists, and where Go to Definition goes. Each definition
; captures the whole thing as @definition.<kind> and its name as @name;
; @reference marks names that may refer to one.

(world_item
  name: (id) @name) @definition.module
(interface_item
  name: (id) @name) @definition.interface
; import name: func(...); is a function, import name: interface {...} or
; import name: some:pkg/iface; an interface.
(import_item
  name: (id) @name
  (extern_type
    (func_type))) @definition.function
(export_item
  name: (id) @name
  (extern_type
    (func_type))) @definition.function
(import_item
  name: (id) @name
  (extern_type
    [
      (body)
      (use_path)
    ])) @definition.interface
(export_item
  name: (id) @name
  (extern_type
    [
      (body)
      (use_path)
    ])) @definition.interface

(type_item
  alias: (id) @name) @definition.typeParameter
(record_item
  name: (id) @name) @definition.struct
(flags_items
  name: (id) @name) @definition.enum
(variant_items
  name: (id) @name) @definition.enum
(enum_items
  name: (id) @name) @definition.enum
(resource_item
  name: (id) @name) @definition.class

(func_item
  name: (id) @name) @definition.function
(resource_method
  "constructor" @name) @definition.constructor
; name: static func(...)
(resource_method
  name: (id) @name) @definition.method
(record_field
  name: (id) @name) @definition.field
(flags_field) @name @definition.enumMember
(enum_case) @name @definition.enumMember
(variant_case
  name: (id) @name) @definition.enumMember

; Names in types refer to types.
(ty
  (id) @reference.struct)
(handle
  (id) @reference.class)
(use_path
  (id) @reference.interface)
(id) @reference
