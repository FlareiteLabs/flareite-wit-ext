//! WIT (WebAssembly Interface Types) for Flareite.
//!
//! - **Highlighting, folding, and symbols** come from the Tree-sitter grammar
//!   in `grammars/` and the manifest's queries.
//! - **Problems as you type** ([`analysis`]): each open document's package is
//!   checked as wasm-tools checks it, with wasm-tools' own parser
//!   (`wit-parser`): the `.wit` files in its folder parsed together, the
//!   packages in the `deps` folder beside them parsed too, and everything
//!   resolved. Problems are shown where they are, in the document or in
//!   another file of the package (in Problems, open or not).
//! - **Completion** ([`complete`]): keywords for the block the cursor is in,
//!   types where a type goes, interface and world paths after `use`,
//!   `import`, `export`, and `include`, and the names a `use` can bring in.
//! - **Hover** ([`hover`]): a name's definition written out as WIT, with its
//!   documentation, from the package or a dependency.
//! - **Go to Definition and Find References** ([`lookup`]): where a name is
//!   defined, in its file or another, and everywhere it's used in the
//!   package and its dependencies (and in the packages that use it).
//!
//! These use the last time the package resolved ([`model`]), so they keep
//! working while what's being typed doesn't parse.

mod analysis;
mod complete;
mod context;
mod hover;
mod lookup;
mod model;
mod paths;

use std::collections::{BTreeMap, BTreeSet};

use flareite_extension_api::events::Event;
use flareite_extension_api::language_features::{
  CompletionItem, CompletionKind, CompletionRequest, HoverRequest, Location, LocationRequest,
};
use flareite_extension_api::types::{
  Activation, Diagnostic, DocumentId, DocumentInfo, LogLevel, Position, Range, Severity,
};
use flareite_extension_api::workspace::FileChanges;
use flareite_extension_api::{Extension, files, host, register, workspace};

use analysis::{Analysis, Problem, Source, analyze};
use complete::CandidateKind;
use lookup::Found;
use model::{Loc, Model};

const LANGUAGE: &str = "wit";

fn log(message: &str) {
  host::log(LogLevel::Info, message);
}

/// A document's text and the version it was read at.
fn document_text(id: DocumentId) -> Option<(u64, String)> {
  let info = host::document(id).ok()?;
  let mut lines = Vec::new();
  let mut version = info.version;
  let mut start = 0;
  while start < info.line_count {
    let slice = host::read_lines(id, start, info.line_count).ok()?;
    if slice.lines.is_empty() {
      break;
    }
    version = slice.version;
    start += slice.lines.len() as u32;
    lines.extend(slice.lines);
  }
  Some((version, lines.join("\n")))
}

/// The position of a byte offset in `text`.
fn position(text: &str, offset: usize) -> Position {
  let mut offset = offset.min(text.len());
  while !text.is_char_boundary(offset) {
    offset -= 1;
  }
  let line_start = text[..offset].rfind('\n').map_or(0, |i| i + 1);
  Position {
    line: text[..offset].matches('\n').count() as u32,
    column: (offset - line_start) as u32,
  }
}

/// The byte offset of a position in `text`.
fn offset(text: &str, at: Position) -> usize {
  let mut start = 0;
  for _ in 0..at.line {
    match text[start..].find('\n') {
      Some(i) => start += i + 1,
      None => return text.len(),
    }
  }
  let end = text[start..].find('\n').map_or(text.len(), |i| start + i);
  let mut offset = (start + at.column as usize).min(end);
  while !text.is_char_boundary(offset) {
    offset -= 1;
  }
  offset
}

fn diagnostic(text: &str, problem: &Problem) -> Diagnostic {
  // An empty range (the end of the file) still marks a character.
  let end = if problem.range.is_empty() {
    problem.range.end + 1
  } else {
    problem.range.end
  };
  Diagnostic {
    range: Range {
      start: position(text, problem.range.start),
      end: position(text, end),
    },
    severity: Severity::Error,
    message: problem.message.clone(),
    code: None,
  }
}

