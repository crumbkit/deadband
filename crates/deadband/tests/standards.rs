//! The checks that deadband's standards.toml adopts the rules of crumbkit's
//! standard for each crumbkit crate deadband uses, that
//! scripts/compliance-results.sh gives each rule that the `lane` job checks
//! that job's result, and that it gives each case of the suite `gates` the
//! result of the case's own job, which runs in every run that reports. It
//! also holds the check of BASE-21, that no production `.rs` file is longer
//! than 1,000 lines.

// clippy allows `expect` and `panic` only in code under `cfg(test)`, and an
// integration test's helper functions are not under it without this attribute.
#![cfg(test)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The rules of crumbkit's standard that the `lane` job's clippy, tests and
/// skill check judge, in the order the script prints them. KIT-1 and KIT-3
/// are judged by a review in standards.toml instead.
const LANE_RULES: [&str; 13] = [
    "KIT-2",
    "KIT-4",
    "KIT-5",
    "KIT-6",
    "KIT-7",
    "KIT-8",
    "KIT-9",
    "KIT-USE-1",
    "KIT-USE-2",
    "KIT-DUR-1",
    "KIT-DUR-2",
    "KIT-PROC-1",
    "KIT-SKILL-1",
];

/// The rules of the Rust standards that the `lane` job's clippy and tests
/// judge, in the order the script prints them, after [`LANE_RULES`].
/// rust-standards.toml binds each of them, and BASE-58, whose pin trew
/// judges.
const RUST_LANE_RULES: [&str; 4] = ["BASE-5", "BASE-21", "BASE-50", "DUR-4"];

/// The id of each rule that the script gives the `lane` job's result, in the
/// order it prints them.
fn lane_ids() -> Vec<String> {
    let kit = LANE_RULES.iter().map(|rule| format!("crumbkit/{rule}"));
    let rust = RUST_LANE_RULES
        .iter()
        .map(|rule| format!("rust-standards/{rule}"));
    kit.chain(rust).collect()
}

/// The cases of the suite `gates`, in the order the script prints them. Each
/// is the job of ci.yml with that name, and the ruleset of main requires both.
const GATES: [&str; 2] = ["lane", "macos"];

/// Each profile of crumbkit 0.7.1 with the prefix of its rule ids. The
/// `crumbkit` profile's ids are `KIT-<number>`.
const PROFILES: [(&str, &str); 5] = [
    ("crumbkit-durable", "KIT-DUR-"),
    ("crumbkit-process", "KIT-PROC-"),
    ("crumbkit-skills", "KIT-SKILL-"),
    ("crumbkit-usage", "KIT-USE-"),
    ("crumbkit", "KIT-"),
];

/// The repository's root.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Returns the table that the file `name` at the repository root holds.
#[expect(
    clippy::disallowed_methods,
    reason = "BASE-5: the test reads a file of the repository or of its temporary home"
)]
fn table(name: &str) -> toml::Table {
    let text = std::fs::read_to_string(root().join(name))
        .unwrap_or_else(|error| panic!("{name} is at the repository root: {error}"));
    text.parse()
        .unwrap_or_else(|error| panic!("{name} is valid TOML: {error}"))
}

/// Returns the strings of the array that `table` holds under `key`.
fn strings(table: &toml::Table, key: &str) -> BTreeSet<String> {
    table
        .get(key)
        .and_then(toml::Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(|value| value.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// Returns the tables of the array of tables `key` in `table`.
fn tables<'a>(table: &'a toml::Table, key: &str) -> Vec<&'a toml::Table> {
    table
        .get(key)
        .and_then(toml::Value::as_array)
        .map(|values| values.iter().filter_map(toml::Value::as_table).collect())
        .unwrap_or_default()
}

/// Returns the string that `table` holds under `key`.
fn string<'a>(table: &'a toml::Table, key: &str) -> &'a str {
    table
        .get(key)
        .and_then(toml::Value::as_str)
        .unwrap_or_else(|| panic!("the table gives no string `{key}`: {table:?}"))
}

