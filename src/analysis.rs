//! A WIT package checked as wasm-tools checks it: its folder's files parsed
//! together as one package, the packages in `deps` beside it parsed too, and
//! all of them resolved. The parser stops at a package's first error, so
//! each package has at most one problem.

use std::ops::Range;

use wit_parser::{Resolve, ResolveErrorKind, SourceMap, Span, UnresolvedPackageGroup};

use crate::model::Model;

/// A file to parse: its path and text.
#[derive(Debug, Clone)]
pub struct Source {
  pub path: String,
  pub text: String,
}

/// A problem found, in one file's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
  pub path: String,
  /// In bytes.
  pub range: Range<usize>,
  pub message: String,
}

#[derive(Debug, Default)]
pub struct Analysis {
  pub problems: Vec<Problem>,
  /// What was resolved: the package and its dependencies, or only the
  /// dependencies when the package has errors.
  pub model: Option<Model>,
  /// The package's files declare different packages (a folder of
  /// unrelated examples, say): check each file on its own instead.
  pub mixed: bool,
}

/// The message wit-parser gives when a folder's files name different
/// packages.
const MIXED: &str = "does not match previous package name";

/// Where a span is, in `map`, as a problem with `message`; at the start of
/// `fallback` if the span is unknown.
fn locate(map: &SourceMap, span: Span, message: String, fallback: &str) -> Problem {
  match map.resolve_span(span) {
    Some(location) => Problem {
      path: location.path.to_owned(),
      range: location.range,
      message,
    },
    None => Problem {
      path: fallback.to_owned(),
      range: 0..0,
      message,
    },
  }
}

fn parse(sources: &[Source], problems: &mut Vec<Problem>) -> Option<UnresolvedPackageGroup> {
  let mut map = SourceMap::new();
  for source in sources {
    map.push_str(&source.path, source.text.as_str());
  }
  match map.parse() {
    Ok(group) => Some(group),
    Err((map, error)) => {
      let fallback = sources.first().map_or("", |s| s.path.as_str());
      let kind = error.kind();
      problems.push(locate(&map, kind.span(), kind.to_string(), fallback));
      None
    }
  }
}

/// Checks the package made of `main`'s files, with `deps` (each a package's
/// files) to resolve what it uses.
pub fn analyze(main: &[Source], deps: &[Vec<Source>]) -> Analysis {
  let mut analysis = Analysis::default();
  let fallback = main.first().map_or("", |s| s.path.as_str());

  let main_group = {
    let mut problems = Vec::new();
    let group = parse(main, &mut problems);
    if main.len() > 1 && problems.iter().any(|p| p.message.contains(MIXED)) {
      analysis.mixed = true;
      return analysis;
    }
    analysis.problems.extend(problems);
    group
  };

  let mut dep_groups = Vec::new();
  let mut broken_deps = false;
  for dep in deps.iter().filter(|dep| !dep.is_empty()) {
    match parse(dep, &mut analysis.problems) {
      Some(group) => dep_groups.push(group),
      None => broken_deps = true,
    }
  }

  match main_group {
    Some(main_group) => {
      let mut resolve = Resolve::new();
      match resolve.push_groups(main_group, dep_groups) {
        Ok(id) => analysis.model = Some(Model::new(&resolve, Some(id))),
        Err(error) => {
          let kind = error.kind();
          // A dependency that didn't parse isn't there to be found: its
          // own problem says why.
          let missing = matches!(kind, ResolveErrorKind::PackageNotFound { .. });
          if !(broken_deps && missing) {
            analysis.problems.push(locate(
              &resolve.source_map,
              kind.span(),
              kind.to_string(),
              fallback,
            ));
          }
        }
      }
    }
    None => {
      // The package has errors: the dependencies still complete names.
      let mut groups = dep_groups.into_iter();
      if let Some(first) = groups.next() {
        let mut resolve = Resolve::new();
        if resolve.push_groups(first, groups.collect()).is_ok() {
          analysis.model = Some(Model::new(&resolve, None));
        }
      }
    }
  }
  analysis
}