/// The files checked together with a document.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Group {
  /// Identifies the group: the package's folder, or the file checked alone.
  key: String,
  /// The folder whose `deps` holds the dependencies: a change to any `.wit`
  /// file under it may change what the group's check finds.
  root: String,
  main: Vec<String>,
  deps: Vec<Vec<String>>,
}

#[derive(Default)]
struct Wit {
  /// Open WIT documents and their paths (`None` for untitled ones).
  documents: BTreeMap<DocumentId, Option<String>>,
  /// Each document's group when it was last checked.
  groups: BTreeMap<DocumentId, String>,
  watches: Vec<u64>,
  /// Files under a folder, by the folder's key; `None` if it can't be
  /// listed (outside the open folders).
  listings: BTreeMap<String, Option<Vec<String>>>,
  /// Texts of files that aren't open, by key.
  texts: BTreeMap<String, String>,
  /// Folders whose files declare different packages, checked a file at a
  /// time.
  mixed: BTreeSet<String>,
  /// The last model each group resolved, and the group.
  models: BTreeMap<String, (Group, Model)>,
  /// Files not open that problems were published for, and the group that
  /// found them.
  file_problems: BTreeMap<String, String>,
}

impl Wit {
  // ----- Files -----

  fn watch_folders(&mut self) {
    for watch in self.watches.drain(..) {
      workspace::unwatch(watch);
    }
    for folder in workspace::folders() {
      match workspace::watch(&folder.path) {
        Ok(watch) => self.watches.push(watch),
        Err(error) => log(&format!(
          "can't watch {} for changes: {error:?}",
          folder.path
        )),
      }
    }
  }

  fn listing(&mut self, folder: &str) -> Option<Vec<String>> {
    let key = paths::key(folder);
    if let Some(listed) = self.listings.get(&key) {
      return listed.clone();
    }
    let listed = files::list_files(folder).ok().map(|list| {
      list
        .paths
        .into_iter()
        .filter(|path| paths::is_wit(path))
        .collect::<Vec<_>>()
    });
    self.listings.insert(key, listed.clone());
    listed
  }

  fn open_document(&self, path: &str) -> Option<DocumentId> {
    self
      .documents
      .iter()
      .find(|(_, p)| p.as_deref().is_some_and(|p| paths::same(p, path)))
      .map(|(&id, _)| id)
  }

  /// A file's text: an open document's, or the file's (cached).
  fn text(&mut self, path: &str) -> Option<String> {
    if let Some(id) = self.open_document(path) {
      return document_text(id).map(|(_, text)| text);
    }
    let key = paths::key(path);
    if let Some(text) = self.texts.get(&key) {
      return Some(text.clone());
    }
    let text = files::read_file(path).ok()?;
    self.texts.insert(key, text.clone());
    Some(text)
  }

