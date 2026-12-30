//! What the name under the pointer is: its definition written out as WIT,
//! with its documentation.

use crate::complete::BUILTINS;
use crate::context::{self, BlockKind};
use crate::model::{Item, Kind, Member, Model, Package};

fn card(definition: &str, docs: Option<&str>, note: Option<String>) -> String {
  let mut out = format!("```wit\n{definition}\n```");
  if let Some(docs) = docs {
    out.push_str("\n\n");
    out.push_str(docs);
  }
  if let Some(note) = note {
    out.push_str("\n\n");
    out.push_str(&note);
  }
  out
}

fn item_card(item: &Item) -> String {
  let note = item.origin.as_ref().map(|o| format!("From `{o}`"));
  card(&item.definition, item.docs.as_deref(), note)
}

fn member_card(member: &Member, of: &str) -> String {
  card(
    &member.definition,
    member.docs.as_deref(),
    Some(format!("In `{of}`")),
  )
}

fn package_card(package: &Package) -> String {
  card(
    &format!("package {}", package.id()),
    package.docs.as_deref(),
    None,
  )
}

/// A path (`ns:pkg/name@1.0.0`) under the pointer: the package if it's on
/// `ns:pkg`, else the interface or world.
fn path_card(model: &Model, path: &str, at: usize) -> Option<String> {
  let path = path.trim_end_matches('.');
  let (package, rest) = path.split_once('/')?;
  let package_name = package.split('@').next().unwrap_or(package);
  let found = model.package(package_name)?;
  if at <= package.len() {
    return Some(package_card(found));
  }
  let name = rest.split('@').next().unwrap_or(rest);
  let full = format!("{package_name}/{name}");
  if let Some((_, iface)) = model.interface(&full) {
    return Some(card(
      &format!("interface {}", iface.name),
      iface.docs.as_deref(),
      Some(format!("In `{}`", found.id())),
    ));
  }
  let (_, world) = model.world(&full)?;
  Some(card(
    &format!("world {}", world.name),
    world.docs.as_deref(),
    Some(format!("In `{}`", found.id())),
  ))
}

