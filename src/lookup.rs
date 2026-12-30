//! What a name in a WIT document refers to, in the last model its package
//! resolved: a type, function, member, interface, world, or package. Hover
//! shows what it finds; definitions and references go where it's defined.

use std::ops::Range;

use crate::context::{self, Block, BlockKind, Cursor};
use crate::model::{Interface, Item, Kind, Loc, Member, Model, Package, World};

#[derive(Debug, Clone, Copy)]
pub enum Found<'m> {
  /// A type, function, or a world's import or export.
  Item(&'m Item),
  /// A field, case, or flag, and its type.
  Member(&'m Item, &'m Member),
  Interface(&'m Package, &'m Interface),
  World(&'m Package, &'m World),
  Package(&'m Package),
}

impl Found<'_> {
  /// Where it's defined; a package's is found from its files.
  pub fn loc(&self) -> Option<&Loc> {
    match self {
      Found::Item(item) => item.loc.as_ref(),
      Found::Member(_, member) => member.loc.as_ref(),
      Found::Interface(_, iface) => iface.loc.as_ref(),
      Found::World(_, world) => world.loc.as_ref(),
      Found::Package(_) => None,
    }
  }
}

/// A type by name: in `scope` (an interface or world of `home`) first, then
/// anywhere.
pub fn find_type<'m>(
  model: &'m Model,
  home: Option<&'m Package>,
  scope: Option<&Block>,
  name: &str,
) -> Option<&'m Item> {
  let in_scope = scope.and_then(|scope| match scope.kind {
    BlockKind::World => model
      .world_in(home, &scope.name)
      .and_then(|(_, w)| w.types.iter().find(|t| t.name == name)),
    _ => model
      .interface_in(home, &scope.name)
      .and_then(|(_, i)| i.types.iter().find(|t| t.name == name)),
  });
  in_scope.or_else(|| {
    let mut packages = home.into_iter().chain(&model.packages);
    packages.find_map(|p| {
      p.interfaces
        .iter()
        .find_map(|i| i.types.iter().find(|t| t.name == name))
        .or_else(|| {
          p.worlds
            .iter()
            .find_map(|w| w.types.iter().find(|t| t.name == name))
        })
    })
  })
}

/// A path (`ns:pkg/name@1.0.0`) with the name at byte `at` of it: the
/// package if that's on `ns:pkg`, else the interface or world.
fn in_path<'m>(model: &'m Model, path: &str, at: usize) -> Option<Found<'m>> {
  let (package, rest) = path.split_once('/')?;
  let (name, version) = match rest.split_once('@') {
    Some((name, version)) => (name, Some(version)),
    None => (rest, None),
  };
  let found = model.package(package.split('@').next().unwrap_or(package), version)?;
  if at <= package.len() {
    return Some(Found::Package(found));
  }
  if let Some(iface) = found.interfaces.iter().find(|i| i.name == name) {
    return Some(Found::Interface(found, iface));
  }
  let world = found.worlds.iter().find(|w| w.name == name)?;
  Some(Found::World(found, world))
}

/// An interface or world of `home` by name.
fn named<'m>(home: Option<&'m Package>, name: &str) -> Option<Found<'m>> {
  let home = home?;
  if let Some(iface) = home.interfaces.iter().find(|i| i.name == name) {
    return Some(Found::Interface(home, iface));
  }
  let world = home.worlds.iter().find(|w| w.name == name)?;
  Some(Found::World(home, world))
}