  /// What `path` is checked with. A package is a folder's `.wit` files;
  /// its dependencies are the `deps` folder beside them: a package folder
  /// or a single `.wit` file each. A file in a dependency is checked with
  /// its package and the other dependencies.
  fn group(&mut self, path: &str) -> Group {
    let alone = |path: &str| Group {
      key: paths::key(path),
      root: paths::key(paths::split(path).0),
      main: vec![path.to_owned()],
      deps: Vec::new(),
    };
    let (dir, _) = paths::split(path);
    let (parent, dir_name) = paths::split(dir);
    let (grandparent, parent_name) = paths::split(parent);
    // The folder whose `deps` to use, and the package's folder (none for a
    // single-file package in `deps`).
    let (root, package) = if parent_name.eq_ignore_ascii_case("deps") {
      (grandparent, Some(dir))
    } else if dir_name.eq_ignore_ascii_case("deps") {
      (parent, None)
    } else {
      (dir, Some(dir))
    };
    let Some(listed) = self.listing(root) else {
      return alone(path);
    };
    let deps_folder = paths::join(root, "deps");
    let mut main = Vec::new();
    let mut deps: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for file in &listed {
      if let Some(package) = package
        && paths::same(paths::split(file).0, package)
      {
        main.push(file.clone());
        continue;
      }
      let Some(relative) = paths::relative(&deps_folder, file) else {
        continue;
      };
      let (dep, inside) = match relative.split_once('/') {
        // deps/name/file.wit
        Some((dep, rest)) if !rest.contains('/') => (dep.to_owned(), true),
        Some(_) => continue,
        // deps/file.wit
        None => (relative.clone(), false),
      };
      // Not the package being checked.
      let this = if inside {
        package.is_some_and(|p| paths::same(&paths::join(&deps_folder, &dep), p))
      } else {
        paths::same(file, path)
      };
      if !this {
        deps
          .entry(dep.to_ascii_lowercase())
          .or_default()
          .push(file.clone());
      }
    }
    if package.is_none() {
      main = vec![path.to_owned()];
    } else if !main.iter().any(|m| paths::same(m, path)) {
      // Not listed: new, or ignored.
      main.push(path.to_owned());
    }
    let key = match package {
      Some(package) if !self.mixed.contains(&paths::key(package)) => paths::key(package),
      _ => {
        return Group {
          deps: deps.into_values().collect(),
          ..alone(path)
        };
      }
    };
    Group {
      key,
      root: paths::key(root),
      main,
      deps: deps.into_values().collect(),
    }
  }

  fn group_of(&mut self, id: DocumentId) -> Option<Group> {
    match self.documents.get(&id)? {
      Some(path) => {
        let path = path.clone();
        Some(self.group(&path))
      }
      None => Some(Group {
        key: format!("untitled:{id}"),
        root: format!("untitled:{id}"),
        main: Vec::new(),
        deps: Vec::new(),
      }),
    }
  }

  // ----- Problems -----

  /// Checks a group, and shows what it found.
  fn check(&mut self, group: &Group, untitled: Option<DocumentId>) {
    // The open documents checked, with the text and version read.
    let mut members: Vec<(DocumentId, u64, String, String)> = Vec::new();
    let mut main = Vec::new();
    if let Some(id) = untitled {
      let Some((version, text)) = document_text(id) else {
        return;
      };
      let path = "untitled.wit".to_owned();
      members.push((id, version, path.clone(), text.clone()));
      main.push(Source { path, text });
    }
    for path in &group.main {
      match self.open_document(path) {
        Some(id) => {
          if let Some((version, text)) = document_text(id) {
            members.push((id, version, path.clone(), text.clone()));
            main.push(Source {
              path: path.clone(),
              text,
            });
          }
        }
        None => {
          if let Some(text) = self.text(path) {
            main.push(Source {
              path: path.clone(),
              text,
            });
          }
        }
      }
    }
    let mut deps = Vec::new();
    for dep in &group.deps {
      let sources: Vec<Source> = dep
        .iter()
        .filter_map(|path| {
          self.text(path).map(|text| Source {
            path: path.clone(),
            text,
          })
        })
        .collect();
      deps.push(sources);
    }

    let Analysis {
      problems,
      model,
      mixed,
    } = analyze(&main, &deps);
    if mixed {
      // A folder of unrelated files: each is a package of its own.
      self.mixed.insert(group.key.clone());
      for (id, ..) in members {
        if let Some(group) = self.group_of(id) {
          self.check(&group, None);
        }
      }
      return;
    }
    for &(id, ..) in &members {
      self.groups.insert(id, group.key.clone());
    }
    if let Some(model) = model {
      // A model without the package only fills in for none.
      let complete = model.main().is_some();
      if complete || !self.models.contains_key(&group.key) {
        self.models.insert(group.key.clone(), (group.clone(), model));
      }
    }

    // In the documents checked.
    for (id, version, path, text) in &members {
      let diagnostics: Vec<Diagnostic> = problems
        .iter()
        .filter(|p| &p.path == path)
        .map(|p| diagnostic(text, p))
        .collect();
      if let Err(error) = host::publish_diagnostics(*id, *version, &diagnostics) {
        log(&format!("couldn't show problems: {error:?}"));
      }
    }
    // In files that aren't open; an open document of another group shows
    // its own when that group is checked.
    let mut found: BTreeMap<String, Vec<Diagnostic>> = BTreeMap::new();
    for problem in &problems {
      if members.iter().any(|(_, _, path, _)| *path == problem.path)
        || self.open_document(&problem.path).is_some()
      {
        continue;
      }
      let Some(text) = self.text(&problem.path) else {
        continue;
      };
      found
        .entry(problem.path.clone())
        .or_default()
        .push(diagnostic(&text, problem));
    }
    let stale: Vec<String> = self
      .file_problems
      .iter()
      .filter(|(path, owner)| **owner == group.key && !found.contains_key(*path))
      .map(|(path, _)| path.clone())
      .collect();
    for path in stale {
      let _ = host::publish_file_diagnostics(&path, &[]);
      self.file_problems.remove(&path);
    }
    for (path, diagnostics) in found {
      if let Err(error) = host::publish_file_diagnostics(&path, &diagnostics) {
        log(&format!("couldn't show problems in {path}: {error:?}"));
      }
      self.file_problems.insert(path, group.key.clone());
    }
  }

