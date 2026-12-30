//! What a resolved package and its dependencies define, kept after the
//! resolve is gone: every interface, world, type, and function, written out
//! as WIT for hover cards, with their documentation and where they're
//! defined.

use std::ops::Range;

use wit_parser::{
  Docs, Function, FunctionKind, Handle, InterfaceId, PackageId, Resolve, Span, Type, TypeDefKind,
  TypeId, TypeOwner, WorldItem, WorldKey,
};

use crate::paths;

/// Where a name is defined: its file and the name's bytes in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loc {
  pub path: String,
  pub range: Range<usize>,
}

fn loc(resolve: &Resolve, span: Span) -> Option<Loc> {
  resolve.source_map.resolve_span(span).map(|at| Loc {
    path: at.path.to_owned(),
    range: at.range,
  })
}

#[derive(Debug, Clone, Default)]
pub struct Model {
  /// The package checked first, if it resolved; then its dependencies.
  pub packages: Vec<Package>,
}

#[derive(Debug, Clone)]
pub struct Package {
  /// `namespace:name`, without the version.
  pub name: String,
  pub version: Option<String>,
  pub docs: Option<String>,
  /// The package checked, not a dependency.
  pub main: bool,
  pub interfaces: Vec<Interface>,
  pub worlds: Vec<World>,
  /// The files its interfaces and worlds are in.
  pub files: Vec<String>,
}

impl Package {
  /// `namespace:name@version`.
  pub fn id(&self) -> String {
    match &self.version {
      Some(version) => format!("{}@{version}", self.name),
      None => self.name.clone(),
    }
  }

  /// A path to one of its interfaces or worlds, as `use` writes it.
  pub fn path(&self, item: &str) -> String {
    match &self.version {
      Some(version) => format!("{}/{item}@{version}", self.name),
      None => format!("{}/{item}", self.name),
    }
  }
}

#[derive(Debug, Clone)]
pub struct Interface {
  pub name: String,
  pub docs: Option<String>,
  pub loc: Option<Loc>,
  pub types: Vec<Item>,
  pub functions: Vec<Item>,
}

#[derive(Debug, Clone)]
pub struct World {
  pub name: String,
  pub docs: Option<String>,
  pub loc: Option<Loc>,
  pub imports: Vec<Item>,
  pub exports: Vec<Item>,
  pub types: Vec<Item>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
  Record,
  Variant,
  Enum,
  Flags,
  Resource,
  /// `type x = ...`
  Alias,
  Function,
  Method,
  Static,
  Constructor,
  /// An interface a world imports or exports.
  Interface,
}

#[derive(Debug, Clone)]
pub struct Item {
  pub name: String,
  pub kind: Kind,
  /// As WIT writes it.
  pub definition: String,
  pub docs: Option<String>,
  /// Where a type `use`d from another interface is defined: `ns:pkg/x@1.0.0`.
  pub origin: Option<String>,
  /// A record's fields, a variant's or enum's cases, a flags' flags.
  pub members: Vec<Member>,
  /// The resource a method, static function, or constructor is of.
  pub resource: Option<String>,
  /// Where it's defined; a used type's is the original's.
  pub loc: Option<Loc>,
}

#[derive(Debug, Clone)]
pub struct Member {
  pub name: String,
  /// `x: u32`, `some(string)`, or `read`.
  pub definition: String,
  pub docs: Option<String>,
  pub loc: Option<Loc>,
}

fn docs(docs: &Docs) -> Option<String> {
  docs
    .contents
    .as_ref()
    .map(|text| text.trim().to_owned())
    .filter(|text| !text.is_empty())
}