/// What the name at `range` of `text` is; `cursor` is where `range` starts,
/// and `home` the package the text is part of (the main one if `None`).
pub fn find<'m>(
  model: &'m Model,
  home: Option<&'m Package>,
  text: &str,
  range: Range<usize>,
  cursor: &Cursor,
) -> Option<Found<'m>> {
  let home = home.or_else(|| model.main());
  let (start, end) = (range.start, range.end);
  let word = text[start..end].trim_start_matches('%');
  if word.is_empty() {
    return None;
  }

  // In a path: a package, interface, or world.
  let path_start = context::run_start(text, start, context::is_path_char);
  let path_end = context::run_end(text, end, context::is_path_char);
  let path = text[path_start..path_end].trim_end_matches(['.', ':']);
  if path.contains('/') {
    return in_path(model, path, start - path_start);
  }
  if path.contains(':') {
    let (name, version) = match path.split_once('@') {
      Some((name, version)) => (name, Some(version)),
      None => (path, None),
    };
    if let Some(package) = model.package(name, version) {
      return Some(Found::Package(package));
    }
  }

  let followed_by_colon = text[end..].trim_start().starts_with(':');
  let statement = context::strip_gates(&cursor.statement);
  let statement = statement.trim();
  let scope = cursor.scope();

  if let Some(block) = cursor.blocks.last() {
    // A field, case, or flag in its type's block.
    let members = matches!(
      block.kind,
      BlockKind::Record | BlockKind::Variant | BlockKind::Enum | BlockKind::Flags
    );
    if members && (statement.is_empty() || statement.ends_with(',')) {
      let item = find_type(model, home, scope, &block.name)?;
      let member = item.members.iter().find(|m| m.name == word)?;
      return Some(Found::Member(item, member));
    }
    // A method in its resource's block.
    if block.kind == BlockKind::Resource
      && (followed_by_colon || word == "constructor")
      && statement.is_empty()
    {
      let (_, iface) = model.interface_in(home, &scope?.name)?;
      let function = iface.functions.iter().find(|f| {
        f.resource.as_deref() == Some(block.name.as_str())
          && (f.name == word || (word == "constructor" && f.kind == Kind::Constructor))
      })?;
      return Some(Found::Item(function));
    }
    // A type a use brings in: `name`, or `name as alias`.
    if let BlockKind::UseList(from) = &block.kind {
      let part = statement.rsplit(',').next().unwrap_or("").trim();
      let name = match part.strip_suffix("as") {
        Some(before) if before.is_empty() || before.ends_with(' ') => {
          before.trim().trim_start_matches('%')
        }
        _ => word,
      };
      let (_, iface) = model.interface_in(home, from)?;
      return iface
        .types
        .iter()
        .find(|t| t.name == name)
        .map(Found::Item);
    }
  }

  // A name a statement defines.
  match statement {
    "record" | "variant" | "enum" | "flags" | "resource" | "type" => {
      return find_type(model, home, scope, word).map(Found::Item);
    }
    "interface" | "world" | "use" | "include" => return named(home, word),
    _ => {}
  }
  // A parameter's name.
  if followed_by_colon && statement.matches('(').count() > statement.matches(')').count() {
    return None;
  }

  if let Some(scope) = scope {
    match scope.kind {
      BlockKind::World => {
        // An import or export by name.
        if (followed_by_colon || statement == "import" || statement == "export")
          && let Some((_, world)) = model.world_in(home, &scope.name)
          && let Some(item) = world
            .imports
            .iter()
            .chain(&world.exports)
            .find(|i| i.name == word)
        {
          return Some(Found::Item(item));
        }
      }
      _ => {
        if followed_by_colon
          && let Some((_, iface)) = model.interface_in(home, &scope.name)
          && let Some(function) = iface
            .functions
            .iter()
            .find(|f| f.name == word && f.resource.is_none())
        {
          return Some(Found::Item(function));
        }
      }
    }
  }

  named(home, word).or_else(|| find_type(model, home, scope, word).map(Found::Item))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::analysis::{Source, analyze};

  const MAIN: &str = "package a:b;
interface types {
  use wasi:io/streams.{input-stream as input};
  record point { x: s32 }
  resource file {
    constructor();
    read: func(n: u32) -> input;
  }
  get: func(p: point) -> file;
}
world app {
  import types;
  export run: func();
}
";
  const DEP: &str = "package wasi:io;
interface streams {
  resource input-stream;
}
";

  fn model() -> Model {
    let analysis = analyze(
      &[Source {
        path: "/w/a.wit".into(),
        text: MAIN.into(),
      }],
      &[vec![Source {
        path: "/w/deps/io/streams.wit".into(),
        text: DEP.into(),
      }]],
    );
    assert!(analysis.problems.is_empty(), "{:?}", analysis.problems);
    analysis.model.expect("resolved")
  }

  /// Where what the `n`th (from 0) `word` in MAIN refers to is defined:
  /// the file, and the text there.
  fn defined(model: &Model, word: &str, n: usize) -> Option<(String, String)> {
    let start = MAIN.match_indices(word).nth(n).expect(word).0;
    let range = start..context::run_end(MAIN, start, context::is_id_char);
    let cursor = context::at(MAIN, start);
    let found = find(model, None, MAIN, range, &cursor)?;
    let loc = found.loc()?;
    let text = if loc.path == "/w/a.wit" { MAIN } else { DEP };
    Some((loc.path.clone(), text[loc.range.clone()].to_owned()))
  }

  #[test]
  fn names_are_found_where_theyre_defined() {
    let model = model();
    let here = |text: &str| Some(("/w/a.wit".to_owned(), text.to_owned()));
    let there = |text: &str| Some(("/w/deps/io/streams.wit".to_owned(), text.to_owned()));
    // Across files: a used type, by name and by alias, and an interface.
    assert_eq!(defined(&model, "input-stream", 0), there("input-stream"));
    assert_eq!(defined(&model, "input;", 0), there("input-stream"));
    assert_eq!(defined(&model, "streams", 0), there("streams"));
    // In the file.
    assert_eq!(defined(&model, "point", 1), here("point"));
    assert_eq!(defined(&model, "point", 0), here("point"));
    assert_eq!(defined(&model, "x", 0), here("x"));
    assert_eq!(defined(&model, "file;", 0), here("file"));
    assert_eq!(defined(&model, "read", 0), here("read"));
    assert_eq!(defined(&model, "get", 0), here("get"));
    assert_eq!(defined(&model, "types;", 0), here("types"));
    assert_eq!(defined(&model, "run", 0), here("run"));
    assert_eq!(defined(&model, "app", 0), here("app"));
    // A parameter's name isn't a reference.
    assert_eq!(defined(&model, "p:", 0), None);
    // A package.
    let start = MAIN.find("wasi").expect("wasi");
    let cursor = context::at(MAIN, start);
    let found = find(&model, None, MAIN, start..start + 4, &cursor);
    assert!(matches!(found, Some(Found::Package(p)) if p.name == "wasi:io"));
  }

  #[test]
  fn tokens_carry_their_cursors() {
    let model = model();
    let tokens = context::tokens(MAIN, |word| word == "point");
    assert_eq!(tokens.len(), 2);
    for (range, cursor) in &tokens {
      let found = find(&model, None, MAIN, range.clone(), cursor).expect("found");
      assert_eq!(found.loc().map(|l| &MAIN[l.range.clone()]), Some("point"));
    }
  }
}
