//! What can be typed where the cursor is: keywords for the block it's in,
//! types where a type goes, interface and world paths after `use`,
//! `import`, `export`, and `include`, and the names a `use` can bring in.

use crate::context::{self, BlockKind, Cursor, Declared};
use crate::model::{Item, Kind, Model};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandidateKind {
  Keyword,
  Builtin,
  Struct,
  Enum,
  Class,
  Alias,
  Interface,
  Module,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
  pub label: String,
  pub kind: CandidateKind,
  pub detail: Option<String>,
  /// Byte offset where the inserted text starts.
  pub start: usize,
  pub insert: String,
  pub sort: String,
}

/// Built-in types, with what they are.
pub const BUILTINS: &[(&str, &str)] = &[
  ("bool", "true or false"),
  ("u8", "unsigned 8-bit integer"),
  ("u16", "unsigned 16-bit integer"),
  ("u32", "unsigned 32-bit integer"),
  ("u64", "unsigned 64-bit integer"),
  ("s8", "signed 8-bit integer"),
  ("s16", "signed 16-bit integer"),
  ("s32", "signed 32-bit integer"),
  ("s64", "signed 64-bit integer"),
  ("f32", "32-bit floating-point number"),
  ("f64", "64-bit floating-point number"),
  ("char", "a Unicode scalar value"),
  ("string", "a Unicode string"),
  (
    "list",
    "list<T>: a sequence of values; list<T, N>: exactly N of them",
  ),
  ("option", "option<T>: a value, or none"),
  (
    "result",
    "result<T, E>: a value or an error; result<_, E>, result<T>, or result",
  ),
  (
    "tuple",
    "tuple<A, B, ...>: values of the types given, in order",
  ),
  (
    "borrow",
    "borrow<R>: a handle to a resource, lent for the call",
  ),
  ("future", "future<T>: a value that comes later"),
  ("stream", "stream<T>: values that come over time"),
  ("map", "map<K, V>: keys and their values"),
  ("error-context", "an error's debugging information"),
];

const TOP_LEVEL: &[&str] = &["package", "interface", "world", "use"];
const IN_PACKAGE: &[&str] = &["interface", "world", "use"];
const IN_INTERFACE: &[&str] = &[
  "use", "type", "record", "variant", "enum", "flags", "resource",
];
const IN_WORLD: &[&str] = &[
  "import", "export", "use", "include", "type", "record", "variant", "enum", "flags", "resource",
];
const GATES: &[(&str, &str)] = &[
  (
    "since",
    "@since(version = x.y.z): when the item became stable",
  ),
  (
    "unstable",
    "@unstable(feature = name): an item behind a feature",
  ),
  (
    "deprecated",
    "@deprecated(version = x.y.z): when the item was deprecated",
  ),
  (
    "external-id",
    "@external-id(\"id\"): an identifier for tools",
  ),
];

fn keyword(word: &str, start: usize) -> Candidate {
  Candidate {
    label: word.to_owned(),
    kind: CandidateKind::Keyword,
    detail: None,
    start,
    insert: word.to_owned(),
    sort: format!("2{word}"),
  }
}

fn first_line(text: &str) -> String {
  let line = text.lines().next().unwrap_or("");
  let short: String = line.chars().take(200).collect();
  short
}

fn item_kind(kind: Kind) -> CandidateKind {
  match kind {
    Kind::Record => CandidateKind::Struct,
    Kind::Variant | Kind::Enum | Kind::Flags => CandidateKind::Enum,
    Kind::Resource => CandidateKind::Class,
    Kind::Interface => CandidateKind::Interface,
    _ => CandidateKind::Alias,
  }
}

fn type_candidate(item: &Item, start: usize) -> Candidate {
  let mut detail = first_line(&item.definition);
  if let Some(origin) = &item.origin {
    detail = format!("{detail} (from {origin})");
  }
  Candidate {
    label: item.name.clone(),
    kind: item_kind(item.kind),
    detail: Some(detail),
    start,
    insert: item.name.clone(),
    sort: format!("0{}", item.name),
  }
}