/// A type as it's written where it's used.
pub fn type_ref(resolve: &Resolve, ty: &Type) -> String {
  match ty {
    Type::Bool => "bool".into(),
    Type::U8 => "u8".into(),
    Type::U16 => "u16".into(),
    Type::U32 => "u32".into(),
    Type::U64 => "u64".into(),
    Type::S8 => "s8".into(),
    Type::S16 => "s16".into(),
    Type::S32 => "s32".into(),
    Type::S64 => "s64".into(),
    Type::F32 => "f32".into(),
    Type::F64 => "f64".into(),
    Type::Char => "char".into(),
    Type::String => "string".into(),
    Type::ErrorContext => "error-context".into(),
    Type::Id(id) => {
      let def = &resolve.types[*id];
      match &def.name {
        Some(name) => name.clone(),
        None => kind_ref(resolve, &def.kind),
      }
    }
  }
}

fn name_of(resolve: &Resolve, id: TypeId) -> String {
  type_ref(resolve, &Type::Id(id))
}

/// An anonymous type, such as `list<u8>`.
fn kind_ref(resolve: &Resolve, kind: &TypeDefKind) -> String {
  let ty = |ty: &Type| type_ref(resolve, ty);
  match kind {
    TypeDefKind::List(t) => format!("list<{}>", ty(t)),
    TypeDefKind::FixedLengthList(t, n) => format!("list<{}, {n}>", ty(t)),
    TypeDefKind::Map(k, v) => format!("map<{}, {}>", ty(k), ty(v)),
    TypeDefKind::Option(t) => format!("option<{}>", ty(t)),
    TypeDefKind::Result(r) => match (&r.ok, &r.err) {
      (None, None) => "result".into(),
      (Some(ok), None) => format!("result<{}>", ty(ok)),
      (None, Some(err)) => format!("result<_, {}>", ty(err)),
      (Some(ok), Some(err)) => format!("result<{}, {}>", ty(ok), ty(err)),
    },
    TypeDefKind::Tuple(t) => format!(
      "tuple<{}>",
      t.types.iter().map(ty).collect::<Vec<_>>().join(", ")
    ),
    TypeDefKind::Handle(Handle::Own(id)) => name_of(resolve, *id),
    TypeDefKind::Handle(Handle::Borrow(id)) => format!("borrow<{}>", name_of(resolve, *id)),
    TypeDefKind::Future(None) => "future".into(),
    TypeDefKind::Future(Some(t)) => format!("future<{}>", ty(t)),
    TypeDefKind::Stream(None) => "stream".into(),
    TypeDefKind::Stream(Some(t)) => format!("stream<{}>", ty(t)),
    TypeDefKind::Type(t) => ty(t),
    other => other.as_str().into(),
  }
}

fn params(resolve: &Resolve, function: &Function, skip_self: bool) -> String {
  function
    .params
    .iter()
    .skip(usize::from(skip_self))
    .map(|p| format!("{}: {}", p.name, type_ref(resolve, &p.ty)))
    .collect::<Vec<_>>()
    .join(", ")
}

/// `name: func(a: u32) -> string`, as an interface declares it.
pub fn signature(resolve: &Resolve, function: &Function) -> String {
  let result = |function: &Function| {
    function
      .result
      .as_ref()
      .map(|ty| format!(" -> {}", type_ref(resolve, ty)))
      .unwrap_or_default()
  };
  let name = function.item_name();
  let (keyword, skip_self) = match &function.kind {
    FunctionKind::Constructor(_) => {
      // A constructor's result is the resource, unless it can fail.
      let fallible = matches!(
        function.result,
        Some(Type::Id(id)) if matches!(resolve.types[id].kind, TypeDefKind::Result(_))
      );
      let result = if fallible {
        result(function)
      } else {
        String::new()
      };
      return format!("constructor({}){result}", params(resolve, function, false));
    }
    FunctionKind::AsyncFreestanding => ("async func", false),
    FunctionKind::Method(_) | FunctionKind::MethodGetter(_) | FunctionKind::MethodSetter(_) => {
      ("func", true)
    }
    FunctionKind::AsyncMethod(_) => ("async func", true),
    FunctionKind::Static(_) | FunctionKind::StaticGetter(_) | FunctionKind::StaticSetter(_) => {
      ("static func", false)
    }
    FunctionKind::AsyncStatic(_) => ("static async func", false),
    _ => ("func", false),
  };
  format!(
    "{name}: {keyword}({}){}",
    params(resolve, function, skip_self),
    result(function)
  )
}