/// A type by name: in `scope` first (an interface or world of the main
/// package), then anywhere.
fn find_type<'m>(
  model: &'m Model,
  scope: Option<(&BlockKind, &str)>,
  name: &str,
) -> Option<&'m Item> {
  let in_scope = match scope {
    Some((BlockKind::World, world)) => model
      .world(world)
      .and_then(|(_, w)| w.types.iter().find(|t| t.name == name)),
    Some((_, iface)) => model
      .interface(iface)
      .and_then(|(_, i)| i.types.iter().find(|t| t.name == name)),
    None => None,
  };
  in_scope.or_else(|| {
    model.packages.iter().find_map(|p| {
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

/// The hover card for byte `offset` of `text`.
pub fn hover(text: &str, offset: usize, model: Option<&Model>) -> Option<String> {
  let start = context::run_start(text, offset, context::is_id_char);
  let end = context::run_end(text, offset, context::is_id_char);
  if start == end {
    return None;
  }
  let word = text[start..end].trim_start_matches('%');

  // A built-in type.
  if let Some((name, what)) = BUILTINS.iter().find(|(name, _)| *name == word) {
    let before = text[..start].trim_end();
    // Not a name that happens to be spelled like one (`string: func()`).
    if !text[end..].trim_start().starts_with(':') || before.ends_with('(') {
      return Some(card(name, Some(what), None));
    }
  }

  let model = model?;
  let path_start = context::run_start(text, start, context::is_path_char);
  let path_end = context::run_end(text, end, context::is_path_char);
  let path = &text[path_start..path_end];
  if path.contains('/') {
    return path_card(model, path, start - path_start);
  }

  let cursor = context::at(text, start);
  let followed_by_colon = text[end..].trim_start().starts_with(':');
  let blocks = &cursor.blocks;
  let inner = blocks.last();

  // A field, case, or flag in its type's block.
  if let Some(block) = inner {
    let members = matches!(
      block.kind,
      BlockKind::Record | BlockKind::Variant | BlockKind::Enum | BlockKind::Flags
    );
    let statement = context::strip_gates(&cursor.statement);
    let naming = statement.trim().is_empty() || statement.trim_end().ends_with(',');
    if members && naming {
      let scope = cursor.scope().map(|b| (&b.kind, b.name.as_str()));
      let item = find_type(model, scope, &block.name)?;
      let member = item.members.iter().find(|m| m.name == word)?;
      return Some(member_card(member, &item.name));
    }
    // A method in its resource's block.
    if block.kind == BlockKind::Resource && (followed_by_colon || word == "constructor") {
      let scope = cursor.scope()?;
      let (_, iface) = model.interface(&scope.name)?;
      let function = iface.functions.iter().find(|f| {
        f.resource.as_deref() == Some(block.name.as_str())
          && (f.name == word || (word == "constructor" && f.kind == Kind::Constructor))
      })?;
      return Some(item_card(function));
    }
    // A type a use brings in.
    if let BlockKind::UseList(from) = &block.kind
      && let Some((_, iface)) = model.interface(from)
      && let Some(item) = iface.types.iter().find(|t| t.name == word)
    {
      return Some(item_card(item));
    }
  }

  let scope = cursor.scope();
  if let Some(scope) = scope {
    match scope.kind {
      BlockKind::World => {
        if let Some((_, world)) = model.world(&scope.name) {
          // An import or export by name.
          if followed_by_colon
            || cursor.statement.trim() == "import"
            || cursor.statement.trim() == "export"
          {
            let item = world
              .imports
              .iter()
              .chain(&world.exports)
              .find(|i| i.name == word);
            if let Some(item) = item {
              return Some(item_card(item));
            }
          }
        }
      }
      _ => {
        if let Some((_, iface)) = model.interface(&scope.name)
          && followed_by_colon
          && let Some(function) = iface
            .functions
            .iter()
            .find(|f| f.name == word && f.resource.is_none())
        {
          return Some(item_card(function));
        }
      }
    }
  }

  // The package's own interfaces and worlds, by name.
  if let Some(main) = model.main() {
    if let Some(iface) = main.interfaces.iter().find(|i| i.name == word) {
      return Some(card(
        &format!("interface {}", iface.name),
        iface.docs.as_deref(),
        Some(format!("In `{}`", main.id())),
      ));
    }
    if let Some(world) = main.worlds.iter().find(|w| w.name == word) {
      return Some(card(
        &format!("world {}", world.name),
        world.docs.as_deref(),
        Some(format!("In `{}`", main.id())),
      ));
    }
  }

  let scope = scope.map(|b| (&b.kind, b.name.as_str()));
  find_type(model, scope, word).map(item_card)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::analysis::{Source, analyze};

  const TEXT: &str = "package a:b@1.0.0;
/// Shared types.
interface types {
  use wasi:io/streams@0.2.0.{input-stream};
  /// A point.
  record point {
    /// Across.
    x: s32,
  }
  resource file {
    /// Reads.
    read: func() -> string;
  }
  /// Gets one.
  get: func(p: point) -> input-stream;
}
world app {
  /// Logs.
  import log: func(msg: string);
  export types;
}
";

  fn model() -> Model {
    let analysis = analyze(
      &[Source {
        path: "/w/a.wit".into(),
        text: TEXT.into(),
      }],
      &[vec![Source {
        path: "/w/deps/io/streams.wit".into(),
        text: "package wasi:io@0.2.0;\n/// Streams.\ninterface streams {\n  /// Bytes in.\n  resource input-stream;\n}\n".into(),
      }]],
    );
    assert!(analysis.problems.is_empty(), "{:?}", analysis.problems);
    analysis.model.expect("resolved")
  }

  /// The hover on the `n`th occurrence (from 0) of `word` in the text.
  fn on(model: &Model, word: &str, n: usize) -> String {
    let offset = TEXT
      .match_indices(word)
      .nth(n)
      .unwrap_or_else(|| panic!("{word} #{n}"))
      .0
      + 1;
    hover(TEXT, offset, Some(model)).unwrap_or_else(|| panic!("no hover on {word} #{n}"))
  }

  #[test]
  fn names_show_their_definitions() {
    let model = model();
    // A type where it's used.
    let point = on(&model, "point", 2);
    assert!(point.starts_with("```wit\nrecord point {"), "{point}");
    assert!(point.contains("A point."));
    // A type from a dependency, where it's used.
    let stream = on(&model, "input-stream", 1);
    assert!(stream.contains("resource input-stream"), "{stream}");
    assert!(stream.contains("Bytes in."));
    assert!(stream.contains("From `wasi:io/streams@0.2.0`"), "{stream}");
    // A field.
    let x = on(&model, "x:", 0);
    assert!(
      x.contains("x: s32") && x.contains("Across.") && x.contains("In `point`"),
      "{x}"
    );
    // Functions and methods.
    assert!(on(&model, "get:", 0).contains("Gets one."));
    assert!(on(&model, "read:", 0).contains("read: func() -> string"));
    // A world's import.
    assert!(on(&model, "log:", 0).contains("import log: func(msg: string)"));
    // Interfaces by name and path.
    let export = on(&model, "types;", 0);
    assert!(
      export.contains("export a:b/types@1.0.0;") && export.contains("Shared types."),
      "{export}"
    );
    assert!(on(&model, "types {", 0).contains("interface types"));
    assert!(on(&model, "streams@", 0).contains("Streams."));
    assert!(on(&model, "io/", 0).starts_with("```wit\npackage wasi:io@0.2.0"));
    // Built-in types.
    assert!(on(&model, "s32", 0).contains("signed 32-bit integer"));
  }
}