/// The types in scope where the cursor is: those the text declares in the
/// same interface or world, then those the resolved package has there.
fn scope_types(
  cursor: &Cursor,
  declared: &[Declared],
  model: Option<&Model>,
  start: usize,
) -> Vec<Candidate> {
  let mut found: Vec<Candidate> = Vec::new();
  let Some(scope) = cursor.scope() else {
    return found;
  };
  let push = |candidate: Candidate, found: &mut Vec<Candidate>| {
    if !found.iter().any(|c| c.label == candidate.label) {
      found.push(candidate);
    }
  };
  // The resolved definitions first: they have details.
  if let Some(model) = model {
    let items: Vec<&Item> = match scope.kind {
      BlockKind::World => model
        .world(&scope.name)
        .map(|(_, w)| w.types.iter().collect())
        .unwrap_or_default(),
      _ => model
        .interface(&scope.name)
        .map(|(_, i)| i.types.iter().collect())
        .unwrap_or_default(),
    };
    for item in items {
      push(type_candidate(item, start), &mut found);
    }
  }
  for d in declared.iter().filter(|d| d.scope == scope.name) {
    let kind = match d.keyword {
      "record" => CandidateKind::Struct,
      "variant" | "enum" | "flags" => CandidateKind::Enum,
      "resource" => CandidateKind::Class,
      _ => CandidateKind::Alias,
    };
    push(
      Candidate {
        label: d.name.clone(),
        kind,
        detail: Some(d.keyword.to_owned()),
        start,
        insert: d.name.clone(),
        sort: format!("0{}", d.name),
      },
      &mut found,
    );
  }
  found
}

fn types(cursor: &Cursor, text: &str, model: Option<&Model>, start: usize) -> Vec<Candidate> {
  let mut found = scope_types(cursor, &context::declared(text), model, start);
  for (name, what) in BUILTINS {
    found.push(Candidate {
      label: (*name).to_owned(),
      kind: CandidateKind::Builtin,
      detail: Some((*what).to_owned()),
      start,
      insert: (*name).to_owned(),
      sort: format!("1{name}"),
    });
  }
  found
}

/// Interfaces (or worlds) a path can name: the package's own by name, and
/// its dependencies' by their full path.
fn paths(model: Option<&Model>, worlds: bool, start: usize) -> Vec<Candidate> {
  let mut found = Vec::new();
  let Some(model) = model else {
    return found;
  };
  for package in &model.packages {
    let names: Vec<(&str, Option<&String>)> = if worlds {
      package
        .worlds
        .iter()
        .map(|w| (w.name.as_str(), w.docs.as_ref()))
        .collect()
    } else {
      package
        .interfaces
        .iter()
        .map(|i| (i.name.as_str(), i.docs.as_ref()))
        .collect()
    };
    for (name, docs) in names {
      let (label, sort) = if package.main {
        (name.to_owned(), format!("0{name}"))
      } else {
        (package.path(name), format!("1{}", package.path(name)))
      };
      found.push(Candidate {
        label: label.clone(),
        kind: if worlds {
          CandidateKind::Module
        } else {
          CandidateKind::Interface
        },
        detail: docs.map(|d| first_line(d)).or_else(|| Some(package.id())),
        start,
        insert: label,
        sort,
      });
    }
  }
  found
}

/// Whether `s` is an identifier followed by `:` (`name:`).
fn is_named(s: &str) -> bool {
  s.strip_suffix(':')
    .map(str::trim_end)
    .is_some_and(|name| !name.is_empty() && name.chars().all(context::is_id_char))
}

/// Whether a type goes after `before` (the statement up to the word).
fn wants_type(before: &str, inner: Option<&BlockKind>) -> bool {
  let before = before.trim_end();
  if before.ends_with("->") {
    return true;
  }
  // Which bracket is open.
  let mut open: Vec<char> = Vec::new();
  let mut previous = ' ';
  for c in before.chars() {
    match c {
      '(' | '<' => open.push(c),
      ')' if open.last() == Some(&'(') => {
        open.pop();
      }
      // Not the `>` of `->`.
      '>' if previous != '-' && open.last() == Some(&'<') => {
        open.pop();
      }
      _ => {}
    }
    previous = c;
  }
  let innermost = open.last().copied();
  match before.chars().next_back() {
    Some('<') => true,
    Some(',') => innermost == Some('<'),
    Some(':') => match innermost {
      Some('(') | Some('<') => true,
      // A record's field.
      _ => inner == Some(&BlockKind::Record),
    },
    // A variant's case.
    Some('(') => inner == Some(&BlockKind::Variant),
    Some('=') => before.trim_start().starts_with("type "),
    _ => false,
  }
}

