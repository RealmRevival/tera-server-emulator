// SPDX-License-Identifier: AGPL-3.0-only

//! The tests on the data of the client. CI has none of it, so they are ignored there; this runs
//! all of them before a release.
//!
//! `--datacenter` builds a new catalog from the client first, which also tests the extraction.
//! `--catalog` takes one that exists; without either it is `TERA_TEST_CATALOG` or
//! `data/game_data`. Logs and the new catalog go to `target/real-data`.

use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    process::{Child, Command},
    time::Instant,
};

/// The binaries with ignored tests, and those of them that measure and do not test.
const GROUPS: [(&str, &[&str], &[&str]); 3] = [
    ("datacenter", &["-p", "tera-datacenter", "--lib"], &[]),
    (
        "server",
        &["-p", "tera-server", "--lib"],
        &[
            "tick_bench",
            "a_report_among_hundreds",
            "the_cost_of_companions",
        ],
    ),
    (
        "scenarios",
        &["-p", "tera-server", "--test", "scenarios"],
        &[],
    ),
];

struct Running {
    name: &'static str,
    log: PathBuf,
    child: Child,
}

pub fn run(root: &Path, args: &[String]) -> io::Result<bool> {
    let root = std::path::absolute(root)?;
    let (mut datacenter, mut catalog) = (None, None);
    for option in args.chunks(2) {
        match option {
            [name, value] if name == "--datacenter" => datacenter = Some(value),
            [name, value] if name == "--catalog" => catalog = Some(value),
            _ => return Err(io::Error::other(format!("unknown option {option:?}"))),
        }
    }
    if datacenter.is_some() && catalog.is_some() {
        return Err(io::Error::other("--datacenter makes the catalog itself"));
    }
    let output = root.join("target/real-data");
    fs::create_dir_all(&output)?;
    let began = Instant::now();

    for (name, target, _) in GROUPS {
        let mut build = cargo(&root, "test");
        build.args(target).arg("--no-run");
        finish(name, &mut build)?;
    }
    let catalog = match datacenter {
        Some(file) => {
            let built = output.join("catalog");
            if built.exists() {
                fs::remove_dir_all(&built)?;
            }
            let mut build = cargo(&root, "run");
            build.args(["-p", "tera-datacenter", "--", "build-catalog", "--input"]);
            let file = std::path::absolute(file)?;
            finish(
                "the new catalog",
                build.arg(file).arg("--output").arg(&built),
            )?;
            built
        }
        None => match catalog.map(PathBuf::from) {
            Some(catalog) => std::path::absolute(catalog)?,
            None => std::env::var_os("TERA_TEST_CATALOG")
                .map_or_else(|| root.join("data/game_data"), PathBuf::from),
        },
    };
    let mut validate = cargo(&root, "run");
    validate.args(["-p", "tera-datacenter", "--", "validate", "--catalog"]);
    finish("the check of the catalog", validate.arg(&catalog))?;

    println!("Testing with {}", catalog.display());
    let mut running = Vec::new();
    for (name, target, skipped) in GROUPS {
        let log = output.join(format!("{name}.log"));
        let file = File::create(&log)?;
        let mut tests = cargo(&root, "test");
        tests.args(target).args(["--", "--ignored"]);
        for name in skipped {
            tests.args(["--skip", name]);
        }
        tests.env("TERA_TEST_CATALOG", &catalog);
        tests.stdout(file.try_clone()?).stderr(file);
        running.push(Running {
            name,
            log,
            child: tests.spawn()?,
        });
    }
    let mut passed = true;
    for mut group in running {
        let status = group.child.wait()?;
        let log = String::from_utf8_lossy(&fs::read(&group.log)?).into_owned();
        let result = outcome(&log);
        // A name that no longer fits runs nothing, and cargo is content with that.
        let good = status.success() && result.passed > 0;
        passed &= good;
        println!(
            "{} {}: {} passed, {} failed ({})",
            if good { "ok    " } else { "FAILED" },
            group.name,
            result.passed,
            result.failed.len(),
            group.log.display()
        );
        for test in result.failed {
            println!("         {test}");
        }
    }
    println!("{} s", began.elapsed().as_secs());
    Ok(passed)
}

fn cargo(root: &Path, command: &str) -> Command {
    let program = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut cargo = Command::new(program);
    cargo.current_dir(root);
    cargo.args([command, "--release", "--locked"]);
    cargo
}

fn finish(what: &str, command: &mut Command) -> io::Result<()> {
    if command.status()?.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("{what} failed")))
    }
}

#[derive(Debug, Default, PartialEq)]
struct Outcome<'a> {
    passed: usize,
    failed: Vec<&'a str>,
}

/// What the log of a test binary says about its tests.
fn outcome(log: &str) -> Outcome<'_> {
    let mut outcome = Outcome::default();
    for line in log.lines() {
        if let Some(test) = line
            .strip_prefix("test ")
            .and_then(|it| it.split_once(" ... "))
        {
            if test.1.ends_with("FAILED") {
                outcome.failed.push(test.0);
            }
        } else if let Some(counts) = line.strip_prefix("test result: ") {
            let words = counts.split([' ', '.']);
            let mut numbers = words.filter_map(|it| it.parse::<usize>().ok());
            outcome.passed += numbers.next().unwrap_or(0);
        }
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_log_names_the_tests_that_failed() {
        let log = "running 3 tests\ntest a::b ... ok\ntest a::c ... FAILED\n\
                   test result: FAILED. 2 passed; 1 failed; 0 ignored; finished in 1.50s\n";
        let expected = Outcome {
            passed: 2,
            failed: vec!["a::c"],
        };
        assert_eq!(outcome(log), expected);
        assert_eq!(outcome("error: could not compile"), Outcome::default());
    }
}