#[cfg(test)]
mod tests {
  use super::*;

  fn source(path: &str, text: &str) -> Source {
    Source {
      path: path.into(),
      text: text.into(),
    }
  }

  fn at<'a>(problem: &Problem, text: &'a str) -> &'a str {
    &text[problem.range.clone()]
  }

  #[test]
  fn a_valid_package_has_no_problems() {
    let text = "package a:b;\ninterface types {\n  type size = u64;\n  get: func() -> size;\n}\n";
    let analysis = analyze(&[source("/w/a.wit", text)], &[]);
    assert!(analysis.problems.is_empty(), "{:?}", analysis.problems);
    assert!(analysis.model.is_some());
  }

  #[test]
  fn syntax_errors_are_where_they_are() {
    let text = "package a:b;\ninterface types {\n  get: func() -> ;\n}\n";
    let analysis = analyze(&[source("/w/a.wit", text)], &[]);
    assert_eq!(analysis.problems.len(), 1, "{:?}", analysis.problems);
    let problem = &analysis.problems[0];
    assert_eq!(problem.path, "/w/a.wit");
    assert_eq!(at(problem, text), ";");
  }

  #[test]
  fn names_that_dont_exist_are_found() {
    let text = "package a:b;\ninterface types {\n  get: func() -> sise;\n}\n";
    let analysis = analyze(&[source("/w/a.wit", text)], &[]);
    assert_eq!(analysis.problems.len(), 1);
    assert_eq!(at(&analysis.problems[0], text), "sise");
    assert!(
      analysis.problems[0].message.contains("does not exist"),
      "{}",
      analysis.problems[0].message
    );
  }

  #[test]
  fn packages_are_resolved_with_their_dependencies() {
    let main = "package a:b;\ninterface x {\n  use c:d/types.{size};\n  get: func() -> size;\n}\n";
    let dep = "package c:d;\ninterface types {\n  type size = u64;\n}\n";
    let analysis = analyze(
      &[source("/w/a.wit", main)],
      &[vec![source("/w/deps/d/types.wit", dep)]],
    );
    assert!(analysis.problems.is_empty(), "{:?}", analysis.problems);

    // Without it, the use is the problem.
    let alone = analyze(&[source("/w/a.wit", main)], &[]);
    assert_eq!(alone.problems.len(), 1, "{:?}", alone.problems);
    assert_eq!(alone.problems[0].path, "/w/a.wit");

    // A broken dependency's problem is in its file, and the use isn't
    // marked as well.
    let broken = analyze(
      &[source("/w/a.wit", main)],
      &[vec![source(
        "/w/deps/d/types.wit",
        "package c:d;\ninterface types {\n",
      )]],
    );
    assert_eq!(broken.problems.len(), 1, "{:?}", broken.problems);
    assert_eq!(broken.problems[0].path, "/w/deps/d/types.wit");
  }

  #[test]
  fn problems_in_another_file_of_the_package_are_in_that_file() {
    let a = "package a:b;\ninterface x {\n  use y.{t};\n}\n";
    let b = "interface y {\n  type t = u8;\n  type t = u16;\n}\n";
    let analysis = analyze(&[source("/w/a.wit", a), source("/w/b.wit", b)], &[]);
    assert_eq!(analysis.problems.len(), 1, "{:?}", analysis.problems);
    assert_eq!(analysis.problems[0].path, "/w/b.wit");
    assert_eq!(at(&analysis.problems[0], b), "t");
  }

  #[test]
  fn files_of_different_packages_are_mixed() {
    let analysis = analyze(
      &[
        source("/w/a.wit", "package a:b;\ninterface x {}\n"),
        source("/w/b.wit", "package c:d;\ninterface y {}\n"),
      ],
      &[],
    );
    assert!(analysis.mixed);
  }
}