/// What to offer at byte `offset` of `text`.
pub fn completions(text: &str, offset: usize, model: Option<&Model>) -> Vec<Candidate> {
  let cursor = context::at(text, offset);
  let word_start = context::run_start(text, offset, context::is_id_char);
  let path_start = context::run_start(text, offset, context::is_path_char);
  let path = &text[path_start..offset];
  let statement = cursor.statement.as_str();
  let before_word = statement
    .strip_suffix(&text[word_start..offset])
    .unwrap_or(statement);
  let before_path = statement.strip_suffix(path).unwrap_or(statement);
  let inner = cursor.inner();

  // @since, @unstable, ...
  if text[..word_start].ends_with('@') && !text[..word_start - 1].ends_with(context::is_id_char) {
    return GATES
      .iter()
      .map(|(name, what)| Candidate {
        label: (*name).to_owned(),
        kind: CandidateKind::Keyword,
        detail: Some((*what).to_owned()),
        start: word_start,
        insert: (*name).to_owned(),
        sort: format!("0{name}"),
      })
      .collect();
  }

  match inner {
    // use x.{a, b}: x's types.
    Some(BlockKind::UseList(from)) => {
      if before_word.trim_end().ends_with(" as") {
        return Vec::new();
      }
      return model
        .and_then(|m| m.interface(from))
        .map(|(_, i)| {
          i.types
            .iter()
            .map(|t| type_candidate(t, word_start))
            .collect()
        })
        .unwrap_or_default();
    }
    Some(BlockKind::Include | BlockKind::Enum | BlockKind::Flags) => return Vec::new(),
    _ => {}
  }

  let head = context::strip_gates(before_path);
  let head = head.trim();
  let in_world = inner == Some(&BlockKind::World);
  let words: Vec<&str> = head.split_whitespace().collect();

  // Paths after use, import, export, and include.
  match words.as_slice() {
    ["use"] => return paths(model, false, path_start),
    ["include"] if in_world => return paths(model, true, path_start),
    ["import" | "export"] if in_world => {
      let mut found = paths(model, false, path_start);
      // `import name:` just typed: the name, not a package's namespace.
      if path.ends_with(':') && !path.contains('/') && is_named(path) {
        for word in ["func", "async func", "interface"] {
          let mut candidate = keyword(word, offset);
          candidate.insert = format!(" {word}");
          found.push(candidate);
        }
      }
      return found;
    }
    ["import" | "export", name] if in_world && is_named(name) => {
      let mut found = paths(model, false, path_start);
      found.extend(
        ["func", "async func", "interface"]
          .iter()
          .map(|w| keyword(w, word_start)),
      );
      return found;
    }
    _ => {}
  }

  let before = context::strip_gates(before_word);
  let before = before.trim();

  // The start of a statement.
  if before.is_empty() {
    let words: &[&str] = match inner {
      None => TOP_LEVEL,
      Some(BlockKind::Package) => IN_PACKAGE,
      Some(BlockKind::Interface | BlockKind::InlineInterface) => IN_INTERFACE,
      Some(BlockKind::World) => IN_WORLD,
      Some(BlockKind::Resource) => &["constructor"],
      _ => &[],
    };
    return words.iter().map(|w| keyword(w, word_start)).collect();
  }

  // `name: ` in an interface or resource: a function.
  let functions: &[&str] = match inner {
    Some(BlockKind::Interface | BlockKind::InlineInterface) => &["func", "async func"],
    Some(BlockKind::Resource) => &["func", "async func", "static func", "static async func"],
    _ => &[],
  };
  if !functions.is_empty() {
    if is_named(before) {
      return functions.iter().map(|w| keyword(w, word_start)).collect();
    }
    if before.ends_with(": static") || before.ends_with(": async") {
      let rest: &[&str] = if before.ends_with(": static") {
        &["func", "async func"]
      } else {
        &["func"]
      };
      return rest.iter().map(|w| keyword(w, word_start)).collect();
    }
  }

  if wants_type(before, inner) {
    return types(&cursor, text, model, word_start);
  }
  Vec::new()
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::analysis::{Source, analyze};

  fn model() -> Model {
    let analysis = analyze(
      &[Source {
        path: "/w/a.wit".into(),
        text: "package a:b;\ninterface types {\n  record point { x: s32 }\n  enum color { red }\n}\nworld app {}\n".into(),
      }],
      &[vec![Source {
        path: "/w/deps/io/streams.wit".into(),
        text: "package wasi:io@0.2.0;\ninterface streams {\n  resource input-stream;\n}\n".into(),
      }]],
    );
    assert!(analysis.problems.is_empty(), "{:?}", analysis.problems);
    analysis.model.expect("resolved")
  }

  /// The labels offered where `|` is, and the text each replaces.
  fn offered(text: &str, model: Option<&Model>) -> Vec<(String, String)> {
    let offset = text.find('|').expect("a | marks the cursor");
    let text = text.replacen('|', "", 1);
    completions(&text, offset, model)
      .into_iter()
      .map(|c| (c.label, text[c.start..offset].to_owned()))
      .collect()
  }

  fn labels(text: &str, model: Option<&Model>) -> Vec<String> {
    offered(text, model).into_iter().map(|(l, _)| l).collect()
  }

  #[test]
  fn keywords_for_the_block() {
    assert_eq!(labels("wor|", None), TOP_LEVEL);
    assert_eq!(labels("interface x {\n  re|", None), IN_INTERFACE);
    assert_eq!(
      labels("world x {\n  @since(version = 1.0.0)\n  |", None),
      IN_WORLD
    );
    assert_eq!(
      labels("interface x {\n  resource r {\n    |", None),
      ["constructor"]
    );
    assert_eq!(
      labels("interface x {\n  get: |", None),
      ["func", "async func"]
    );
    assert_eq!(
      labels("interface x { resource r {\n  get: static |", None),
      ["func", "async func"]
    );
  }

  #[test]
  fn types_where_types_go() {
    let model = model();
    for text in [
      "interface types {\n  get: func(p: |",
      "interface types {\n  get: func() -> |",
      "interface types {\n  get: func() -> list<|",
      "interface types {\n  get: func() -> result<u8, |",
      "interface types {\n  record r { a: u8, b: |",
      "interface types {\n  variant v { a(|",
      "interface types {\n  type t = |",
    ] {
      let found = labels(text, Some(&model));
      assert!(found.contains(&"point".to_owned()), "{text}: {found:?}");
      assert!(found.contains(&"u32".to_owned()), "{text}: {found:?}");
    }
    // Names, not types.
    for text in [
      "interface types {\n  get: func(p: u8, |",
      "interface types {\n  record r { a: u8, |",
      "interface types {\n  get: func(|",
      "interface types {\n  enum e { |",
    ] {
      assert!(labels(text, Some(&model)).is_empty(), "{text}");
    }
    // Types declared in the text, before it resolves.
    let found = labels(
      "interface other {\n  record mine {}\n  get: func() -> |",
      Some(&model),
    );
    assert!(found.contains(&"mine".to_owned()), "{found:?}");
    assert!(!found.contains(&"point".to_owned()), "{found:?}");
  }

  #[test]
  fn paths_after_use_import_and_include() {
    let model = model();
    let found = offered("interface x {\n  use wasi:i|", Some(&model));
    assert!(
      found.contains(&("wasi:io/streams@0.2.0".into(), "wasi:i".into())),
      "{found:?}"
    );
    assert!(found.contains(&("types".into(), "wasi:i".into())));
    let found = labels("world w {\n  import |", Some(&model));
    assert!(
      found.contains(&"wasi:io/streams@0.2.0".to_owned()),
      "{found:?}"
    );
    let found = labels("world w {\n  import log: |", Some(&model));
    assert!(found.contains(&"func".to_owned()), "{found:?}");
    assert!(found.contains(&"interface".to_owned()));
    assert_eq!(labels("world w {\n  include |", Some(&model)), ["app"]);
    // The names a use brings in.
    let found = offered("interface x {\n  use types.{point, c|", Some(&model));
    assert_eq!(
      found,
      [("point".into(), "c".into()), ("color".into(), "c".into())]
    );
    let found = labels(
      "interface x {\n  use wasi:io/streams@0.2.0.{|",
      Some(&model),
    );
    assert_eq!(found, ["input-stream"]);
  }

  #[test]
  fn gates() {
    assert_eq!(
      labels("interface x {\n  @|", None),
      ["since", "unstable", "deprecated", "external-id"]
    );
    // Not a version.
    assert!(labels("interface x {\n  use a:b/c@|", None).is_empty());
  }
}