/// Returns the profile whose rules `rule` belongs to.
fn profile_of(rule: &str) -> &'static str {
    PROFILES
        .iter()
        .find(|(_, prefix)| {
            rule.strip_prefix(prefix)
                .is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit()))
        })
        .map(|(profile, _)| *profile)
        .unwrap_or_else(|| panic!("{rule} belongs to no profile of crumbkit 0.7.1"))
}

/// Returns the ids of the rules that the index standards/crumbkit.toml
/// lists for the profiles that crumbkit-standards.toml adopts.
fn adopted_rules() -> BTreeSet<String> {
    let profiles = strings(&table("crumbkit-standards.toml"), "profiles");
    let index = table("standards/crumbkit.toml");
    let rules = index
        .get("rules")
        .and_then(toml::Value::as_table)
        .expect("the index lists its rules under [rules]");
    rules
        .keys()
        .filter(|rule| profiles.contains(profile_of(rule)))
        .cloned()
        .collect()
}

/// Returns the full names of the rules that a `[[review]]` of
/// standards.toml judges.
fn reviewed_rules() -> BTreeSet<String> {
    tables(&table("standards.toml"), "review")
        .into_iter()
        .map(|review| string(review, "rule").to_owned())
        .collect()
}

#[test]
fn standards_toml_adopts_crumbkits_standard_with_its_committed_index() {
    let standards = table("standards.toml");
    let adopted: Vec<(&str, &str)> = tables(&standards, "adopt")
        .into_iter()
        .map(|adopt| (string(adopt, "file"), string(adopt, "index")))
        .collect();
    assert!(
        adopted.contains(&("crumbkit-standards.toml", "standards/crumbkit.toml")),
        "standards.toml adopts no crumbkit-standards.toml: {adopted:?}"
    );
    assert!(
        adopted.contains(&("repo-standards.toml", "standards/repo-standards.toml")),
        "standards.toml adopts no repo-standards.toml: {adopted:?}"
    );
    let map = table("crumbkit-standards.toml");
    assert_eq!(string(&map, "schema"), "crumbkit/adoption/v1");
    let index = table("standards/crumbkit.toml");
    let version = map
        .get("standards")
        .and_then(toml::Value::as_table)
        .expect("the map names its standards");
    assert_eq!(
        string(version, "commit"),
        string(&index, "commit"),
        "the map and the index name the same crumbkit commit"
    );
}

#[test]
fn crumbkit_standards_toml_binds_each_rule_of_each_adopted_profile_once() {
    let map = table("crumbkit-standards.toml");
    let bound: Vec<String> = tables(&map, "binding")
        .into_iter()
        .map(|binding| string(binding, "rule").to_owned())
        .collect();
    let unique: BTreeSet<String> = bound.iter().cloned().collect();
    assert_eq!(
        bound.len(),
        unique.len(),
        "a rule is bound twice: {bound:?}"
    );
    assert_eq!(unique, adopted_rules());
}

/// Returns the target triple of the host, as `cargo -vV` names it.
fn host() -> String {
    #[expect(
        clippy::disallowed_methods,
        reason = "the test asks cargo for the host's target triple"
    )]
    let mut command = Command::new(env!("CARGO"));
    command.arg("-vV");
    #[expect(
        clippy::disallowed_methods,
        reason = "the test asks cargo for the host's target triple"
    )]
    let output = command.output().expect("cargo starts");
    assert!(output.status.success(), "`cargo -vV` fails: {output:?}");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .expect("`cargo -vV` names the host")
        .to_owned()
}

