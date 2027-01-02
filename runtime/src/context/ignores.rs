//! Ignore rules for single paths, with the same precedence as the index walk: the nearest folder
//! wins, and custom files come before `.ignore`, `.gitignore`, and `.git/info/exclude`.

use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const CUSTOM_FILES: &[&str] = &[".anvilignore", ".cortexignore"];
/// The kinds from this one on are git's own and stop at a repository root.
const GIT_KINDS: usize = 2;

pub fn is_ignore_file(name: &str) -> bool {
    matches!(name, ".gitignore" | ".ignore") || CUSTOM_FILES.contains(&name)
}

struct Rules {
    kinds: [Gitignore; 4],
    repo: bool,
}

/// Rules read so far; keep one for a batch of paths, not longer, because the files can change.
#[derive(Default)]
pub struct Ignores {
    rules: HashMap<PathBuf, Arc<Rules>>,
    folders: HashMap<PathBuf, bool>,
}

fn read(dir: &Path, names: &[&str]) -> Gitignore {
    let mut b = GitignoreBuilder::new(dir);
    let mut any = false;
    for f in names.iter().map(|n| dir.join(n)).filter(|f| f.is_file()) {
        b.add(f);
        any = true;
    }
    if any { b.build().unwrap_or_else(|_| Gitignore::empty()) } else { Gitignore::empty() }
}

impl Ignores {
    fn rules(&mut self, dir: &Path) -> Arc<Rules> {
        if let Some(r) = self.rules.get(dir) {
            return r.clone();
        }
        let r = Arc::new(Rules {
            kinds: [read(dir, CUSTOM_FILES), read(dir, &[".ignore"]), read(dir, &[".gitignore"]), read(dir, &[".git/info/exclude"])],
            repo: dir.join(".git").exists(),
        });
        self.rules.insert(dir.to_path_buf(), r.clone());
        r
    }

    fn matched(&mut self, path: &Path, is_dir: bool) -> bool {
        let chain: Vec<Arc<Rules>> = path.ancestors().skip(1).map(|d| self.rules(d)).collect();
        for kind in 0..4 {
            for r in &chain {
                match r.kinds[kind].matched(path, is_dir) {
                    Match::None => {}
                    m => return m.is_ignore(),
                }
                if kind >= GIT_KINDS && r.repo {
                    break;
                }
            }
        }
        false
    }

    /// True when `rel`, or a folder on the way to it, is ignored.
    pub fn ignored(&mut self, root: &Path, rel: &str, is_dir: bool) -> bool {
        let mut at = root.to_path_buf();
        let mut parts = rel.split('/').peekable();
        while let Some(part) = parts.next() {
            at.push(part);
            let dir = is_dir || parts.peek().is_some();
            let hit = match self.folders.get(&at).filter(|_| dir) {
                Some(&v) => v,
                None => {
                    let v = self.matched(&at, dir);
                    if dir {
                        self.folders.insert(at.clone(), v);
                    }
                    v
                }
            };
            if hit {
                return true;
            }
        }
        false
    }
}
