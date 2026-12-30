//! Where the cursor is in a WIT document, read from its text: the blocks it
//! is in and the statement typed so far. This works on text that doesn't
//! parse, as text being typed usually doesn't.

use std::ops::Range;

/// What a `{ ... }` block is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockKind {
  /// `package a:b { ... }`
  Package,
  Interface,
  World,
  Resource,
  Record,
  Variant,
  Enum,
  Flags,
  /// `use path.{ ... }`, with the path.
  UseList(String),
  /// `include path with { ... }`
  Include,
  /// `import name: interface { ... }` in a world.
  InlineInterface,
  Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
  pub kind: BlockKind,
  pub name: String,
}

#[derive(Debug, Default)]
pub struct Cursor {
  pub blocks: Vec<Block>,
  /// The statement before the cursor in its block, without comments, its
  /// whitespace runs made single spaces.
  pub statement: String,
}

impl Cursor {
  pub fn inner(&self) -> Option<&BlockKind> {
    self.blocks.last().map(|b| &b.kind)
  }

  /// The innermost interface or world the cursor is in: its kind and name.
  pub fn scope(&self) -> Option<&Block> {
    self.blocks.iter().rev().find(|b| {
      matches!(
        b.kind,
        BlockKind::Interface | BlockKind::World | BlockKind::InlineInterface
      )
    })
  }
}

pub fn is_id_char(c: char) -> bool {
  c.is_ascii_alphanumeric() || c == '-' || c == '%'
}

pub fn is_path_char(c: char) -> bool {
  is_id_char(c) || matches!(c, ':' | '/' | '@' | '.' | '+')
}

/// The start of the run of `is` characters that ends at `offset`.
pub fn run_start(text: &str, offset: usize, is: fn(char) -> bool) -> usize {
  text[..offset]
    .char_indices()
    .rev()
    .take_while(|&(_, c)| is(c))
    .last()
    .map_or(offset, |(i, _)| i)
}

/// The end of the run of `is` characters that starts at `offset`.
pub fn run_end(text: &str, offset: usize, is: fn(char) -> bool) -> usize {
  text[offset..]
    .char_indices()
    .find(|&(_, c)| !is(c))
    .map_or(text.len(), |(i, _)| offset + i)
}

/// Removes feature gates and external ids (`@since(version = 1.0.0)`,
/// `@unstable(feature = x)`, `@deprecated(...)`, `@external-id("x")`).
pub fn strip_gates(statement: &str) -> String {
  let mut out = String::new();
  let mut rest = statement;
  while let Some(at) = rest.find('@') {
    // A version in a path (`a:b/c@1.0.0`) follows a name character.
    let follows_name = rest[..at].chars().next_back().is_some_and(is_id_char);
    if follows_name {
      out.push_str(&rest[..=at]);
      rest = &rest[at + 1..];
      continue;
    }
    out.push_str(&rest[..at]);
    let after = &rest[at + 1..];
    let name_end = after.find(|c: char| !is_id_char(c)).unwrap_or(after.len());
    let after_name = &after[name_end..];
    rest = match after_name.trim_start().strip_prefix('(') {
      Some(inside) => match inside.find(')') {
        Some(close) => &inside[close + 1..],
        // Still being typed: nothing after it yet.
        None => "",
      },
      None => after_name,
    };
  }
  out.push_str(rest);
  out
}

/// What a block whose header is `header` is.
fn block(header: &str) -> Block {
  let header = strip_gates(header);
  let header = header.trim();
  let words: Vec<&str> = header.split_whitespace().collect();
  let second = || {
    words
      .get(1)
      .map(|w| w.trim_start_matches('%'))
      .unwrap_or("")
      .to_owned()
  };
  let kind = |kind| Block {
    kind,
    name: second(),
  };
  if let Some(path) = header.strip_suffix('.') {
    let path = path.trim().strip_prefix("use").unwrap_or(path).trim();
    return Block {
      kind: BlockKind::UseList(path.to_owned()),
      name: String::new(),
    };
  }
  match words.first().copied() {
    Some("package") => kind(BlockKind::Package),
    Some("interface") => kind(BlockKind::Interface),
    Some("world") => kind(BlockKind::World),
    Some("resource") => kind(BlockKind::Resource),
    Some("record") => kind(BlockKind::Record),
    Some("variant") => kind(BlockKind::Variant),
    Some("enum") => kind(BlockKind::Enum),
    Some("flags") => kind(BlockKind::Flags),
    Some("include") => kind(BlockKind::Include),
    Some("import" | "export") if words.last() == Some(&"interface") => Block {
      kind: BlockKind::InlineInterface,
      name: second().trim_end_matches(':').to_owned(),
    },
    _ => Block {
      kind: BlockKind::Other,
      name: String::new(),
    },
  }
}