  /// Checks the groups of the open documents that `filter` picks, once
  /// each.
  fn check_where(&mut self, filter: impl Fn(&Group) -> bool) {
    let ids: Vec<DocumentId> = self.documents.keys().copied().collect();
    let mut checked = BTreeSet::new();
    for id in ids {
      let Some(group) = self.group_of(id) else {
        continue;
      };
      if !filter(&group) || !checked.insert(group.key.clone()) {
        continue;
      }
      let untitled = self.documents.get(&id).is_some_and(Option::is_none);
      self.check(&group, untitled.then_some(id));
    }
  }

  fn check_all(&mut self) {
    self.check_where(|_| true);
  }

  fn opened(&mut self, info: DocumentInfo) {
    if info.language.as_deref() != Some(LANGUAGE) {
      return;
    }
    self.documents.insert(info.id, info.path.clone());
    if let Some(path) = &info.path {
      // Read from the document from now on.
      self.texts.remove(&paths::key(path));
    }
    if let Some(group) = self.group_of(info.id) {
      let untitled = info.path.is_none();
      self.check(&group, untitled.then_some(info.id));
    }
  }

  fn changed(&mut self, id: DocumentId) {
    let Some(group) = self.group_of(id) else {
      return;
    };
    // Others with the same deps may use what it declares.
    let root = group.root.clone();
    self.check_where(|g| g.root == root || g.key == group.key);
  }

  fn closed(&mut self, id: DocumentId) {
    let Some(path) = self.documents.remove(&id) else {
      return;
    };
    let key = self.groups.remove(&id);
    if let Some(path) = path {
      self.texts.remove(&paths::key(&path));
    }
    // Its group's last document: forget what it found.
    if let Some(key) = key
      && !self.groups.values().any(|k| *k == key)
    {
      self.models.remove(&key);
      let paths: Vec<String> = self
        .file_problems
        .iter()
        .filter(|(_, owner)| **owner == key)
        .map(|(path, _)| path.clone())
        .collect();
      for path in paths {
        let _ = host::publish_file_diagnostics(&path, &[]);
        self.file_problems.remove(&path);
      }
    }
  }

