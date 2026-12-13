use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use directories::ProjectDirs;
use sha2::{Digest, Sha256};

pub fn project_dirs() -> Result<ProjectDirs> {
    ProjectDirs::from("", "", "nqt").context("could not locate the nqt application directories")
}

pub struct KnowledgeBase {
    pub root: PathBuf,
    pub index: PathBuf,
    pub initialized: bool,
}

pub fn find_knowledge_base(root: Option<PathBuf>, indexes: &Path) -> Result<KnowledgeBase> {
    if let Some(root) = root {
        return lookup(canonical_directory(&root)?, indexes);
    }

    let cwd = canonical_directory(&env::current_dir()?)?;
    let current = lookup(cwd, indexes)?;
    if current.initialized {
        return Ok(current);
    }
    for ancestor in current.root.ancestors().skip(1) {
        let candidate = lookup(ancestor.to_owned(), indexes)?;
        if candidate.initialized {
            return Ok(candidate);
        }
    }
    Ok(current)
}

fn canonical_directory(path: &Path) -> Result<PathBuf> {
    let root = path
        .canonicalize()
        .with_context(|| format!("could not resolve knowledge base root {}", path.display()))?;
    let metadata = root
        .metadata()
        .with_context(|| format!("could not access knowledge base root {}", root.display()))?;
    if !metadata.is_dir() {
        bail!("knowledge base root is not a directory: {}", path.display());
    }
    Ok(root)
}

fn lookup(root: PathBuf, indexes: &Path) -> Result<KnowledgeBase> {
    let index = indexes.join(format!("{:x}.sqlite3", hash_root(&root)));
    let initialized = match fs::metadata(&index) {
        Ok(metadata) if metadata.is_file() => true,
        Ok(_) => bail!("index path is not a file: {}", index.display()),
        Err(error) if error.kind() == ErrorKind::NotFound => false,
        Err(error) => {
            return Err(error)
                .with_context(|| format!("could not access index {}", index.display()));
        }
    };
    Ok(KnowledgeBase {
        root,
        index,
        initialized,
    })
}

fn hash_root(root: &Path) -> sha2::digest::Output<Sha256> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Sha256::digest(root.as_os_str().as_bytes())
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let mut hash = Sha256::new();
        for unit in root.as_os_str().encode_wide() {
            hash.update(unit.to_le_bytes());
        }
        hash.finalize()
    }
}