/// Calls `f` with each character of `text` that isn't in a comment, and a
/// space for each comment; strings are kept.
fn code_chars(text: &str, mut f: impl FnMut(usize, char)) {
  let mut chars = text.char_indices().peekable();
  let mut depth = 0usize; // block comments nest
  let mut in_string = false;
  while let Some((i, c)) = chars.next() {
    if depth > 0 {
      if c == '*' && chars.peek().is_some_and(|&(_, n)| n == '/') {
        chars.next();
        depth -= 1;
        if depth == 0 {
          f(i, ' ');
        }
      } else if c == '/' && chars.peek().is_some_and(|&(_, n)| n == '*') {
        chars.next();
        depth += 1;
      }
      continue;
    }
    if in_string {
      if c == '\\' {
        chars.next();
      } else if c == '"' {
        in_string = false;
      }
      f(i, c);
      continue;
    }
    match c {
      '/' if chars.peek().is_some_and(|&(_, n)| n == '/') => {
        for (_, c) in chars.by_ref() {
          if c == '\n' {
            break;
          }
        }
        f(i, ' ');
      }
      '/' if chars.peek().is_some_and(|&(_, n)| n == '*') => {
        chars.next();
        depth = 1;
      }
      '"' => {
        in_string = true;
        f(i, c);
      }
      c => f(i, c),
    }
  }
}

/// Reads `text` up to `offset`.
pub fn at(text: &str, offset: usize) -> Cursor {
  let mut cursor = Cursor::default();
  let mut statement = String::new();
  code_chars(&text[..offset], |_, c| match c {
    '{' => {
      cursor.blocks.push(block(&statement));
      statement.clear();
    }
    '}' => {
      cursor.blocks.pop();
      statement.clear();
    }
    ';' => statement.clear(),
    c if c.is_whitespace() => {
      if !statement.ends_with(' ') && !statement.is_empty() {
        statement.push(' ');
      }
    }
    c => statement.push(c),
  });
  cursor.statement = statement;
  cursor
}

/// The names in `text` that `keep` picks (by their text, without a `%`),
/// each with where it is and the cursor at its start, as `at` reads it. One
/// pass, for finding every use of a name.
pub fn tokens(text: &str, keep: impl Fn(&str) -> bool) -> Vec<(Range<usize>, Cursor)> {
  let mut found = Vec::new();
  let mut blocks: Vec<Block> = Vec::new();
  let mut statement = String::new();
  let mut in_string = false;
  // The name being read: where it starts, and the statement before it.
  let mut name: Option<(usize, usize)> = None;
  let mut end_name = |end: usize, name: &mut Option<(usize, usize)>, statement: &str, blocks: &[Block]| {
    if let Some((start, before)) = name.take()
      && keep(text[start..end].trim_start_matches('%'))
    {
      found.push((
        start..end,
        Cursor {
          blocks: blocks.to_vec(),
          statement: statement[..before].to_owned(),
        },
      ));
    }
  };
  code_chars(text, |i, c| {
    if !in_string && is_id_char(c) {
      if name.is_none() {
        name = Some((i, statement.len()));
      }
      statement.push(c);
      return;
    }
    end_name(i, &mut name, &statement, &blocks);
    if c == '"' {
      in_string = !in_string;
    }
    match c {
      '{' if !in_string => {
        blocks.push(block(&statement));
        statement.clear();
      }
      '}' if !in_string => {
        blocks.pop();
        statement.clear();
      }
      ';' if !in_string => statement.clear(),
      c if c.is_whitespace() => {
        if !statement.ends_with(' ') && !statement.is_empty() {
          statement.push(' ');
        }
      }
      c => statement.push(c),
    }
  });
  end_name(text.len(), &mut name, &statement, &blocks);
  found
}

/// A type declared in the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declared {
  /// The interface or world it's in.
  pub scope: String,
  pub name: String,
  /// `record`, `variant`, `enum`, `flags`, `resource`, `type`, or `use`.
  pub keyword: &'static str,
}