  fn files_changed(&mut self, changes: &FileChanges) {
    if changes.overflow {
      self.listings.clear();
      self.texts.clear();
      self.check_all();
      return;
    }
    let mut relevant = false;
    for path in &changes.paths {
      if paths::is_wit(path) {
        relevant = true;
        self.texts.remove(&paths::key(path));
        // Added or removed: the folders' listings change.
        let listed = self
          .listings
          .values()
          .flatten()
          .any(|list| list.iter().any(|p| paths::same(p, path)));
        if !listed || files::read_file(path).is_err() {
          self.listings.clear();
        }
      } else if !paths::split(path).1.contains('.') {
        // A folder, perhaps: a dependency added or removed.
        let key = paths::key(path);
        if self
          .listings
          .keys()
          .any(|folder| folder.starts_with(&key) || key.starts_with(folder.as_str()))
        {
          self.listings.clear();
          relevant = true;
        }
      }
    }
    if relevant {
      self.check_all();
    }
  }

  // ----- Completion, hover, definitions, and references -----

  /// The key of the group whose model a document uses.
  fn model_key(&mut self, id: DocumentId) -> Option<String> {
    match self.groups.get(&id) {
      Some(key) => Some(key.clone()),
      None => Some(self.group_of(id)?.key),
    }
  }

  fn model_for(&mut self, id: DocumentId) -> Option<&Model> {
    let key = self.model_key(id)?;
    self.models.get(&key).map(|(_, model)| model)
  }

  /// What the name at `at` in a document refers to: where it's defined, and
  /// the names it may be written as.
  fn target(&mut self, id: DocumentId, text: &str, at: usize) -> Option<Target> {
    let path = self.documents.get(&id)?.clone();
    let key = self.model_key(id)?;
    let (_, model) = self.models.get(&key)?;
    let start = context::run_start(text, at, context::is_id_char);
    let end = context::run_end(text, at, context::is_id_char);
    if start == end {
      return None;
    }
    let home = path.as_deref().and_then(|p| model.home_of(p));
    let cursor = context::at(text, start);
    let found = lookup::find(model, home, text, start..end, &cursor)?;
    let name = match found {
      Found::Item(item) => &item.name,
      Found::Member(_, member) => &member.name,
      Found::Interface(_, iface) => &iface.name,
      Found::World(_, world) => &world.name,
      Found::Package(package) => {
        return Some(Target::Package {
          name: package.name.clone(),
          files: package.files.clone(),
        });
      }
    };
    Some(Target::Name {
      loc: found.loc()?.clone(),
      name: name.clone(),
    })
  }

  /// Where a definition is now: `loc` if the name's still there, else where
  /// the name is nearest it (the package hasn't resolved since an edit).
  fn now_at(&mut self, loc: &Loc, names: &[&str]) -> Option<Location> {
    let text = self.text(&loc.path)?;
    let range = loc.range.start.min(text.len())..loc.range.end.min(text.len());
    let there = text.get(range.clone()).map(|t| t.trim_start_matches('%'));
    let range = if there.is_some_and(|t| names.contains(&t)) {
      range
    } else {
      names
        .iter()
        .flat_map(|name| words(&text, name))
        .min_by_key(|r| r.start.abs_diff(loc.range.start))?
    };
    Some(location(&loc.path, &text, range))
  }

  fn definition(&mut self, request: LocationRequest) -> Option<Location> {
    let (_, text) = document_text(request.document)?;
    let at = offset(&text, request.position);
    match self.target(request.document, &text, at)? {
      Target::Name { loc, name } => {
        if !paths::is_absolute(&loc.path) {
          return None;
        }
        let original = self.name_at(&loc);
        let names: Vec<&str> = [name.as_str()].into_iter().chain(original.as_deref()).collect();
        self.now_at(&loc, &names)
      }
      // Its `package` line.
      Target::Package { name, files } => files.iter().find_map(|path| {
        let text = self.text(path)?;
        words(&text, &name)
          .find(|r| text[..r.start].trim_end().ends_with("package"))
          .map(|range| location(path, &text, range))
      }),
    }
  }

  /// The name at a definition, as its file has it now.
  fn name_at(&mut self, loc: &Loc) -> Option<String> {
    let text = self.text(&loc.path)?;
    let name = text.get(loc.range.clone())?.trim_start_matches('%');
    (!name.is_empty() && name.chars().all(context::is_id_char)).then(|| name.to_owned())
  }

