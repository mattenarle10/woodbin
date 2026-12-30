use criterion::{Criterion, criterion_group, criterion_main};
use std::{
    hint::black_box,
    process::{Command, Stdio},
};

fn cli(c: &mut Criterion) {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().canonicalize().unwrap();
    let git = |args: &[&str]| {
        assert!(
            Command::new("git")
                .current_dir(&repo)
                .args([
                    "-c",
                    "user.name=Bench",
                    "-c",
                    "user.email=bench@example.invalid",
                    "-c",
                    "core.hooksPath=/dev/null",
                    "-c",
                    "commit.gpgsign=false"
                ])
                .args(args)
                .output()
                .unwrap()
                .status
                .success()
        );
    };
    git(&["init", "-b", "main"]);
    git(&["commit", "--allow-empty", "-m", "base"]);
    for n in 1..10 {
        git(&["worktree", "add", "--detach", &format!("w{n}")]);
    }
    c.bench_function("inventory/10", |b| {
        b.iter(|| {
            let status = Command::new(env!("CARGO_BIN_EXE_wb"))
                .current_dir(&repo)
                .args(["scan", "--quick", "--json"])
                .stdout(Stdio::null())
                .status()
                .unwrap();
            assert!(black_box(status).success());
        })
    });
}
criterion_group! {name=benches;config=Criterion::default().sample_size(30).measurement_time(std::time::Duration::from_secs(10));targets=cli}
criterion_main!(benches);