/// Returns the packages that `cargo metadata --offline` with `args` lists.
fn packages(args: &[&str]) -> Vec<serde_json::Value> {
    #[expect(
        clippy::disallowed_methods,
        reason = "the test asks cargo for the workspace's packages and their dependencies"
    )]
    let mut command = Command::new(env!("CARGO"));
    command
        .args(["metadata", "--format-version", "1", "--offline"])
        .args(args)
        .current_dir(root());
    #[expect(
        clippy::disallowed_methods,
        reason = "the test asks cargo for the workspace's packages and their dependencies"
    )]
    let output = command.output().expect("cargo starts");
    assert!(
        output.status.success(),
        "`cargo metadata --format-version 1 --offline {}` fails. When the cargo home lacks a \
         package that the command lists, `cargo fetch` downloads it: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("cargo metadata prints JSON");
    metadata["packages"]
        .as_array()
        .expect("a packages array")
        .clone()
}

/// Returns the dependency entries of every package of the workspace, as
/// `cargo metadata --no-deps` lists them.
fn direct_dependencies() -> Vec<serde_json::Value> {
    packages(&["--no-deps"])
        .iter()
        .flat_map(|package| package["dependencies"].as_array().into_iter().flatten())
        .cloned()
        .collect()
}

/// Returns each crumbkit crate with a profile that a package of the
/// workspace names as a normal or build dependency: the crates whose
/// profiles KIT-7 asks deadband to adopt. A dev-dependency such as
/// crumbkit-test, and a crate with no profile, need none.
fn profiled_dependencies() -> BTreeSet<String> {
    direct_dependencies()
        .iter()
        .filter(|dependency| dependency["kind"].is_null() || dependency["kind"] == "build")
        .filter_map(|dependency| dependency["name"].as_str())
        .filter(|name| PROFILES.iter().any(|(profile, _)| profile == name))
        .map(str::to_owned)
        .collect()
}

/// Returns the version that Cargo.lock locks for the package `name`.
fn locked_version(name: &str) -> String {
    let lock = table("Cargo.lock");
    let versions: Vec<&str> = tables(&lock, "package")
        .into_iter()
        .filter(|package| string(package, "name") == name)
        .map(|package| string(package, "version"))
        .collect();
    match versions.as_slice() {
        [version] => (*version).to_owned(),
        other => panic!("Cargo.lock locks {name} {} times: {other:?}", other.len()),
    }
}

#[test]
fn cargo_lock_holds_the_crumbkit_version_that_crumbkit_standards_toml_names_for_each_crate_deadband_names()
 {
    let map = table("crumbkit-standards.toml");
    let standards = map
        .get("standards")
        .and_then(toml::Value::as_table)
        .expect("the map names its standards");
    let version = string(standards, "version");
    let named: BTreeSet<String> = direct_dependencies()
        .iter()
        .filter_map(|dependency| dependency["name"].as_str())
        .filter(|name| *name == "crumbkit" || name.starts_with("crumbkit-"))
        .map(str::to_owned)
        .collect();
    assert!(named.contains("crumbkit"), "{named:?}");
    for name in &named {
        assert_eq!(
            locked_version(name),
            version,
            "Cargo.lock locks {name} at another version than crumbkit-standards.toml's \
             standards.version; a crumbkit update moves the map, its commit and the index too"
        );
    }
}

/// Checks that `vcs_info`, the text of the `.cargo_vcs_info.json` at `file`
/// that Cargo packages into a crate, names `commit` as the commit the crate
/// was packaged from. The error says why it does not.
fn packaged_from(file: &Path, vcs_info: &str, commit: &str) -> Result<(), String> {
    let file = file.display();
    let json: serde_json::Value = serde_json::from_str(vcs_info)
        .map_err(|error| format!("{file} is not JSON, so it names no git.sha1: {error}"))?;
    let sha1 = json["git"]["sha1"]
        .as_str()
        .ok_or_else(|| format!("{file} names no git.sha1: {json}"))?;
    if sha1 == commit {
        Ok(())
    } else {
        Err(format!(
            "{file} says crumbkit was packaged from commit {sha1}, and \
             crumbkit-standards.toml's standards.commit is {commit}; a crumbkit update moves \
             standards.commit and the index standards/crumbkit.toml to the new release's commit"
        ))
    }
}

