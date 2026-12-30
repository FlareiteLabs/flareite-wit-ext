//! What the name under the pointer is: its definition written out as WIT,
//! with its documentation.

use crate::complete::BUILTINS;
use crate::context;
use crate::lookup::{self, Found};
use crate::model::{Item, Member, Model, Package};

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

/// The hover card for byte `offset` of `text`, which is part of `home` (the
/// main package if `None`).
pub fn hover(
  text: &str,
  offset: usize,
  model: Option<&Model>,
  home: Option<&Package>,
) -> Option<String> {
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
  let cursor = context::at(text, start);
  Some(match lookup::find(model, home, text, start..end, &cursor)? {
    Found::Item(item) => item_card(item),
    Found::Member(item, member) => member_card(member, &item.name),
    Found::Interface(package, iface) => card(
      &format!("interface {}", iface.name),
      iface.docs.as_deref(),
      Some(format!("In `{}`", package.id())),
    ),
    Found::World(package, world) => card(
      &format!("world {}", world.name),
      world.docs.as_deref(),
      Some(format!("In `{}`", package.id())),
    ),
    Found::Package(package) => package_card(package),
  })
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
    hover(TEXT, offset, Some(model), None).unwrap_or_else(|| panic!("no hover on {word} #{n}"))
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
