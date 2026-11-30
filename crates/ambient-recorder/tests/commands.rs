use ambient_recorder::recording::{Commands, Completed};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    time::{Duration, Instant},
};

fn finish(mut commands: Commands) -> Vec<Completed> {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !commands.finished() {
        assert!(Instant::now() < deadline, "queued commands did not finish");
        std::thread::sleep(Duration::from_millis(5));
    }
    commands.completed()
}
fn command(args: &[&str]) -> Commands {
    Commands::new(args.iter().map(|arg| (*arg).to_owned()).collect()).unwrap()
}

#[test]
fn queued_files_run_in_order_with_literal_arguments_and_private_logs() {
    assert!(Commands::new(Vec::new()).is_none());
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("a {stem} b");
    fs::create_dir(&root).unwrap();
    let commands = command(&[
        "sh",
        "-c",
        "printf '%s\\n' \"$@\"; echo problem >&2; test \"${1%1.opus}\" != \"$1\"",
        "name",
        "{file}",
        "<{stem}.md>{file}{other}{",
        "a  b; $HOME",
    ]);
    let files = [root.join("x-mic-1.opus"), root.join("x-playback.opus")];
    for file in &files {
        commands.enqueue(file.clone());
    }
    let results = finish(commands);
    assert_eq!(
        results.iter().map(|r| r.path.clone()).collect::<Vec<_>>(),
        files
    );
    assert!(results[0].error.is_none());
    assert_eq!(
        results[1].error.as_ref().unwrap().to_string(),
        format!(
            "run recording command (see {}): exit status 1",
            root.join("x-playback.command.log").display()
        )
    );
    let stem = root.join("x-mic-1");
    let log = root.join("x-mic-1.command.log");
    assert_eq!(
        fs::read_to_string(&log).unwrap(),
        format!(
            "{file}\n<{stem}.md>{file}{{other}}{{\na  b; $HOME\nproblem\n",
            file = files[0].display(),
            stem = stem.display()
        )
    );
    assert_eq!(
        fs::metadata(&log).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn missing_programs_and_unwritable_logs_are_reported_per_file() {
    let dir = tempfile::tempdir().unwrap();
    let commands = command(&["/missing/program"]);
    commands.enqueue(dir.path().join("a.opus"));
    commands.enqueue(dir.path().join("missing/b.opus"));
    commands.enqueue(dir.path().join("plain"));
    let errors: Vec<_> = finish(commands)
        .into_iter()
        .map(|result| result.error.unwrap().to_string())
        .collect();
    assert!(errors[0].contains("a.command.log): start /missing/program: "));
    assert!(errors[1].starts_with("open command log "));
    assert!(errors[2].contains("plain.command.log"));
}

#[test]
fn time_limit_ends_the_whole_process_group() {
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("descendant");
    let script = "sleep 60 & echo $! > \"$1\"; wait";
    let args = ["sh", "-c", script, "name", pid_file.to_str().unwrap()];
    let commands =
        Commands::with_timeout(args.map(str::to_owned).into(), Duration::from_millis(300)).unwrap();
    let started = Instant::now();
    commands.enqueue(dir.path().join("a.opus"));
    let error = finish(commands).remove(0).error.unwrap().to_string();
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(
        error.ends_with("signal: killed; the command exceeded its time limit"),
        "{error}"
    );
    let pid: i32 = fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    // SAFETY: signal zero only checks whether the process exists.
    while unsafe { libc::kill(pid, 0) } == 0 {
        let state = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        if state.contains(") Z ") {
            break;
        }
        assert!(Instant::now() < deadline, "descendant survived");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn dropping_the_queue_waits_for_accepted_work() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("done");
    let commands = command(&[
        "sh",
        "-c",
        "sleep 0.1; : > \"$1\"",
        "name",
        marker.to_str().unwrap(),
    ]);
    commands.enqueue(dir.path().join("a.opus"));
    drop(commands);
    assert!(Path::new(&marker).exists());
}
