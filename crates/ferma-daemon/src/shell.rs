//! Shell integration (FR-HIS-8, ADR-0016): the OSC 133 marks a shell prints around its
//! prompts and commands. zsh, the shell of macOS, gets them by itself: a session's default
//! shell starts with Ferma's startup folder (ZDOTDIR), which hands over to the user's own
//! files at once. bash and fish add them by hand (`fermactl shell-integration bash`).

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const ZSHENV: &str = include_str!("../shell/zsh/.zshenv");
pub const ZSH: &str = include_str!("../shell/ferma.zsh");

/// The scripts on disk for this fermad, written once: a folder of the user's own (0700) in
/// the per-user temporary folder, named by version so an older fermad's files never apply.
pub fn dir() -> Option<&'static Path> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| write_all(&std::env::temp_dir().join(format!("ferma-shell-{}", env!("CARGO_PKG_VERSION")))).ok())
        .as_deref()
}

fn write_all(root: &Path) -> std::io::Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true).mode(0o700);
    b.create(root.join("zsh"))?;
    // Ours and only ours: a folder someone else made there is not used.
    let meta = std::fs::symlink_metadata(root)?;
    if !meta.is_dir() || std::os::unix::fs::MetadataExt::uid(&meta) != own_uid() {
        return Err(std::io::Error::other("the shell integration folder is not ours"));
    }
    std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700))?;
    for (path, text) in [("zsh/.zshenv", ZSHENV), ("ferma.zsh", ZSH)] {
        let p = root.join(path);
        if std::fs::read_to_string(&p).ok().as_deref() != Some(text) {
            std::fs::write(&p, text)?;
        }
    }
    Ok(root.to_path_buf())
}

/// This user's id: the owner of the per-user temporary folder of macOS (`TMPDIR`, 0700),
/// without a system call that would need `unsafe` here (CLAUDE.md, invariant 7).
fn own_uid() -> u32 {
    std::fs::metadata(std::env::temp_dir()).map(|m| std::os::unix::fs::MetadataExt::uid(&m)).unwrap_or(u32::MAX)
}

/// Variables that make the default shell `shell_name` load the marks: zsh only; another
/// shell adds them by hand. `zdotdir`: the ZDOTDIR the shell would get otherwise, which
/// Ferma's .zshenv puts back.
pub fn environment(shell_name: &str, dir: &Path, zdotdir: Option<&OsStr>) -> Vec<(OsString, OsString)> {
    if shell_name != "zsh" {
        return Vec::new();
    }
    let mut env = vec![("FERMA_SHELL_INTEGRATION".into(), dir.as_os_str().to_owned())];
    if let Some(z) = zdotdir {
        env.push(("FERMA_ZDOTDIR".into(), z.to_owned()));
    }
    env.push(("ZDOTDIR".into(), dir.join("zsh").into_os_string()));
    env
}

