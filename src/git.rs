use anyhow::{Context, Result, bail, ensure};
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub fn command(repo: &Path) -> Command {
    let mut c = Command::new("git");
    for (k, _) in std::env::vars_os() {
        if k.as_encoded_bytes().starts_with(b"GIT_") {
            c.env_remove(k);
        }
    }
    c.current_dir(repo)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .args([
            "--no-optional-locks",
            "--no-lazy-fetch",
            "--no-replace-objects",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.untrackedCache=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "gc.auto=0",
            "-c",
            "maintenance.auto=false",
            "-c",
            "color.ui=false",
        ]);
    c
}

pub fn output(c: &mut Command) -> Result<Vec<u8>> {
    let long = c
        .get_args()
        .any(|a| matches!(a.to_str(), Some("bundle" | "fetch" | "fsck" | "gc")));
    let out =
        crate::child::capture(c, if long { 900 } else { 60 }).context("Git command failed")?;
    ensure!(
        out.status.success(),
        "Git failed ({}) in {}",
        out.status,
        c.get_current_dir().unwrap_or(Path::new(".")).display()
    );
    Ok(out.stdout)
}

pub fn bytes(repo: &Path, args: &[&str]) -> Result<Vec<u8>> {
    output(command(repo).args(args)).with_context(|| format!("git {}", args[0]))
}
pub fn git(repo: &Path, args: &[&str]) -> Result<String> {
    let mut s = String::from_utf8(bytes(repo, args)?)?;
    if s.ends_with('\n') {
        s.pop();
    }
    Ok(s)
}
pub fn path(p: &Path) -> Result<&str> {
    let s = p.to_str().context("non-UTF-8 path")?;
    ensure!(
        !s.chars().any(char::is_control),
        "control characters in path"
    );
    Ok(s)
}
pub fn common(repo: &Path) -> Result<PathBuf> {
    Ok(PathBuf::from(git(
        repo,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?)
    .canonicalize()?)
}
pub fn resolve(repo: &Path, r: &str) -> Result<String> {
    let oid = git(
        repo,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{r}^{{commit}}"),
        ],
    )?;
    ensure!(oid_ok(&oid), "invalid object id");
    Ok(oid)
}
pub fn oid_ok(s: &str) -> bool {
    matches!(s.len(), 40 | 64)
        && s.bytes().all(|c| c.is_ascii_hexdigit())
        && !s.bytes().all(|c| c == b'0')
}

pub fn ancestor(repo: &Path, oid: &str, base: &str) -> Result<bool> {
    let r = crate::child::capture(
        command(repo).args(["merge-base", "--is-ancestor", oid, base]),
        60,
    )?;
    match r.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => bail!("ancestry unavailable"),
    }
}

pub fn admin_command(repo: &Path, dir: &Path) -> Command {
    let mut c = command(repo);
    c.arg("--git-dir").arg(dir).arg("--work-tree").arg(repo);
    c
}

pub fn unique_log(repo: &Path, admin: &Path, reference: &str, kept: &[&str]) -> Result<bool> {
    let mut log = admin_command(repo, admin);
    let history = String::from_utf8(output(log.args([
        "reflog",
        "show",
        "--format=%H",
        reference,
    ]))?)?;
    let mut tips = history
        .lines()
        .filter(|s| !kept.contains(s))
        .collect::<Vec<_>>();
    tips.sort_unstable();
    tips.dedup();
    for part in tips.chunks(512) {
        ensure!(part.iter().all(|s| oid_ok(s)), "invalid reflog");
        let unprotected = output(
            command(repo)
                .args(["rev-list", "--max-count=1"])
                .args(part)
                .arg("--not")
                .args(kept),
        )?;
        if !unprotected.is_empty() {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn active_paths() -> Result<Vec<PathBuf>> {
    let uid = unsafe { libc::getuid() };
    let o = crate::child::capture(
        Command::new("lsof").args([
            "-n",
            "-P",
            "-a",
            "-u",
            &uid.to_string(),
            "-d",
            "cwd",
            "-F0n",
        ]),
        15,
    )
    .context("install lsof to check active working directories")?;
    ensure!(
        o.status.success(),
        "cannot check active working directories"
    );
    let paths = parse_active(&o.stdout);
    let cwd = std::env::current_dir()?;
    ensure!(paths.contains(&cwd), "incomplete working directory list");
    Ok(paths)
}
pub(crate) fn parse_active(data: &[u8]) -> Vec<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    data.split(|b| *b == 0)
        .filter_map(|s| s.strip_prefix(b"\n").unwrap_or(s).strip_prefix(b"n/"))
        .map(|s| Path::new("/").join(OsStr::from_bytes(s)))
        .collect()
}

// Fast path for fresh file-backed logs. Inspect only the object columns. If
// anything else appears, let Git walk reachability, including on revalidation.
pub fn trivial_log(dir: &Path, reference: &str, kept: &[&str]) -> Result<bool> {
    use std::io::Read;
    let path = dir.join("logs").join(reference);
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    let mut data = Vec::new();
    (&mut file).take(8193).read_to_end(&mut data)?;
    if data.len() > 8192 || data.last() != Some(&b'\n') {
        return Ok(false);
    }
    for line in data.split_inclusive(|c| *c == b'\n') {
        let mut fields = line.splitn(3, |b| *b == b' ');
        for _ in 0..2 {
            let Some(oid) = fields.next() else {
                return Ok(false);
            };
            if !(kept.iter().any(|k| k.as_bytes() == oid)
                || oid.len() == kept[0].len() && oid.iter().all(|b| *b == b'0'))
            {
                return Ok(false);
            }
        }
        if fields.next().is_none() {
            return Ok(false);
        }
    }
    Ok(true)
}
pub fn incomplete(e: &anyhow::Error) -> bool {
    e.is::<std::io::Error>()
        || e.is::<std::string::FromUtf8Error>()
        || e.chain().any(|cause| {
            cause.to_string().starts_with("Git failed")
                || cause.to_string() == "Git command failed"
                || cause.to_string() == "ancestry unavailable"
        })
}