/// The resource a function belongs to, if it's a method, static function,
/// or constructor.
fn resource_of(function: &Function) -> Option<TypeId> {
  match function.kind {
    FunctionKind::Method(id)
    | FunctionKind::AsyncMethod(id)
    | FunctionKind::MethodGetter(id)
    | FunctionKind::MethodSetter(id)
    | FunctionKind::Static(id)
    | FunctionKind::AsyncStatic(id)
    | FunctionKind::StaticGetter(id)
    | FunctionKind::StaticSetter(id)
    | FunctionKind::Constructor(id) => Some(id),
    _ => None,
  }
}

fn function_item(resolve: &Resolve, function: &Function) -> Item {
  let resource = resource_of(function).map(|id| name_of(resolve, id));
  let kind = match function.kind {
    FunctionKind::Constructor(_) => Kind::Constructor,
    FunctionKind::Static(_)
    | FunctionKind::AsyncStatic(_)
    | FunctionKind::StaticGetter(_)
    | FunctionKind::StaticSetter(_) => Kind::Static,
    _ if resource.is_some() => Kind::Method,
    _ => Kind::Function,
  };
  Item {
    name: function.item_name().to_owned(),
    kind,
    definition: signature(resolve, function),
    docs: docs(&function.docs),
    origin: None,
    members: Vec::new(),
    resource,
    loc: loc(resolve, function.span),
  }
}

/// Where a type is defined: `ns:pkg/iface@1.0.0`, or a world's `ns:pkg/world`.
fn owner_path(resolve: &Resolve, owner: TypeOwner) -> Option<String> {
  match owner {
    TypeOwner::Interface(id) => resolve.id_of(id),
    TypeOwner::World(id) => {
      let world = &resolve.worlds[id];
      Some(resolve.id_of_name(world.package?, &world.name))
    }
    TypeOwner::None => None,
  }
}

fn indent(lines: &[String]) -> String {
  lines
    .iter()
    .map(|line| format!("  {line}\n"))
    .collect::<String>()
}

