//! scripts/install.sh, run for real in a throwaway home: from the source, on a tiny stand-in
//! project that Cargo builds in a moment, and from the release tarball.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Sandbox(PathBuf);

impl Sandbox {
    fn new(name: &str) -> Self {
        // The space is on purpose: a clone can be in any folder.
        // The process id, because clones that share a target folder can run these at once.
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("install {name} {}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// A clone with a program that prints `says`. Its own `target-dir` always wins over the one
    /// in the settings of whoever runs the tests, so their builds are never touched.
    fn clone(&self, says: &str, target_dir: &str) {
        self.write("clone/scripts/install.sh", include_str!("../scripts/install.sh"));
        self.write("clone/Cargo.toml", "[package]\nname = \"hushnote\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n");
        self.write("clone/Cargo.lock", "version = 4\n\n[[package]]\nname = \"hushnote\"\nversion = \"0.0.0\"\n");
        self.write("clone/.cargo/config.toml", &format!("[build]\ntarget-dir = \"{target_dir}\"\n"));
        self.source(&format!("fn main() {{ println!(\"{says}\") }}"));
    }

    fn source(&self, code: &str) {
        self.write("clone/src/main.rs", code);
    }

    fn install(&self, script: &str, cargo_dir: &Path, target_env: Option<&str>) -> Output {
        let mut command = Command::new("bash");
        command
            .arg(self.0.join(script))
            .current_dir(&self.0)
            .env_clear()
            .env("PATH", format!("{}:/usr/local/bin:/usr/bin:/bin", cargo_dir.display()))
            .env("HOME", self.0.join("home"))
            .env("CARGO_HOME", self.0.join("cargo home"));
        if let Some(dir) = target_env {
            command.env("CARGO_TARGET_DIR", self.0.join(dir));
        }
        command.output().unwrap()
    }

    fn install_clone(&self, target_env: Option<&str>) -> Output {
        let cargo_dir = Path::new(env!("CARGO")).parent().unwrap();
        self.install("clone/scripts/install.sh", cargo_dir, target_env)
    }

    /// What the installed program prints.
    fn installed(&self) -> String {
        let output = Command::new(self.0.join("home/.local/bin/hushnote")).output().unwrap();
        String::from_utf8(output.stdout).unwrap().trim().to_string()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn ok(output: Output) {
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
}

#[test]
fn from_source_installs_what_is_in_the_folder_even_with_an_older_build_there() {
    let sandbox = Sandbox::new("update");
    sandbox.clone("old", "target");
    ok(sandbox.install_clone(None));
    assert!(sandbox.0.join("clone/target/release/hushnote").exists());
    assert_eq!(sandbox.installed(), "old");

    sandbox.source("fn main() { println!(\"new\") }");
    ok(sandbox.install_clone(None));
    assert_eq!(sandbox.installed(), "new");
}

#[test]
fn from_source_finds_the_build_in_another_target_folder() {
    let sandbox = Sandbox::new("target-dir");
    sandbox.clone("by config", "../built \\\"here\\\"");
    ok(sandbox.install_clone(None));
    assert_eq!(sandbox.installed(), "by config");

    sandbox.source("fn main() { println!(\"by variable\") }");
    ok(sandbox.install_clone(Some("built there")));
    assert_eq!(sandbox.installed(), "by variable");
    assert!(!sandbox.0.join("clone/target").exists());
}

/// Cargo tells two clones apart only by the dates of their files: the build of one passes for the
/// other's when they share a target folder and its files are older.
#[test]
fn from_source_does_not_install_the_build_of_another_clone() {
    let sandbox = Sandbox::new("two clones");
    sandbox.clone("mine", "../shared");
    fs::rename(sandbox.0.join("clone"), sandbox.0.join("mine")).unwrap();
    sandbox.clone("other", "../shared");
    ok(sandbox.install_clone(None));
    assert_eq!(sandbox.installed(), "other");

    let cargo_dir = Path::new(env!("CARGO")).parent().unwrap();
    ok(sandbox.install("mine/scripts/install.sh", cargo_dir, None));
    assert_eq!(sandbox.installed(), "mine");
    ok(sandbox.install_clone(None));
    assert_eq!(sandbox.installed(), "other");
}

#[test]
fn a_failed_build_installs_nothing() {
    let sandbox = Sandbox::new("broken");
    sandbox.clone("old", "target");
    sandbox.source("not rust");
    assert!(!sandbox.install_clone(None).status.success());
    assert!(!sandbox.0.join("home/.local").exists());

    sandbox.source("fn main() { println!(\"old\") }");
    ok(sandbox.install_clone(None));
    sandbox.source("not rust");
    assert!(!sandbox.install_clone(None).status.success());
    assert_eq!(sandbox.installed(), "old");
}

#[test]
fn the_release_tarball_installs_without_cargo() {
    use std::os::unix::fs::PermissionsExt;
    let sandbox = Sandbox::new("tarball");
    sandbox.write("package/install.sh", include_str!("../scripts/install.sh"));
    sandbox.write("package/hushnote", "#!/bin/sh\necho released\n");
    sandbox.write("package/hushnote.png", "logo");
    // Stands in front of any real Cargo and tells if it was called.
    sandbox.write("no cargo/cargo", "#!/bin/sh\ntouch \"$0-was-called\"\nexit 1\n");
    for file in ["package/hushnote", "no cargo/cargo"] {
        fs::set_permissions(sandbox.0.join(file), fs::Permissions::from_mode(0o755)).unwrap();
    }
    ok(sandbox.install("package/install.sh", &sandbox.0.join("no cargo"), None));
    assert_eq!(sandbox.installed(), "released");
    assert!(!sandbox.0.join("no cargo/cargo-was-called").exists());
    let icon = "home/.local/share/icons/hicolor/256x256/apps/hushnote.png";
    assert_eq!(fs::read_to_string(sandbox.0.join(icon)).unwrap(), "logo");
}