/// Returns the path of the `.cargo_vcs_info.json` that Cargo unpacked with
/// the crumbkit `version` that Cargo.lock locks.
fn locked_crumbkit_vcs_info(version: &str) -> PathBuf {
    // A build fetches only the host's packages, so the listing keeps to the
    // host's platform. crumbkit is a dependency on every platform.
    let manifests: Vec<String> = packages(&["--filter-platform", &host()])
        .iter()
        .filter(|package| package["name"] == "crumbkit" && package["version"] == version)
        .filter_map(|package| package["manifest_path"].as_str().map(str::to_owned))
        .collect();
    match manifests.as_slice() {
        [manifest] => Path::new(manifest).with_file_name(".cargo_vcs_info.json"),
        other => panic!(
            "cargo metadata lists crumbkit {version} {} times",
            other.len()
        ),
    }
}

#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "BASE-5: the test reads a file of the repository or of its temporary home"
)]
fn crumbkit_standards_toml_names_the_commit_that_the_locked_crumbkit_was_packaged_from() {
    let map = table("crumbkit-standards.toml");
    let standards = map
        .get("standards")
        .and_then(toml::Value::as_table)
        .expect("the map names its standards");
    let file = locked_crumbkit_vcs_info(string(standards, "version"));
    let vcs_info = std::fs::read_to_string(&file).unwrap_or_else(|error| {
        panic!(
            "{} holds crumbkit's packaged commit; `cargo fetch` unpacks it: {error}",
            file.display()
        )
    });
    if let Err(why) = packaged_from(&file, &vcs_info, string(standards, "commit")) {
        panic!("{why}");
    }
}

/// The commit that crumbkit 0.6.5 was packaged from.
const CRUMBKIT_0_6_5: &str = "345875840f1149c9655afd554b6c69e1a499e551";