  fn references(&mut self, request: LocationRequest) -> Option<Vec<Location>> {
    let (_, text) = document_text(request.document)?;
    let at = offset(&text, request.position);
    let Target::Name { loc, name } = self.target(request.document, &text, at)? else {
      return None;
    };
    if !paths::is_absolute(&loc.path) {
      return None;
    }
    let key = self.model_key(request.document)?;
    // Every model that knows where it's defined: its group's, and those of
    // packages that use that one.
    let scans: Vec<(String, Vec<String>)> = self
      .models
      .iter()
      .filter(|(k, (_, model))| **k == key || model.home_of(&loc.path).is_some())
      .map(|(k, (group, _))| {
        let files = group.main.iter().chain(group.deps.iter().flatten());
        (k.clone(), files.cloned().collect())
      })
      .collect();
    let mut texts: BTreeMap<String, (String, String)> = BTreeMap::new();
    for (_, files) in &scans {
      for path in files {
        if !texts.contains_key(&paths::key(path))
          && let Some(text) = self.text(path)
        {
          texts.insert(paths::key(path), (path.clone(), text));
        }
      }
    }
    // The names it may be written as: its own, and what a use renames it to.
    let mut names: BTreeSet<String> = BTreeSet::from([name]);
    names.extend(self.name_at(&loc));
    let originals: Vec<String> = names.iter().cloned().collect();
    for (_, text) in texts.values() {
      for original in &originals {
        names.extend(aliases(text, original));
      }
    }

    let mut found: BTreeSet<(String, usize, usize)> = BTreeSet::new();
    let mut locations = Vec::new();
    for (k, files) in &scans {
      let Some((_, model)) = self.models.get(k) else {
        continue;
      };
      for path in files {
        let Some((path, text)) = texts.get(&paths::key(path)) else {
          continue;
        };
        let home = model.home_of(path);
        for (range, cursor) in context::tokens(text, |word| names.contains(word)) {
          let Some(target) = lookup::find(model, home, text, range.clone(), &cursor) else {
            continue;
          };
          if target.loc() == Some(&loc)
            && found.insert((paths::key(path), range.start, range.end))
            && locations.len() < MAX_REFERENCES
          {
            locations.push(location(path, text, range));
          }
        }
      }
    }
    Some(locations)
  }
}

/// The most locations Find References gives.
const MAX_REFERENCES: usize = 10_000;

/// What a name refers to, kept after the model's borrowed.
enum Target {
  Name { loc: Loc, name: String },
  Package { name: String, files: Vec<String> },
}

fn location(path: &str, text: &str, range: std::ops::Range<usize>) -> Location {
  Location {
    path: path.to_owned(),
    range: Range {
      start: position(text, range.start),
      end: position(text, range.end),
    },
  }
}

/// Where `name` is in `text` as a whole name (a `%` before it is allowed).
fn words<'a>(text: &'a str, name: &'a str) -> impl Iterator<Item = std::ops::Range<usize>> + 'a {
  text.match_indices(name).filter_map(move |(start, _)| {
    let end = start + name.len();
    let before = text[..start].chars().next_back();
    let after = text[end..].chars().next();
    let whole = !before.is_some_and(|c| context::is_id_char(c) && c != '%')
      && !after.is_some_and(context::is_id_char);
    whole.then_some(start..end)
  })
}

/// The names `use x.{name as alias}` gives `name` in `text`.
fn aliases(text: &str, name: &str) -> Vec<String> {
  words(text, name)
    .filter_map(|range| {
      let rest = text[range.end..].trim_start().strip_prefix("as")?;
      if !rest.starts_with(char::is_whitespace) {
        return None;
      }
      let rest = rest.trim_start();
      let end = rest.find(|c: char| !context::is_id_char(c)).unwrap_or(rest.len());
      let alias = rest[..end].trim_start_matches('%');
      (!alias.is_empty()).then(|| alias.to_owned())
    })
    .collect()
}