/// A named type's item: its definition written out in full.
fn type_item(resolve: &Resolve, id: TypeId, functions: &[&Function]) -> Item {
  let def = &resolve.types[id];
  let name = def.name.clone().unwrap_or_default();
  let mut item = Item {
    name: name.clone(),
    kind: Kind::Alias,
    definition: String::new(),
    docs: docs(&def.docs),
    origin: None,
    members: Vec::new(),
    resource: None,
    loc: loc(resolve, def.span),
  };
  let ty = |t: &Type| type_ref(resolve, t);
  match &def.kind {
    // `use x.{name}`: the definition is the original's.
    TypeDefKind::Type(Type::Id(other))
      if resolve.types[*other].name.is_some() && resolve.types[*other].owner != def.owner =>
    {
      let mut original = type_item(resolve, *other, &[]);
      original.origin = owner_path(resolve, resolve.types[*other].owner);
      if original.kind == Kind::Resource {
        // Its methods, from the interface that defines it.
        if let TypeOwner::Interface(owner) = resolve.types[*other].owner {
          let functions: Vec<&Function> = resolve.interfaces[owner].functions.values().collect();
          let origin = original.origin.take();
          original = type_item(resolve, *other, &functions);
          original.origin = origin;
        }
      }
      original.name = name;
      return original;
    }
    TypeDefKind::Record(record) => {
      item.kind = Kind::Record;
      item.members = record
        .fields
        .iter()
        .map(|f| Member {
          name: f.name.clone(),
          definition: format!("{}: {}", f.name, ty(&f.ty)),
          docs: docs(&f.docs),
          loc: loc(resolve, f.span),
        })
        .collect();
    }
    TypeDefKind::Variant(variant) => {
      item.kind = Kind::Variant;
      item.members = variant
        .cases
        .iter()
        .map(|c| Member {
          name: c.name.clone(),
          definition: match &c.ty {
            Some(t) => format!("{}({})", c.name, ty(t)),
            None => c.name.clone(),
          },
          docs: docs(&c.docs),
          loc: loc(resolve, c.span),
        })
        .collect();
    }
    TypeDefKind::Enum(e) => {
      item.kind = Kind::Enum;
      item.members = e
        .cases
        .iter()
        .map(|c| Member {
          name: c.name.clone(),
          definition: c.name.clone(),
          docs: docs(&c.docs),
          loc: loc(resolve, c.span),
        })
        .collect();
    }
    TypeDefKind::Flags(flags) => {
      item.kind = Kind::Flags;
      item.members = flags
        .flags
        .iter()
        .map(|f| Member {
          name: f.name.clone(),
          definition: f.name.clone(),
          docs: docs(&f.docs),
          loc: loc(resolve, f.span),
        })
        .collect();
    }
    TypeDefKind::Resource => item.kind = Kind::Resource,
    kind => {
      item.definition = format!("type {name} = {}", kind_ref(resolve, kind));
      return item;
    }
  }
  let keyword = match item.kind {
    Kind::Record => "record",
    Kind::Variant => "variant",
    Kind::Enum => "enum",
    Kind::Flags => "flags",
    _ => "resource",
  };
  let lines: Vec<String> = if item.kind == Kind::Resource {
    functions
      .iter()
      .filter(|f| resource_of(f) == Some(id))
      .map(|f| format!("{};", signature(resolve, f)))
      .collect()
  } else {
    item
      .members
      .iter()
      .map(|m| format!("{},", m.definition))
      .collect()
  };
  item.definition = if lines.is_empty() && item.kind == Kind::Resource {
    format!("resource {name}")
  } else {
    format!("{keyword} {name} {{\n{}}}", indent(&lines))
  };
  item
}

fn interface(resolve: &Resolve, id: InterfaceId) -> Interface {
  let iface = &resolve.interfaces[id];
  let functions: Vec<&Function> = iface.functions.values().collect();
  Interface {
    name: iface.name.clone().unwrap_or_default(),
    docs: docs(&iface.docs),
    loc: loc(resolve, iface.span),
    types: iface
      .types
      .values()
      .map(|&ty| type_item(resolve, ty, &functions))
      .collect(),
    functions: functions
      .iter()
      .map(|f| function_item(resolve, f))
      .collect(),
  }
}

fn world_items(
  resolve: &Resolve,
  items: &wit_parser::IndexMap<WorldKey, WorldItem>,
  keyword: &str,
  types: &mut Vec<Item>,
) -> Vec<Item> {
  let mut found = Vec::new();
  for (key, item) in items {
    match item {
      WorldItem::Function(function) => {
        let mut entry = function_item(resolve, function);
        entry.definition = format!("{keyword} {}", entry.definition);
        found.push(entry);
      }
      WorldItem::Interface {
        id, docs: own, span, ..
      } => {
        let iface = &resolve.interfaces[*id];
        // Where the interface is: an inline one's is the import's or
        // export's name.
        let at = match resolve.id_of(*id) {
          Some(_) => loc(resolve, iface.span),
          None => loc(resolve, *span),
        };
        let (name, definition) = match key {
          WorldKey::Name(name) => {
            let target = match resolve.id_of(*id) {
              Some(path) => path,
              None => {
                let lines: Vec<String> = iface
                  .functions
                  .values()
                  .map(|f| format!("{};", signature(resolve, f)))
                  .collect();
                format!("interface {{\n{}}}", indent(&lines))
              }
            };
            (name.clone(), format!("{keyword} {name}: {target}"))
          }
          WorldKey::Interface(_) => {
            let path = resolve.id_of(*id).unwrap_or_default();
            (
              iface.name.clone().unwrap_or_default(),
              format!("{keyword} {path};"),
            )
          }
        };
        found.push(Item {
          name,
          kind: Kind::Interface,
          definition,
          docs: docs(own).or_else(|| docs(&iface.docs)),
          origin: None,
          members: Vec::new(),
          resource: None,
          loc: at,
        });
      }
      WorldItem::Type { id, .. } => types.push(type_item(resolve, *id, &[])),
    }
  }
  found
}