/// Returns a `.cargo_vcs_info.json` that names `sha1` as its git commit.
fn vcs_info(sha1: &str) -> String {
    format!(r#"{{"git": {{"sha1": "{sha1}"}}, "path_in_vcs": "crates/crumbkit"}}"#)
}

#[test]
fn a_packaged_commit_other_than_the_maps_commit_is_refused_naming_both_commits() {
    let other = "0000000000000000000000000000000000000000";
    let why = packaged_from(
        Path::new("crumbkit-0.6.6/.cargo_vcs_info.json"),
        &vcs_info(other),
        CRUMBKIT_0_6_5,
    )
    .expect_err("another commit is refused");
    assert!(why.contains(other), "{why}");
    assert!(why.contains(CRUMBKIT_0_6_5), "{why}");
    assert!(
        why.contains("a crumbkit update moves standards.commit and the index"),
        "{why}"
    );
}

#[test]
fn the_packaged_commit_equal_to_the_maps_commit_is_admitted() {
    assert_eq!(
        packaged_from(
            Path::new("crumbkit-0.6.5/.cargo_vcs_info.json"),
            &vcs_info(CRUMBKIT_0_6_5),
            CRUMBKIT_0_6_5,
        ),
        Ok(())
    );
}

#[test]
fn a_vcs_info_file_without_a_git_sha1_is_refused_naming_the_file() {
    let file = "crumbkit-0.6.5/.cargo_vcs_info.json";
    for text in [r#"{"path_in_vcs": "crates/crumbkit"}"#, "not JSON"] {
        let why = packaged_from(Path::new(file), text, CRUMBKIT_0_6_5)
            .expect_err("a file without git.sha1 is refused");
        assert!(why.contains(file), "{text}: {why}");
        assert!(why.contains("git.sha1"), "{text}: {why}");
    }
}

#[test]
fn crumbkit_standards_toml_adopts_the_profile_of_each_crumbkit_crate_deadband_uses() {
    assert_eq!(
        strings(&table("crumbkit-standards.toml"), "profiles"),
        profiled_dependencies(),
        "KIT-7: crumbkit-standards.toml's `profiles` names each crumbkit crate with a \
         profile that crates/*/Cargo.toml names as a normal or build dependency"
    );
}

/// Returns the owners or paths, under `key`, of each table of the array
/// `array` in crumbkit-standards.toml whose rule is `rule`.
fn paths_of(array: &str, rule: &str, key: &str) -> Vec<BTreeSet<String>> {
    tables(&table("crumbkit-standards.toml"), array)
        .into_iter()
        .filter(|entry| string(entry, "rule") == rule)
        .map(|entry| strings(entry, key))
        .collect()
}

#[test]
fn kit_proc_1_binds_on_stuck_and_launchctl_and_excepts_the_other_starts() {
    let job = |files: &[&str]| -> BTreeSet<String> {
        files
            .iter()
            .map(|file| format!("crates/deadband/src/{file}"))
            .collect()
    };
    assert!(
        strings(&table("crumbkit-standards.toml"), "profiles").contains("crumbkit-process"),
        "crumbkit-standards.toml adopts the crumbkit-process profile"
    );
    assert_eq!(
        paths_of("binding", "KIT-PROC-1", "owners"),
        vec![job(&["job/on_stuck.rs", "job/launchd.rs"])]
    );
    assert_eq!(
        paths_of("exception", "KIT-PROC-1", "paths"),
        vec![job(&[
            "job.rs",
            "job/forward.rs",
            "job/reclaimer.rs",
            "job/busiest.rs",
            "job/wait.rs",
        ])]
    );
}

#[test]
fn each_crumbkit_rule_takes_the_lane_jobs_result_or_a_review_and_never_both() {
    let lane: BTreeSet<String> = LANE_RULES
        .iter()
        .map(|rule| format!("crumbkit/{rule}"))
        .collect();
    let reviewed: BTreeSet<String> = reviewed_rules()
        .into_iter()
        .filter(|rule| rule.starts_with("crumbkit/"))
        .collect();
    assert!(
        lane.is_disjoint(&reviewed),
        "a lane-checked rule takes the lane's result, not a review: {:?}",
        lane.intersection(&reviewed).collect::<Vec<_>>()
    );
    let judged: BTreeSet<String> = lane.union(&reviewed).cloned().collect();
    let adopted: BTreeSet<String> = adopted_rules()
        .into_iter()
        .map(|rule| format!("crumbkit/{rule}"))
        .collect();
    assert_eq!(judged, adopted);
}

/// Returns the lines of the job `name` in .github/workflows/ci.yml, from its
/// key to the next line that is indented as little as the key.
#[expect(
    clippy::disallowed_methods,
    reason = "BASE-5: the test reads a file of the repository or of its temporary home"
)]
fn ci_job(name: &str) -> String {
    let ci = std::fs::read_to_string(root().join(".github/workflows/ci.yml"))
        .expect("ci.yml is in the repository");
    let key = format!("  {name}:");
    let lines: Vec<&str> = ci
        .lines()
        .skip_while(|line| *line != key)
        .skip(1)
        .take_while(|line| line.is_empty() || line.starts_with("   "))
        .collect();
    assert!(!lines.is_empty(), "ci.yml has a `{name}` job");
    lines.join("\n")
}

#[test]
fn the_standards_job_gates_each_pull_request_and_compliance_calls_the_same_trew_v0_5_0() {
    let call = "uses: crumbkit/trew/.github/workflows/compliance.yml@725528da81a527b19b0bca7a61ceaf28d1b570da";
    let standards = ci_job("standards");
    assert!(
        standards.contains("    if: github.event_name == 'pull_request'"),
        "the `standards` job runs on pull requests: {standards}"
    );
    assert!(
        standards.contains(call),
        "the `standards` job calls trew's compliance.yml at v0.5.0: {standards}"
    );
    assert!(
        standards.contains("      gate: true"),
        "the `standards` job fails when a rule fails: {standards}"
    );
    let compliance = ci_job("compliance");
    assert!(
        compliance.contains(call),
        "the `compliance` job calls trew's compliance.yml at v0.5.0: {compliance}"
    );
}

