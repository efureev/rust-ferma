//! Shell integration (FR-HIS-8, ADR-0016): the OSC 133 marks a shell prints around its
//! prompts and commands. zsh, the shell of macOS, gets them by itself: a session's default
//! shell starts with Ferma's startup folder (ZDOTDIR), which hands over to the user's own
//! files at once. bash and fish add them by hand (`fermactl shell-integration bash`).

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

pub const ZSHENV: &str = include_str!("../shell/zsh/.zshenv");
pub const ZSH: &str = include_str!("../shell/ferma.zsh");

/// The scripts on disk for this fermad: a folder of the user's own (0700) in Application
/// Support, named by version so an older fermad's files never apply. Checked and written
/// again for every new session: a ZDOTDIR without its .zshenv would make zsh skip the user's
/// own files, so a folder something removed (a cleaner, the user) must not be handed out.
/// Not the temporary folder: macOS deletes files there that are a few days old.
pub fn dir() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME").filter(|h| !h.is_empty())?);
    let owner = std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(&home).ok()?);
    let root = home.join("Library/Application Support/Ferma").join(format!("shell-{}", env!("CARGO_PKG_VERSION")));
    write_all(&root, owner).ok()
}

/// Writes the scripts under `root` unless they are there already; `root` must belong to
/// `owner`, the owner of the home folder.
fn write_all(root: &Path, owner: u32) -> std::io::Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true).mode(0o700);
    b.create(root.join("zsh"))?;
    // Ours and only ours: a folder someone else made there is not used.
    let meta = std::fs::symlink_metadata(root)?;
    if !meta.is_dir() || std::os::unix::fs::MetadataExt::uid(&meta) != owner {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder that goes with its test, one that failed included.
    struct Temp(PathBuf);

    impl std::ops::Deref for Temp {
        type Target = Path;
        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp(name: &str) -> Temp {
        let d = std::env::temp_dir().join(format!("ferma-shell-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Temp(d)
    }

    fn uid() -> u32 {
        std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(std::env::temp_dir()).unwrap())
    }

    /// An interactive zsh started as Ferma starts it, with `home` as HOME; what it prints.
    fn zsh(home: &Path, integration: &Path, zdotdir: Option<&OsStr>, script: &str) -> String {
        let mut c = std::process::Command::new("/bin/zsh");
        c.env_clear().env("HOME", home).env("PATH", "/usr/bin:/bin").args(["-i", "-c", script]);
        for (k, v) in environment("zsh", integration, zdotdir) {
            c.env(k, v);
        }
        let out = c.output().unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    #[test]
    fn zsh_reads_the_users_own_files_and_gets_the_marks() {
        // FR-HIS-8: the integration hands over at once; nothing of the user's start changes.
        let (home, dir) = (temp("home"), temp("dir"));
        let integration = write_all(&dir.join("x"), uid()).unwrap();
        std::fs::write(home.join(".zshenv"), "echo env-ran\n").unwrap();
        std::fs::write(home.join(".zshrc"), "echo rc-ran\n").unwrap();
        let out =
            zsh(&home, &integration, None, "echo \"zdotdir=[$ZDOTDIR]\"; echo $precmd_functions $preexec_functions");
        assert!(out.contains("env-ran") && out.contains("rc-ran"), "{out}");
        assert!(out.contains("zdotdir=[]"), "ZDOTDIR is gone again: {out}");
        assert!(out.contains("_ferma_precmd") && out.contains("_ferma_preexec"), "{out}");
    }

    #[test]
    fn a_zdotdir_of_the_user_is_kept() {
        // Set in ~/.zshenv, as most people do, or given to the shell: .zshrc comes from there.
        let (home, dir) = (temp("home2"), temp("dir2"));
        let integration = write_all(&dir.join("x"), uid()).unwrap();
        let cfg = home.join("cfg");
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::write(home.join(".zshenv"), "ZDOTDIR=$HOME/cfg\n").unwrap();
        std::fs::write(cfg.join(".zshrc"), "echo cfg-rc-ran\n").unwrap();
        let out = zsh(&home, &integration, None, "echo \"zdotdir=[$ZDOTDIR]\"");
        assert!(out.contains("cfg-rc-ran"), "{out}");
        assert!(out.contains(&format!("zdotdir=[{}]", cfg.display())), "{out}");
        // Given to the shell from outside.
        std::fs::remove_file(home.join(".zshenv")).unwrap();
        std::fs::write(cfg.join(".zshenv"), "echo cfg-env-ran\n").unwrap();
        let out = zsh(&home, &integration, Some(cfg.as_os_str()), "echo \"zdotdir=[$ZDOTDIR]\"");
        assert!(out.contains("cfg-env-ran") && out.contains("cfg-rc-ran"), "{out}");
        assert!(out.contains(&format!("zdotdir=[{}]", cfg.display())), "{out}");
    }

    #[test]
    fn loading_the_marks_twice_ends_no_startup_file() {
        // Review: a `return` in the script, run by an eval in ~/.zshrc while Ferma had loaded the
        // marks already, ended the user's .zshrc there. The same for bash.
        let (home, dir) = (temp("home3"), temp("dir3"));
        let integration = write_all(&dir.join("x"), uid()).unwrap();
        std::fs::write(
            home.join(".zshrc"),
            format!("eval \"$(cat {}/ferma.zsh)\"\necho rc-went-on\n", integration.display()),
        )
        .unwrap();
        let out = zsh(&home, &integration, None, "echo $precmd_functions");
        assert!(out.contains("rc-went-on"), "{out}");
        assert_eq!(out.matches("_ferma_precmd").count(), 1, "hooked once: {out}");

        let rc = home.join("bashrc");
        let script = home.join("ferma.bash");
        std::fs::write(&script, include_str!("../shell/ferma.bash")).unwrap();
        let line = format!("eval \"$(cat {})\"\n", script.display());
        std::fs::write(&rc, format!("{line}{line}echo bashrc-went-on\n")).unwrap();
        let out = std::process::Command::new("/bin/bash")
            .env_clear()
            .env("HOME", &*home)
            .env("PATH", "/usr/bin:/bin")
            .args(["--rcfile".as_ref(), rc.as_os_str(), "-i".as_ref(), "-c".as_ref(), "echo $PROMPT_COMMAND".as_ref()])
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&out.stdout);
        assert!(out.contains("bashrc-went-on"), "{out}");
        assert_eq!(out.matches("_ferma_end").count(), 1, "hooked once: {out}");
    }

    #[test]
    fn other_shells_are_left_alone() {
        assert!(environment("bash", Path::new("/x"), None).is_empty());
        assert!(environment("fish", Path::new("/x"), None).is_empty());
    }
}