impl Model {
  /// What `resolve` holds, with `main` first.
  pub fn new(resolve: &Resolve, main: Option<PackageId>) -> Model {
    let mut ids: Vec<PackageId> = main.into_iter().collect();
    ids.extend(
      resolve
        .packages
        .iter()
        .map(|(id, _)| id)
        .filter(|id| Some(*id) != main),
    );
    let packages = ids
      .into_iter()
      .map(|id| {
        let package = &resolve.packages[id];
        let mut files: Vec<String> = Vec::new();
        let spans = package
          .interfaces
          .values()
          .map(|&i| resolve.interfaces[i].span)
          .chain(package.worlds.values().map(|&w| resolve.worlds[w].span));
        for at in spans.filter_map(|span| loc(resolve, span)) {
          if !files.contains(&at.path) {
            files.push(at.path);
          }
        }
        Package {
          name: format!("{}:{}", package.name.namespace, package.name.name),
          version: package.name.version.as_ref().map(|v| v.to_string()),
          docs: docs(&package.docs),
          main: Some(id) == main,
          interfaces: package
            .interfaces
            .values()
            .map(|&i| interface(resolve, i))
            .collect(),
          worlds: package
            .worlds
            .values()
            .map(|&w| {
              let world = &resolve.worlds[w];
              let mut types = Vec::new();
              let imports = world_items(resolve, &world.imports, "import", &mut types);
              let exports = world_items(resolve, &world.exports, "export", &mut types);
              World {
                name: world.name.clone(),
                docs: docs(&world.docs),
                loc: loc(resolve, world.span),
                imports,
                exports,
                types,
              }
            })
            .collect(),
          files,
        }
      })
      .collect();
    Model { packages }
  }

  pub fn main(&self) -> Option<&Package> {
    self.packages.first().filter(|p| p.main)
  }

  /// A package by `namespace:name`, of `version` if it's given.
  pub fn package(&self, name: &str, version: Option<&str>) -> Option<&Package> {
    let named = |p: &&Package| p.name == name;
    match version {
      Some(version) => self
        .packages
        .iter()
        .filter(named)
        .find(|p| p.version.as_deref() == Some(version))
        .or_else(|| self.packages.iter().find(named)),
      None => self.packages.iter().find(named),
    }
  }

  /// The package `path`'s file is part of.
  pub fn home_of(&self, path: &str) -> Option<&Package> {
    self
      .packages
      .iter()
      .find(|p| p.files.iter().any(|f| paths::same(f, path)))
  }

  /// The package of a path (`ns:pkg/name@1.0.0`) and the name in it; `home`
  /// (or the main package) for a bare name.
  fn place<'a, 'p>(
    &'a self,
    home: Option<&'a Package>,
    path: &'p str,
  ) -> Option<(&'a Package, &'p str)> {
    match path.split_once('/') {
      Some((package, rest)) => {
        let (name, version) = match rest.split_once('@') {
          Some((name, version)) => (name, Some(version)),
          None => (rest, None),
        };
        let package = package.split('@').next().unwrap_or(package);
        Some((self.package(package, version)?, name))
      }
      None => Some((home.or_else(|| self.main())?, path.split('@').next().unwrap_or(path))),
    }
  }