#[test]
fn repo_standards_toml_binds_repo_1_to_agents_md_with_no_exception() {
    let map = table("repo-standards.toml");
    assert_eq!(string(&map, "schema"), "repo-standards/adoption/v1");
    let bindings = tables(&map, "binding");
    let [binding] = bindings.as_slice() else {
        panic!("repo-standards.toml binds one rule: {bindings:?}");
    };
    assert_eq!(string(binding, "rule"), "REPO-1");
    assert_eq!(
        strings(binding, "owners"),
        BTreeSet::from(["AGENTS.md".to_owned()])
    );
    assert!(
        tables(&map, "exception").is_empty(),
        "REPO-1 holds every AGENTS.md to its limit"
    );
}

/// Runs scripts/compliance-results.sh with `args`.
fn script(args: &[&str]) -> Output {
    #[expect(
        clippy::disallowed_methods,
        reason = "the test runs the script as CI's results job does"
    )]
    let mut command = Command::new("sh");
    command
        .arg(root().join("scripts/compliance-results.sh"))
        .args(args)
        .env_clear();
    #[expect(
        clippy::disallowed_methods,
        reason = "the test runs the script as CI's results job does"
    )]
    let output = command.output();
    output.expect("sh starts")
}

/// Returns the results document that the script prints for `args`.
fn results(args: &[&str]) -> serde_json::Value {
    let output = script(args);
    assert!(output.status.success(), "{output:?}");
    serde_json::from_slice(&output.stdout).expect("the script prints JSON")
}

/// Returns the entries of `document`, one for each rule.
fn entries(document: &serde_json::Value) -> Vec<serde_json::Value> {
    assert_eq!(document["schema"], "trew/results/v1");
    document["rules"].as_array().expect("a rules array").clone()
}

/// Returns the ids of the crumbkit rules that the `lane` job checks and of
/// the cases of the suite `gates`, in the order the script prints them.
fn printed_ids() -> Vec<String> {
    let cases = GATES.iter().map(|case| format!("gates/{case}"));
    lane_ids().into_iter().chain(cases).collect()
}

/// Returns the entry of `document` whose id is `id`.
fn entry(document: &serde_json::Value, id: &str) -> serde_json::Value {
    entries(document)
        .into_iter()
        .find(|entry| entry["id"] == id)
        .unwrap_or_else(|| panic!("the script prints no {id}: {document}"))
}

#[test]
fn the_script_prints_each_lane_checked_rule_and_then_each_case_of_the_gates_once() {
    for result in ["success", "failure", "cancelled", "skipped"] {
        let document = results(&[&format!("lane={result}"), &format!("macos={result}")]);
        let ids: Vec<String> = entries(&document)
            .iter()
            .map(|entry| entry["id"].as_str().expect("an id").to_owned())
            .collect();
        assert_eq!(ids, printed_ids(), "{result}");
    }
}

#[test]
fn the_script_gives_each_lane_checked_rule_the_lane_jobs_result() {
    for (result, expected) in [("success", "pass"), ("failure", "fail")] {
        // The macos job has the other result, so a rule that took it fails.
        let other = if result == "success" {
            "failure"
        } else {
            "success"
        };
        let document = results(&[&format!("lane={result}"), &format!("macos={other}")]);
        for id in lane_ids() {
            let entry = entry(&document, &id);
            assert_eq!(entry["result"], expected, "{entry}");
        }
    }
}

#[test]
fn the_script_marks_each_rule_not_run_when_the_lane_job_did_not_finish() {
    for result in ["skipped", "cancelled"] {
        let document = results(&[&format!("lane={result}"), "macos=success"]);
        for id in lane_ids() {
            let entry = entry(&document, &id);
            assert_eq!(entry["result"], "not_run", "{entry}");
            assert_eq!(
                entry["code"],
                format!("deadband::lanes::{result}"),
                "{entry}"
            );
        }
    }
}