fn completion_kind(kind: CandidateKind) -> CompletionKind {
  match kind {
    CandidateKind::Keyword => CompletionKind::Keyword,
    CandidateKind::Builtin => CompletionKind::Keyword,
    CandidateKind::Struct => CompletionKind::Struct,
    CandidateKind::Enum => CompletionKind::Enum,
    CandidateKind::Class => CompletionKind::Class,
    CandidateKind::Alias => CompletionKind::TypeParameter,
    CandidateKind::Interface => CompletionKind::Interface,
    CandidateKind::Module => CompletionKind::Module,
  }
}

impl Extension for Wit {
  fn activate(_: Activation) -> Result<Self, String> {
    let mut extension = Wit::default();
    extension.watch_folders();
    Ok(extension)
  }

  fn handle_event(&mut self, event: Event) -> Result<(), String> {
    match event {
      Event::DocumentOpened(info) => self.opened(info),
      Event::DocumentChanged(change) => {
        if self.documents.contains_key(&change.document) {
          self.changed(change.document);
        }
      }
      Event::DocumentClosed(id) => self.closed(id),
      Event::FilesChanged(changes) if self.watches.contains(&changes.watch) => {
        self.files_changed(&changes);
      }
      Event::FolderChanged => {
        self.listings.clear();
        self.texts.clear();
        self.mixed.clear();
        self.watch_folders();
        self.check_all();
      }
      _ => {}
    }
    Ok(())
  }

  fn provide_completions(
    &mut self,
    request: CompletionRequest,
  ) -> Result<Vec<CompletionItem>, String> {
    let Some((_, text)) = document_text(request.document) else {
      return Ok(Vec::new());
    };
    let at = offset(&text, request.position);
    let model = self.model_for(request.document);
    let candidates = complete::completions(&text, at, model);
    Ok(
      candidates
        .into_iter()
        .take(1000)
        .map(|c| CompletionItem {
          label: c.label,
          kind: completion_kind(c.kind),
          detail: c.detail,
          start: position(&text, c.start),
          insert: c.insert,
          filter: None,
          sort: Some(c.sort),
          deprecated: false,
        })
        .collect(),
    )
  }

  fn provide_hover(&mut self, request: HoverRequest) -> Result<Option<String>, String> {
    let Some((_, text)) = document_text(request.document) else {
      return Ok(None);
    };
    let at = offset(&text, request.position);
    let path = self.documents.get(&request.document).cloned().flatten();
    let model = self.model_for(request.document);
    let home = model.and_then(|m| m.home_of(path.as_deref()?));
    Ok(hover::hover(&text, at, model, home))
  }

  fn provide_definition(&mut self, request: LocationRequest) -> Result<Option<Location>, String> {
    Ok(self.definition(request))
  }

  fn provide_references(
    &mut self,
    request: LocationRequest,
  ) -> Result<Option<Vec<Location>>, String> {
    Ok(self.references(request))
  }
}

register!(Wit);

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn converts_positions() {
    let text = "ab\ncdé\nf";
    assert_eq!(position(text, 4), Position { line: 1, column: 1 });
    assert_eq!(offset(text, Position { line: 1, column: 4 }), 7);
    assert_eq!(offset(text, Position { line: 9, column: 0 }), text.len());
    let problem = Problem {
      path: String::new(),
      range: 8..8,
      message: String::new(),
    };
    let d = diagnostic(text, &problem);
    assert_eq!(d.range.start, Position { line: 2, column: 0 });
    assert_eq!(d.range.end, Position { line: 2, column: 1 });
  }

  #[test]
  fn finds_whole_names_and_aliases() {
    let text = "use x.{point as p, %point, points, point-x};\nuse y.{point as\n  %q};";
    let starts: Vec<usize> = words(text, "point").map(|r| r.start).collect();
    assert_eq!(starts, [7, 20, 52]);
    assert_eq!(aliases(text, "point"), ["p", "q"]);
  }
}