  /// An interface by its path (`ns:pkg/name`, with or without a version), or
  /// by name in `home` (or the main package).
  pub fn interface_in<'a>(
    &'a self,
    home: Option<&'a Package>,
    path: &str,
  ) -> Option<(&'a Package, &'a Interface)> {
    let (package, name) = self.place(home, path)?;
    let found = package.interfaces.iter().find(|i| i.name == name)?;
    Some((package, found))
  }

  /// A world, as `interface_in` finds interfaces.
  pub fn world_in<'a>(
    &'a self,
    home: Option<&'a Package>,
    path: &str,
  ) -> Option<(&'a Package, &'a World)> {
    let (package, name) = self.place(home, path)?;
    let found = package.worlds.iter().find(|w| w.name == name)?;
    Some((package, found))
  }

  /// An interface of the main package by name, or of a package by its path.
  pub fn interface(&self, path: &str) -> Option<(&Package, &Interface)> {
    self.interface_in(None, path)
  }

  /// A world, as `interface` finds interfaces.
  pub fn world(&self, path: &str) -> Option<(&Package, &World)> {
    self.world_in(None, path)
  }
}

#[cfg(test)]
mod tests {
  use crate::analysis::{Source, analyze};

  use super::*;

  pub fn model(text: &str) -> Model {
    let analysis = analyze(
      &[Source {
        path: "/w/a.wit".into(),
        text: text.into(),
      }],
      &[],
    );
    assert!(analysis.problems.is_empty(), "{:?}", analysis.problems);
    analysis.model.expect("resolved")
  }

  #[test]
  fn definitions_are_written_as_wit() {
    let model = model(
      "package a:b@1.0.0;
/// Shared types.
interface types {
  /// A point.
  record point { x: s32, y: s32 }
  variant shape { circle(f32), none }
  type bytes = list<u8>;
  resource file {
    constructor(path: string);
    /// Reads.
    read: func(len: u64) -> result<bytes, string>;
    open: static func(path: string) -> file;
  }
  get: async func(p: borrow<file>) -> option<tuple<u8, char>>;
}
interface user {
  use types.{point, file};
}
world app {
  import types;
  import log: func(msg: string);
  export run: interface { go: func(); }
}
",
    );
    let package = model.main().expect("main");
    assert_eq!(package.id(), "a:b@1.0.0");
    let (_, types) = model.interface("types").expect("types");
    assert_eq!(types.docs.as_deref(), Some("Shared types."));
    let find = |name: &str| types.types.iter().find(|t| t.name == name).expect(name);
    assert_eq!(
      find("point").definition,
      "record point {\n  x: s32,\n  y: s32,\n}"
    );
    assert_eq!(find("point").docs.as_deref(), Some("A point."));
    assert_eq!(find("shape").members[0].definition, "circle(f32)");
    assert_eq!(find("bytes").definition, "type bytes = list<u8>");
    assert_eq!(
      find("file").definition,
      "resource file {\n  constructor(path: string);\n  read: func(len: u64) -> result<bytes, string>;\n  open: static func(path: string) -> file;\n}"
    );
    let get = types
      .functions
      .iter()
      .find(|f| f.name == "get")
      .expect("get");
    assert_eq!(
      get.definition,
      "get: async func(p: borrow<file>) -> option<tuple<u8, char>>"
    );
    let read = types
      .functions
      .iter()
      .find(|f| f.name == "read")
      .expect("read");
    assert_eq!(read.kind, Kind::Method);
    assert_eq!(read.resource.as_deref(), Some("file"));
    assert_eq!(read.docs.as_deref(), Some("Reads."));

    // Used types show where they're from.
    let (_, user) = model.interface("a:b/user@1.0.0").expect("user");
    let point = user
      .types
      .iter()
      .find(|t| t.name == "point")
      .expect("point");
    assert_eq!(point.origin.as_deref(), Some("a:b/types@1.0.0"));
    assert_eq!(point.kind, Kind::Record);
    let file = user.types.iter().find(|t| t.name == "file").expect("file");
    assert!(
      file.definition.contains("constructor("),
      "{}",
      file.definition
    );

    let (_, app) = model.world("app").expect("app");
    let names: Vec<&str> = app.imports.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, ["types", "log"]);
    assert_eq!(app.imports[1].definition, "import log: func(msg: string)");
    assert_eq!(app.imports[0].definition, "import a:b/types@1.0.0;");
    assert!(
      app.exports[0]
        .definition
        .starts_with("export run: interface {")
    );
  }
}