#[test]
fn the_script_passes_a_case_of_the_gates_only_when_its_own_job_succeeded() {
    for case in GATES {
        for (result, expected, code) in [
            ("success", "pass", None),
            ("failure", "fail", None),
            ("cancelled", "not_run", Some("deadband::lanes::cancelled")),
            ("skipped", "not_run", Some("deadband::lanes::skipped")),
        ] {
            let args: Vec<String> = GATES
                .iter()
                .map(|job| {
                    let given = if *job == case { result } else { "success" };
                    format!("{job}={given}")
                })
                .collect();
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let document = results(&args);
            for other in GATES {
                let entry = entry(&document, &format!("gates/{other}"));
                if other == case {
                    assert_eq!(entry["result"], expected, "{args:?}: {entry}");
                    assert_eq!(entry["code"].as_str(), code, "{args:?}: {entry}");
                } else {
                    assert_eq!(entry["result"], "pass", "{args:?}: {entry}");
                }
            }
        }
    }
}

#[test]
fn the_script_refuses_a_missing_repeated_or_unknown_lane_and_admits_each_lane_once() {
    for args in [
        &[][..],
        &["lane=success"][..],
        &["macos=success"][..],
        &["lane=success", "macos=success", "lane=success"][..],
        &["lane=success", "macos=success", "overhead=success"][..],
        &["lane=success", "macos=done"][..],
        &["lane=success", "macos="][..],
    ] {
        let output = script(args);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {output:?}");
        assert!(output.stdout.is_empty(), "{args:?}: {output:?}");
        assert!(!output.stderr.is_empty(), "{args:?}: {output:?}");
    }
    let output = script(&["lane=success", "macos=success"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
}

#[test]
fn standards_toml_declares_the_suite_gates_with_the_cases_that_the_script_prints() {
    let standards = table("standards.toml");
    let suites = tables(&standards, "suite");
    let [suite] = suites.as_slice() else {
        panic!("standards.toml declares one suite: {suites:?}");
    };
    assert_eq!(string(suite, "name"), "gates");
    assert_eq!(strings(suite, "groups"), BTreeSet::from(["testing".into()]));
    assert_eq!(
        strings(suite, "cases"),
        GATES.iter().map(|case| (*case).to_owned()).collect()
    );
}

/// Returns the lines of the job `job` in the workflow `text`, from its key to
/// the next line that is indented as little as the key.
///
/// This reads ci.yml by its indentation of two spaces for each level, which
/// needs no YAML crate. Another layout makes the job unknown, and the test
/// that asks for it fails.
fn job_lines<'a>(text: &'a str, job: &str) -> Vec<&'a str> {
    let key = format!("  {job}:");
    let lines: Vec<&str> = text
        .lines()
        .skip_while(|line| *line != key)
        .skip(1)
        .take_while(|line| line.is_empty() || line.starts_with("   "))
        .collect();
    assert!(!lines.is_empty(), "ci.yml has no job `{job}`");
    lines
}

/// Returns the text of .github/workflows/ci.yml.
#[expect(
    clippy::disallowed_methods,
    reason = "BASE-5: the test reads a file of the repository or of its temporary home"
)]
fn ci() -> String {
    std::fs::read_to_string(root().join(".github/workflows/ci.yml")).expect("ci.yml is readable")
}

#[test]
fn the_results_job_needs_each_case_of_the_gates_and_gives_the_script_its_result() {
    let ci = ci();
    let results = job_lines(&ci, "results");
    let needs = format!("    needs: [{}]", GATES.join(", "));
    assert!(results.contains(&needs.as_str()), "no `{needs}`");
    for case in GATES {
        let variable = case.to_uppercase();
        let env = format!("{variable}: ${{{{ needs.{case}.result }}}}");
        assert!(results.iter().any(|line| line.trim() == env), "no `{env}`");
        let argument = format!("\"{case}=${variable}\"");
        assert!(
            results.iter().any(|line| line.contains(&argument)),
            "no `{argument}`"
        );
    }
}

