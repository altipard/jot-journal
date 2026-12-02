//! Keeps the journal folder in step with a Git repository on any server
//! (GitHub, GitLab, Gitea, a bare repo over SSH…), by running the system's
//! `git`. Sign-in is git's own business: SSH keys, a credential helper, or
//! for GitHub and GitLab the `gh` and `glab` tools, which also list the
//! repositories to choose from.
//!
//! The state lives in the folder's own `.git` and nowhere else: a folder
//! connected from Jot carries `jot.sync = true` there, so a journal that
//! already was a git repository of its own is never synced unasked. Two
//! machines writing the same day are merged line by line (git's union
//! merge), and a day edited on one machine and deleted on the other is kept,
//! so text is never dropped.

use std::path::Path;
use std::process::{Command, Stdio};

/// Only days and notes in month folders are committed: never the save's temp
/// files or anything else that happens to sit in the folder.
const EXCLUDE: &str = "/*
!/[0-9][0-9][0-9][0-9]-[0-9][0-9]/
/[0-9][0-9][0-9][0-9]-[0-9][0-9]/*
!/[0-9][0-9][0-9][0-9]-[0-9][0-9]/J_*.md
!/[0-9][0-9][0-9][0-9]-[0-9][0-9]/N_*.md
";

#[derive(Clone, Debug, PartialEq)]
pub struct Repo {
    pub name: String,
    pub url: String,
    pub private: bool,
    /// `credential.helper` for an HTTPS clone, so the CLI's sign-in pushes.
    pub helper: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Service {
    GitHub,
    GitLab,
}

fn run(program: &str, dir: Option<&Path>, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new(program);
    cmd.args(args).stdin(Stdio::null()).env("GIT_TERMINAL_PROMPT", "0");
    // No terminal to ask for a passphrase: fail instead of hanging.
    if std::env::var_os("GIT_SSH_COMMAND").is_none() {
        cmd.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
    }
    if let Some(dir) = dir {
        cmd.current_dir(dir);
    }
    let out = cmd.output().map_err(|e| format!("{program}: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        let err = err.trim();
        Err(if err.is_empty() { format!("{program} {} failed", args.first().unwrap_or(&"")) } else { err.to_owned() })
    }
}

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    run("git", Some(dir), args)
}

fn has_commits(dir: &Path) -> bool {
    git(dir, &["rev-parse", "--verify", "--quiet", "HEAD"]).is_ok()
}

fn connected(dir: &Path) -> bool {
    dir.join(".git").exists() && git(dir, &["config", "--bool", "jot.sync"]).is_ok_and(|v| v == "true")
}

/// The remote the folder syncs with, if Jot connected it. Only the folder's
/// own `.git` counts, so a journal inside another repository is never
/// committed there.
pub fn origin(dir: &Path) -> Option<String> {
    if !connected(dir) {
        return None;
    }
    git(dir, &["remote", "get-url", "origin"]).ok().filter(|u| !u.is_empty())
}

/// Commits the files that changed, and finishes a merge left open.
fn commit(dir: &Path) -> Result<(), String> {
    git(dir, &["add", "-A", "."])?;
    let merging = dir.join(".git/MERGE_HEAD").exists();
    if !merging && git(dir, &["diff", "--cached", "--quiet"]).is_ok() {
        return Ok(());
    }
    let host = run("hostname", None, &[]).unwrap_or_default();
    let message = format!("Journal from {}", if host.is_empty() { "Jot" } else { &host });
    git(dir, &["commit", "--quiet", "--no-verify", "-m", &message]).map(|_| ())
}

/// Takes in the repository's side of the branch, if it has one.
fn merge(dir: &Path, branch: &str, unrelated: bool) -> Result<(), String> {
    git(dir, &["fetch", "--quiet", "origin", branch])?;
    let theirs = format!("origin/{branch}");
    if !has_commits(dir) {
        // Nothing written here yet: take the repository as it is.
        return git(dir, &["reset", "--quiet", "--hard", &theirs]).map(|_| ());
    }
    let mut args = vec!["merge", "--quiet", "--no-edit"];
    if unrelated {
        args.push("--allow-unrelated-histories");
    }
    args.push(&theirs);
    match git(dir, &args) {
        Ok(_) => Ok(()),
        Err(e) => settle(dir).map_err(|_| e),
    }
}

/// Resolves what the union merge can't: a file edited on one side and
/// deleted on the other keeps its text. Anything else aborts the merge, so
/// the folder is never left half merged.
fn settle(dir: &Path) -> Result<(), String> {
    let unmerged = git(dir, &["diff", "--name-only", "--diff-filter=U"]).unwrap_or_default();
    let resolved = !unmerged.is_empty()
        && unmerged.lines().all(|path| {
            (dir.join(path).exists() || git(dir, &["checkout", "--theirs", "--", path]).is_ok())
                && git(dir, &["add", "--", path]).is_ok()
        });
    if resolved {
        commit(dir)
    } else {
        let _ = git(dir, &["merge", "--abort"]);
        Err("merge failed".into())
    }
}

fn push(dir: &Path, branch: &str) -> Result<(), String> {
    if has_commits(dir) {
        git(dir, &["push", "--quiet", "-u", "origin", &format!("HEAD:{branch}")])?;
    }
    Ok(())
}

/// The folder's merge and ignore rules; rewritten when an older Jot left
/// different ones.
fn prepare(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir.join(".git/info")).map_err(|e| e.to_string())?;
    for (file, rules) in [("attributes", "*.md merge=union\n"), ("exclude", EXCLUDE)] {
        let path = dir.join(".git/info").join(file);
        let existing = std::fs::read_to_string(&path).unwrap_or_default();
        if !existing.contains(rules) {
            std::fs::write(&path, format!("{existing}{rules}")).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Connects the folder to a repository: checks it can be reached, then joins
/// the local entries with whatever the repository already holds and pushes.
pub fn connect(dir: &Path, url: &str, helper: Option<&str>) -> Result<(), String> {
    let url = url.trim();
    if url.is_empty() || url.starts_with('-') {
        return Err("No repository URL".into());
    }
    // A repository the user set up themselves keeps its remote.
    if dir.join(".git").exists()
        && !connected(dir)
        && let Ok(theirs) = git(dir, &["remote", "get-url", "origin"])
    {
        return Err(format!("{} already syncs with {theirs}", dir.display()));
    }
    // Also tells the remote's default branch; an empty repository has none.
    let head = run("git", Some(dir), &["ls-remote", "--symref", url, "HEAD"])?;
    let branch = head
        .lines()
        .find_map(|l| l.strip_prefix("ref: refs/heads/")?.split_whitespace().next())
        .unwrap_or("main")
        .to_owned();
    let remote_has_history = head.lines().any(|l| !l.starts_with("ref:") && l.ends_with("HEAD"));

    if !dir.join(".git").exists() {
        git(dir, &["init", "--quiet", "-b", &branch])?;
    } else if git(dir, &["branch", "-M", &branch]).is_err() {
        git(dir, &["symbolic-ref", "HEAD", &format!("refs/heads/{branch}")])?;
    }
    let _ = git(dir, &["remote", "remove", "origin"]);
    let _ = git(dir, &["config", "--unset", "jot.sync"]);
    git(dir, &["remote", "add", "origin", url])?;
    let joined = (|| {
        prepare(dir)?;
        if let Some(helper) = helper.filter(|_| url.starts_with("https://")) {
            git(dir, &["config", "credential.helper", helper])?;
        }
        if git(dir, &["config", "user.email"]).is_err() {
            git(dir, &["config", "user.name", "Jot"])?;
            git(dir, &["config", "user.email", "jot@localhost"])?;
        }
        commit(dir)?;
        if remote_has_history {
            merge(dir, &branch, true)?;
        }
        push(dir, &branch)?;
        git(dir, &["config", "jot.sync", "true"]).map(|_| ())
    })();
    // Half connected counts as not connected: no sync against it later.
    if joined.is_err() {
        let _ = git(dir, &["remote", "remove", "origin"]);
    }
    joined
}

/// Commits local changes, merges the repository's, and pushes.
pub fn sync(dir: &Path) -> Result<(), String> {
    prepare(dir)?;
    if dir.join(".git/MERGE_HEAD").exists() {
        settle(dir)?;
    }
    commit(dir)?;
    let branch = git(dir, &["symbolic-ref", "--short", "HEAD"])?;
    if !git(dir, &["ls-remote", "--heads", "origin", &branch])?.is_empty() {
        merge(dir, &branch, false)?;
    }
    push(dir, &branch)
}

/// Stops syncing; the history stays in the folder.
pub fn disconnect(dir: &Path) -> Result<(), String> {
    let _ = git(dir, &["config", "--unset", "jot.sync"]);
    git(dir, &["remote", "remove", "origin"]).map(|_| ())
}

/// Joins two edits of one text made from the same `base`, keeping the lines
/// of both. None when git can't run.
pub fn merge_text(ours: &str, base: &str, theirs: &str) -> Option<String> {
    let dir = std::env::temp_dir().join(format!("jot-merge-{}-{:?}", std::process::id(), std::thread::current().id()));
    std::fs::create_dir_all(&dir).ok()?;
    let files = [("ours", ours), ("base", base), ("theirs", theirs)];
    let written = files.iter().all(|(name, text)| std::fs::write(dir.join(name), text).is_ok());
    let merged = written.then(|| run("git", Some(&dir), &["merge-file", "-p", "--union", "ours", "base", "theirs"]).ok()).flatten();
    let _ = std::fs::remove_dir_all(&dir);
    // run() trims; keep the trailing newline the texts end with.
    merged.map(|m| if ours.ends_with('\n') || theirs.ends_with('\n') { format!("{m}\n") } else { m })
}

/// The signed-in user's repositories on GitHub or GitLab, private first, as
/// SSH or HTTPS clone URLs to match how the CLI is set up for git.
pub fn repos(service: Service) -> Result<Vec<Repo>, String> {
    let (cli, json, protocol) = match service {
        Service::GitHub => (
            "gh",
            run("gh", None, &["repo", "list", "--limit", "300", "--json", "nameWithOwner,sshUrl,url,visibility"]),
            run("gh", None, &["config", "get", "git_protocol", "-h", "github.com"]),
        ),
        Service::GitLab => (
            "glab",
            run("glab", None, &["repo", "list", "--member", "-P", "100", "-F", "json"]),
            run("glab", None, &["config", "get", "git_protocol"]),
        ),
    };
    let json = json.map_err(|e| {
        if e.starts_with(&format!("{cli}: ")) {
            format!("{cli} is not installed")
        } else {
            format!("{e}\n\n{cli} auth login")
        }
    })?;
    let ssh = protocol.is_ok_and(|p| p == "ssh");
    let helper = format!("!{cli} auth git-credential");
    let items: Vec<serde_json::Value> = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    let field = |v: &serde_json::Value, k: &str| v.get(k).and_then(|s| s.as_str()).unwrap_or("").to_owned();
    let mut repos: Vec<Repo> = items
        .iter()
        .map(|v| match service {
            Service::GitHub => Repo {
                name: field(v, "nameWithOwner"),
                url: if ssh { field(v, "sshUrl") } else { format!("{}.git", field(v, "url")) },
                private: field(v, "visibility") != "PUBLIC",
                helper: (!ssh).then(|| helper.clone()),
            },
            Service::GitLab => Repo {
                name: field(v, "path_with_namespace"),
                url: if ssh { field(v, "ssh_url_to_repo") } else { field(v, "http_url_to_repo") },
                private: field(v, "visibility") != "public",
                helper: (!ssh).then(|| helper.clone()),
            },
        })
        .filter(|r| !r.name.is_empty() && !r.url.is_empty() && r.url != ".git")
        .collect();
    repos.sort_by(|a, b| b.private.cmp(&a.private).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(repos)
}

#[cfg(test)]
mod tests {
    //! Two "machines" syncing through a bare repository in a temp folder.

    use super::*;
    use std::fs;

    fn bare(tmp: &Path) -> String {
        let remote = tmp.join("remote.git");
        run("git", None, &["init", "--quiet", "--bare", "-b", "main", remote.to_str().unwrap()]).unwrap();
        remote.to_str().unwrap().to_owned()
    }

    fn machine(tmp: &Path, name: &str) -> std::path::PathBuf {
        let dir = tmp.join(name);
        fs::create_dir_all(dir.join("2026-11")).unwrap();
        fs::create_dir_all(dir.join("2026-12")).unwrap();
        dir
    }

    #[test]
    fn two_machines_keep_each_others_text() {
        let tmp = tempfile::tempdir().unwrap();
        let url = bare(tmp.path());
        let (a, b) = (machine(tmp.path(), "a"), machine(tmp.path(), "b"));

        // A has written before connecting; the remote is still empty.
        fs::write(a.join("2026-12/J_2026-12-01.md"), "from a\n").unwrap();
        fs::write(a.join("2026-12/.J_2026-12-02.md.tmp"), "half saved").unwrap();
        fs::write(a.join("2026-12/N_2026-12-01_0930.md"), "a note\n").unwrap();
        fs::write(a.join("2026-12/todo.txt"), "not an entry").unwrap();
        fs::write(a.join("notes.txt"), "not an entry").unwrap();
        connect(&a, &url, None).unwrap();
        assert_eq!(origin(&a).as_deref(), Some(url.as_str()));

        // B has its own entries too: unrelated histories are joined.
        fs::write(b.join("2026-11/J_2026-11-30.md"), "from b\n").unwrap();
        fs::write(b.join("2026-12/J_2026-12-01.md"), "b wrote this day too\n").unwrap();
        connect(&b, &url, None).unwrap();
        let both = fs::read_to_string(b.join("2026-12/J_2026-12-01.md")).unwrap();
        assert!(both.contains("from a") && both.contains("b wrote this day too"), "{both}");
        assert_eq!(fs::read_to_string(b.join("2026-12/N_2026-12-01_0930.md")).unwrap(), "a note\n");
        for stray in ["2026-12/.J_2026-12-02.md.tmp", "2026-12/todo.txt", "notes.txt"] {
            assert!(!b.join(stray).exists(), "{stray}");
        }

        // Both write the same day before syncing: nothing is lost.
        fs::write(a.join("2026-12/J_2026-12-02.md"), "# Tuesday\nmorning on a\n").unwrap();
        fs::write(b.join("2026-12/J_2026-12-02.md"), "# Tuesday\nevening on b\n").unwrap();
        sync(&a).unwrap();
        sync(&b).unwrap();
        sync(&a).unwrap();
        for dir in [&a, &b] {
            let text = fs::read_to_string(dir.join("2026-12/J_2026-12-02.md")).unwrap();
            assert!(text.contains("morning on a") && text.contains("evening on b"), "{text}");
            assert!(!text.contains("<<<<<<<"), "{text}");
        }
        assert!(fs::read_to_string(a.join("2026-11/J_2026-11-30.md")).unwrap().contains("from b"));

        // A deleted day leaves the other machine too.
        fs::remove_file(b.join("2026-11/J_2026-11-30.md")).unwrap();
        sync(&b).unwrap();
        sync(&a).unwrap();
        assert!(!a.join("2026-11/J_2026-11-30.md").exists());

        // Edited here, deleted there: the text stays, and sync goes on.
        fs::write(a.join("2026-12/J_2026-12-01.md"), "from a, edited\n").unwrap();
        fs::remove_file(b.join("2026-12/J_2026-12-01.md")).unwrap();
        sync(&b).unwrap();
        sync(&a).unwrap();
        sync(&b).unwrap();
        assert!(fs::read_to_string(b.join("2026-12/J_2026-12-01.md")).unwrap().contains("edited"));
        fs::write(a.join("2026-12/J_2026-12-03.md"), "later\n").unwrap();
        sync(&a).unwrap();
        sync(&b).unwrap();
        assert!(b.join("2026-12/J_2026-12-03.md").exists());

        disconnect(&a).unwrap();
        assert_eq!(origin(&a), None);
    }

    #[test]
    fn leaves_a_repository_it_did_not_set_up_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let url = bare(tmp.path());
        let a = machine(tmp.path(), "a");
        git(&a, &["init", "--quiet"]).unwrap();
        git(&a, &["remote", "add", "origin", "git@backup:me/journal.git"]).unwrap();
        assert_eq!(origin(&a), None);
        assert!(connect(&a, &url, None).unwrap_err().contains("already syncs"));
        assert_eq!(git(&a, &["remote", "get-url", "origin"]).unwrap(), "git@backup:me/journal.git");
    }

    #[test]
    fn a_failed_push_leaves_the_folder_unconnected() {
        let tmp = tempfile::tempdir().unwrap();
        let url = bare(tmp.path());
        let a = machine(tmp.path(), "a");
        fs::write(a.join("2026-12/J_2026-12-01.md"), "x\n").unwrap();
        // The remote turns down every push.
        let hook = Path::new(&url).join("hooks/pre-receive");
        fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
        run("chmod", None, &["+x", hook.to_str().unwrap()]).unwrap();
        assert!(connect(&a, &url, None).is_err());
        assert_eq!(origin(&a), None);
        assert!(git(&a, &["remote", "get-url", "origin"]).is_err());
    }

    #[test]
    fn merges_two_edits_of_one_text() {
        let merged = merge_text("# Day\nmine\n", "# Day\n", "# Day\ntheirs\n").unwrap();
        assert!(merged.starts_with("# Day\n") && merged.contains("mine") && merged.contains("theirs"), "{merged}");
        assert_eq!(merge_text("same\n", "", "same\n").unwrap(), "same\n");
    }

    #[test]
    fn an_empty_new_machine_takes_the_repository() {
        let tmp = tempfile::tempdir().unwrap();
        let url = bare(tmp.path());
        let (a, b) = (machine(tmp.path(), "a"), machine(tmp.path(), "b"));
        fs::write(a.join("2026-12/J_2026-12-01.md"), "hello\n").unwrap();
        connect(&a, &url, None).unwrap();
        connect(&b, &url, None).unwrap();
        assert_eq!(fs::read_to_string(b.join("2026-12/J_2026-12-01.md")).unwrap(), "hello\n");
        // B was empty and connected first to an empty repo: still syncs.
        let c = machine(tmp.path(), "c");
        let url2 = tmp.path().join("other.git");
        run("git", None, &["init", "--quiet", "--bare", url2.to_str().unwrap()]).unwrap();
        connect(&c, url2.to_str().unwrap(), None).unwrap();
        sync(&c).unwrap();
        fs::write(c.join("2026-12/J_2026-12-01.md"), "c\n").unwrap();
        sync(&c).unwrap();
    }

    #[test]
    fn a_wrong_url_fails_without_touching_the_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let a = machine(tmp.path(), "a");
        assert!(connect(&a, tmp.path().join("nope.git").to_str().unwrap(), None).is_err());
        assert!(connect(&a, "--upload-pack=x", None).is_err());
        assert!(!a.join(".git").exists());
    }
}
