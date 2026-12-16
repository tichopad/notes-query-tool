use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use ignore::gitignore::{Gitignore, GitignoreBuilder};
use nqt_core::{Source, SourceEvent};
use walkdir::{DirEntry, WalkDir};

pub fn discover(root: &Path) -> impl Iterator<Item = SourceEvent> + '_ {
    source_entries(root).map(move |entry| match entry {
        Ok(entry) => read_source(root, &entry),
        Err(issue) => SourceEvent::Incomplete(issue),
    })
}

pub fn source_entries(root: &Path) -> impl Iterator<Item = Result<DirEntry, String>> + '_ {
    let mut walk = WalkDir::new(root).follow_root_links(false).into_iter();
    let mut rules = Vec::<(usize, Gitignore)>::new();
    std::iter::from_fn(move || {
        while let Some(entry) = walk.next() {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => return Some(Err(error.to_string())),
            };
            let depth = entry.depth();
            let is_dir = entry.file_type().is_dir();
            if depth == 0 && !is_dir {
                return Some(Err(format!(
                    "{}: knowledge base root is no longer a directory",
                    root.display(),
                )));
            }
            while rules.last().is_some_and(|(level, _)| *level >= depth) {
                rules.pop();
            }
            match include_entry(&entry, &rules) {
                Ok(true) => {}
                Ok(false) => {
                    if is_dir {
                        walk.skip_current_dir();
                    }
                    continue;
                }
                Err(issue) => {
                    if is_dir {
                        walk.skip_current_dir();
                    }
                    return Some(Err(issue));
                }
            }
            if is_dir {
                match ignore_rules(entry.path()) {
                    Ok(Some(matcher)) => rules.push((depth, matcher)),
                    Ok(None) => {}
                    Err(issue) => {
                        walk.skip_current_dir();
                        return Some(Err(issue));
                    }
                }
            } else if entry.file_type().is_file()
                && entry
                    .path()
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| {
                        ["md", "markdown", "txt"]
                            .iter()
                            .any(|supported| ext.eq_ignore_ascii_case(supported))
                    })
            {
                return Some(Ok(entry));
            }
        }
        None
    })
}

fn include_entry(entry: &DirEntry, rules: &[(usize, Gitignore)]) -> Result<bool, String> {
    if entry.depth() == 0 {
        return Ok(true);
    }
    let is_dir = entry.file_type().is_dir();
    if is_hidden(entry)?
        || (is_dir
            && matches!(
                entry.file_name().to_str(),
                Some("node_modules" | "bower_components" | "vendor" | "__pycache__")
            ))
    {
        return Ok(false);
    }

    // The nearest directory with a matching rule takes precedence.
    let matched = rules
        .iter()
        .rev()
        .map(|(_, matcher)| matcher.matched(entry.path(), is_dir))
        .find(|matched| !matched.is_none());
    Ok(!matched.is_some_and(|matched| matched.is_ignore()))
}

fn is_hidden(entry: &DirEntry) -> Result<bool, String> {
    let dotfile = entry.file_name().as_encoded_bytes().starts_with(b".");
    #[cfg(windows)]
    if !dotfile {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_HIDDEN: u32 = 0x02;
        return entry
            .metadata()
            .map(|metadata| metadata.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0)
            .map_err(|error| error.to_string());
    }
    Ok(dotfile)
}

fn ignore_rules(dir: &Path) -> Result<Option<Gitignore>, String> {
    let path = dir.join(".nqtignore");
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => return Err(format!("{}: expected a regular file", path.display())),
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    }
    let mut builder = GitignoreBuilder::new(dir);
    if let Some(error) = builder.add(&path) {
        return Err(error.to_string());
    }
    builder
        .build()
        .map(Some)
        .map_err(|error| format!("{}: {error}", path.display()))
}

fn read_source(root: &Path, entry: &DirEntry) -> SourceEvent {
    let path = entry.path();
    let relative = path.strip_prefix(root).expect("walk entry outside root");
    let id = match relative.to_str() {
        Some(id) => id.replace(std::path::MAIN_SEPARATOR, "/"),
        None => {
            return SourceEvent::Incomplete(format!(
                "{}: source path is not UTF-8",
                path.display(),
            ));
        }
    };
    match fs::read_to_string(path) {
        Ok(text) => SourceEvent::Source(Source { id, text }),
        Err(error) => SourceEvent::Incomplete(format!("{}: {error}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn walks_utf8_text_and_honors_only_nqt_exclusions() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("notes");
        fs::create_dir(&root).unwrap();
        fs::write(parent.path().join(".nqtignore"), "parent.txt\n").unwrap();
        for (path, text) in [
            (".gitignore", "kept.markdown\n"),
            (".nqtignore", "*.md\n!nested/*.md\n/root-only.txt\n"),
            ("nested/.nqtignore", "exclude.md\n"),
            ("nested/exclude.md", "excluded by nested ignore"),
            ("nested/include.md", "included by root negation"),
            ("nested/root-only.txt", "not excluded by anchored pattern"),
            ("nested/.private.txt", "hidden file"),
            (".secrets/secret.txt", "hidden directory"),
            ("node_modules/vendor.txt", "dependency"),
            ("nested/vendor/module.txt", "nested dependency"),
            ("parent.txt", "parent ignore does not apply"),
            ("kept.markdown", "gitignore does not apply"),
            ("root-only.txt", "excluded by anchored pattern"),
            ("excluded.md", "excluded by wildcard"),
            ("český.TXT", "říjen"),
            ("photo.png", "unsupported format"),
        ] {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        let sources = discover(&root)
            .map(|event| match event {
                SourceEvent::Source(source) => (source.id, source.text),
                SourceEvent::Incomplete(issue) => panic!("{issue}"),
            })
            .collect::<BTreeSet<_>>();
        assert_eq!(
            sources,
            BTreeSet::from([
                ("kept.markdown".into(), "gitignore does not apply".into()),
                (
                    "nested/include.md".into(),
                    "included by root negation".into()
                ),
                (
                    "nested/root-only.txt".into(),
                    "not excluded by anchored pattern".into(),
                ),
                ("parent.txt".into(), "parent ignore does not apply".into()),
                ("český.TXT".into(), "říjen".into()),
            ]),
        );
    }

    #[test]
    fn invalid_utf8_is_an_incomplete_scan() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("invalid.txt"), [0xff]).unwrap();
        let events: Vec<_> = discover(root.path()).collect();
        assert!(matches!(
            events.as_slice(),
            [SourceEvent::Incomplete(issue)] if issue.contains("invalid.txt")
        ));
    }

    #[test]
    fn unreadable_ignore_rules_make_discovery_incomplete() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join(".nqtignore"), [0xff]).unwrap();
        fs::write(root.path().join("note.txt"), "not discovered").unwrap();
        let events: Vec<_> = discover(root.path()).collect();
        assert!(matches!(
            events.as_slice(),
            [SourceEvent::Incomplete(issue)] if issue.contains(".nqtignore")
        ));
    }

    #[cfg(unix)]
    #[test]
    fn does_not_follow_links_outside_the_knowledge_base() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let file = outside.path().join("linked.txt");
        fs::write(&file, "private").unwrap();
        symlink(file, root.path().join("linked.txt")).unwrap();
        symlink(outside.path(), root.path().join("outside")).unwrap();
        assert_eq!(discover(root.path()).count(), 0);
    }
}