#[test]
fn the_job_of_each_case_of_the_gates_runs_in_every_run_and_hides_no_failure() {
    let ci = ci();
    for case in GATES {
        for line in job_lines(&ci, case) {
            assert!(
                !line.starts_with("    if:"),
                "the job `{case}` skips some runs, and a run on main that skips it reports the \
                 suite without a result: {line}"
            );
            assert!(
                !line.contains("continue-on-error"),
                "the job `{case}` can succeed although a step failed: {line}"
            );
        }
    }
}

#[test]
fn every_index_names_the_same_commit_of_crumbkit_standards() {
    let standards = table("standards.toml");
    let commits: BTreeSet<String> = tables(&standards, "adopt")
        .into_iter()
        .map(|adopt| string(&table(string(adopt, "index")), "groups_commit").to_owned())
        .collect();
    assert_eq!(
        commits.len(),
        1,
        "trew names the standards commit in the report only when every index names the same \
         one: {commits:?}"
    );
}

/// Runs the built `deadband` binary with `args` and a cleared environment.
fn deadband(args: &[&str]) -> Output {
    #[expect(
        clippy::disallowed_methods,
        reason = "the test runs the built binary, as flightdeck does"
    )]
    let mut command = Command::new(env!("CARGO_BIN_EXE_deadband"));
    command.args(args).env_clear();
    #[expect(
        clippy::disallowed_methods,
        reason = "the test runs the built binary, as flightdeck does"
    )]
    let output = command.output();
    output.expect("the binary starts")
}

#[test]
fn deadband_version_prints_the_package_version_so_flightdeck_can_load_deadband() {
    let output = deadband(&["--version"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        format!("deadband {}\n", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn deadband_refuses_an_unknown_flag_beside_version_with_a_usage_failure() {
    let output = deadband(&["--versions"]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
}

#[test]
fn rust_standards_toml_binds_each_lane_checked_rule_and_base_58_and_no_other() {
    let map = table("rust-standards.toml");
    let bound: BTreeSet<String> = tables(&map, "binding")
        .into_iter()
        .map(|binding| string(binding, "rule").to_owned())
        .collect();
    let expected: BTreeSet<String> = RUST_LANE_RULES
        .iter()
        .chain(&["BASE-58"])
        .map(|rule| (*rule).to_owned())
        .collect();
    assert_eq!(bound, expected);
}

/// The most lines a production `.rs` file may have (BASE-21).
const MAX_LINES: usize = 1_000;

/// Appends to `found` each production `.rs` file under `directory` with its
/// count of lines. A file named `tests.rs` and the directories `tests`,
/// `benches` and `target` hold no production code, so they are skipped.
#[expect(
    clippy::disallowed_methods,
    reason = "BASE-5: the test reads the repository's source files"
)]
fn production_files(directory: &Path, found: &mut Vec<(PathBuf, usize)>) {
    let entries = std::fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("{} lists: {error}", directory.display()));
    for entry in entries {
        let path = entry
            .unwrap_or_else(|error| panic!("{} lists: {error}", directory.display()))
            .path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if path.is_dir() {
            if !matches!(name, "tests" | "benches" | "target") {
                production_files(&path, found);
            }
        } else if path.extension().is_some_and(|extension| extension == "rs") && name != "tests.rs"
        {
            let text = std::fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("{} reads: {error}", path.display()));
            found.push((path, text.lines().count()));
        }
    }
}

#[test]
fn no_production_rs_file_is_longer_than_1000_lines() {
    let mut found = Vec::new();
    production_files(&root().join("crates"), &mut found);
    assert!(
        found
            .iter()
            .any(|(path, _)| path.ends_with("crates/deadband/src/lib.rs")),
        "the walk finds the library's root: {found:?}"
    );
    let over: Vec<&(PathBuf, usize)> = found
        .iter()
        .filter(|(_, lines)| *lines > MAX_LINES)
        .collect();
    assert!(
        over.is_empty(),
        "split each file over {MAX_LINES} lines by responsibility (BASE-21): {over:?}"
    );
}
