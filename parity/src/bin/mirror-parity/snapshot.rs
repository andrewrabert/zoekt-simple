//! What a mirror run left in its destination directory: every path, and for
//! each repository its config file and refs.

use std::io;
use std::path::Path;
use std::process::Command;

pub fn take(dest: &Path) -> io::Result<String> {
    let mut out = String::new();
    visit(dest, dest, &mut out)?;
    Ok(out)
}

fn visit(root: &Path, dir: &Path, out: &mut String) -> io::Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let path = entry.path();
        let relative = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .display()
            .to_string();
        if !entry.file_type()?.is_dir() {
            out.push_str(&format!("file {relative}\n"));
            continue;
        }
        let config = path.join("config");
        if relative.ends_with(".git") && config.is_file() {
            out.push_str(&format!("repo {relative}\n"));
            out.push_str(&String::from_utf8_lossy(&std::fs::read(&config)?));
            out.push_str(&refs(&path)?);
            continue;
        }
        out.push_str(&format!("dir {relative}\n"));
        visit(root, &path, out)?;
    }
    Ok(())
}

fn refs(repo: &Path) -> io::Result<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["for-each-ref", "--format=ref %(refname) %(objectname)"])
        .output()?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}
