//! Paths as the host gives them: absolute, with `\` on Windows.

/// The folder a path is in, and its name.
pub fn split(path: &str) -> (&str, &str) {
  match path.rfind(['/', '\\']) {
    Some(i) => (&path[..i], &path[i + 1..]),
    None => ("", path),
  }
}

pub fn is_windows(path: &str) -> bool {
  path.as_bytes().get(1) == Some(&b':') || path.starts_with("\\\\")
}

/// Not an untitled document's stand-in name.
pub fn is_absolute(path: &str) -> bool {
  path.starts_with('/') || is_windows(path)
}

/// A key to compare paths by: `/` separators, and on Windows any case.
pub fn key(path: &str) -> String {
  let path = path.trim_end_matches(['/', '\\']).replace('\\', "/");
  if is_windows(&path) {
    path.to_ascii_lowercase()
  } else {
    path
  }
}

pub fn same(a: &str, b: &str) -> bool {
  key(a) == key(b)
}

/// `path` relative to `folder` with `/` separators, if it's inside it.
pub fn relative(folder: &str, path: &str) -> Option<String> {
  let folder = key(folder);
  let path_key = key(path);
  let rest = path_key.strip_prefix(&folder)?.strip_prefix('/')?;
  // In the path's own case.
  let start = path.len() - rest.len();
  Some(path[start..].replace('\\', "/")).filter(|rest| !rest.is_empty())
}

/// `name` inside `folder`, in the folder's style.
pub fn join(folder: &str, name: &str) -> String {
  let separator = if is_windows(folder) { '\\' } else { '/' };
  format!("{}{separator}{name}", folder.trim_end_matches(['/', '\\']))
}

pub fn is_wit(path: &str) -> bool {
  path.to_ascii_lowercase().ends_with(".wit")
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn splits_compares_and_relates() {
    assert_eq!(split("D:\\p\\wit\\a.wit"), ("D:\\p\\wit", "a.wit"));
    assert!(same("D:\\P\\wit", "d:/p/wit/"));
    assert!(!same("/p/A", "/p/a"));
    assert_eq!(
      relative("D:\\p\\wit", "D:\\p\\WIT\\deps\\Io\\a.wit").as_deref(),
      Some("deps/Io/a.wit")
    );
    assert_eq!(relative("/p/wit", "/p/witx/a.wit"), None);
    assert_eq!(join("D:\\p", "deps"), "D:\\p\\deps");
    assert!(is_wit("x/A.WIT") && !is_wit("a.wat"));
  }
}