/// The types `text` declares and uses in its interfaces and worlds, as
/// written, so names being typed complete before the package resolves.
pub fn declared(text: &str) -> Vec<Declared> {
  let mut found = Vec::new();
  let mut blocks: Vec<Block> = Vec::new();
  let mut statement = String::new();
  let scope = |blocks: &[Block]| {
    blocks
      .iter()
      .rev()
      .find(|b| matches!(b.kind, BlockKind::Interface | BlockKind::World))
      .map(|b| b.name.clone())
  };
  let take = |statement: &str, blocks: &[Block], found: &mut Vec<Declared>| {
    let Some(scope) = scope(blocks) else {
      return;
    };
    let clean = strip_gates(statement);
    let mut words = clean.split_whitespace();
    let keyword = match words.next() {
      Some("record") => "record",
      Some("variant") => "variant",
      Some("enum") => "enum",
      Some("flags") => "flags",
      Some("resource") => "resource",
      Some("type") => "type",
      _ => return,
    };
    if let Some(name) = words.next() {
      let name = name.trim_end_matches(|c: char| !is_id_char(c));
      if !name.is_empty() {
        found.push(Declared {
          scope,
          name: name.trim_start_matches('%').to_owned(),
          keyword,
        });
      }
    }
  };
  code_chars(text, |_, c| match c {
    '{' => {
      take(&statement, &blocks, &mut found);
      blocks.push(block(&statement));
      statement.clear();
    }
    '}' => {
      if let Some(Block {
        kind: BlockKind::UseList(_),
        ..
      }) = blocks.last()
        && let Some(scope) = scope(&blocks)
      {
        // `a, b as c`: the names it brings in.
        for part in statement.split(',') {
          let name = part.split(" as ").last().unwrap_or("").trim();
          if !name.is_empty() && name.chars().all(is_id_char) {
            found.push(Declared {
              scope: scope.clone(),
              name: name.trim_start_matches('%').to_owned(),
              keyword: "use",
            });
          }
        }
      }
      blocks.pop();
      statement.clear();
    }
    ';' => {
      take(&statement, &blocks, &mut found);
      statement.clear();
    }
    c if c.is_whitespace() => {
      if !statement.ends_with(' ') && !statement.is_empty() {
        statement.push(' ');
      }
    }
    c => statement.push(c),
  });
  found
}

#[cfg(test)]
mod tests {
  use super::*;

  fn cursor(text: &str) -> Cursor {
    let offset = text.find('|').expect("a | marks the cursor");
    let text = text.replacen('|', "", 1);
    at(&text, offset)
  }

  #[test]
  fn finds_the_blocks_and_statement() {
    let c = cursor("package a:b;\n/// docs { }\ninterface types {\n  record point {\n    x: |");
    let kinds: Vec<_> = c
      .blocks
      .iter()
      .map(|b| (b.kind.clone(), b.name.as_str()))
      .collect();
    assert_eq!(
      kinds,
      [
        (BlockKind::Interface, "types"),
        (BlockKind::Record, "point")
      ]
    );
    assert_eq!(c.statement, "x: ");

    let c = cursor("interface x {\n  use wasi:io/streams@0.2.0.{input-stream, |");
    assert_eq!(
      c.inner(),
      Some(&BlockKind::UseList("wasi:io/streams@0.2.0".into()))
    );
    let c = cursor("world w {\n  @since(version = 1.0.0)\n  export run: interface {\n    go: |");
    assert_eq!(c.inner(), Some(&BlockKind::InlineInterface));
    assert_eq!(c.scope().map(|b| b.name.as_str()), Some("run"));
    // Closed blocks are left.
    let c = cursor("interface a { record r { x: u8 } /* { */ |");
    assert_eq!(c.blocks.len(), 1);
    assert_eq!(c.statement, "");
  }

  #[test]
  fn gates_are_stripped_but_versions_kept() {
    assert_eq!(
      strip_gates("@since(version = 1.0.0) @unstable(feature = x) get"),
      "  get"
    );
    assert_eq!(strip_gates("use a:b/c@1.0.0."), "use a:b/c@1.0.0.");
    assert_eq!(strip_gates("@since(version = "), "");
  }

  #[test]
  fn finds_declared_types() {
    let found = declared(
      "interface a {\n  use b.{x, y as z};\n  record point { x: u8 }\n  type size = u64;\n}\nworld w { resource r; }\n",
    );
    let names: Vec<(&str, &str)> = found
      .iter()
      .map(|d| (d.scope.as_str(), d.name.as_str()))
      .collect();
    assert_eq!(
      names,
      [
        ("a", "x"),
        ("a", "z"),
        ("a", "point"),
        ("a", "size"),
        ("w", "r")
      ]
    );
  }
}
