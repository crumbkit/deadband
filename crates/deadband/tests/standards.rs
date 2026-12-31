//! The checks that deadband's standards.toml adopts the rules of crumbkit's
//! standard for each crumbkit crate deadband uses, that its `[[job]]` entries
//! give each rule that the `lane` job checks that job's result, and that they
//! give each case of the suite `gates` the result of the case's own job,
//! which runs in every run that reports, and that they give REPO-12 the
//! `file-size` job's result, and that repo-standards.toml binds REPO-10 and
//! REPO-11 to secrets.toml. It also holds the check of BASE-21, that no
//! production `.rs` file is longer than 1,000 lines.

// clippy allows `expect` and `panic` only in code under `cfg(test)`, and an
// integration test's helper functions are not under it without this attribute.
#![cfg(test)]
#![cfg_attr(test, allow(clippy::disallowed_methods, reason = "BASE-5: test code"))]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The rules of crumbkit's standard that the `lane` job's clippy, tests and
/// skill check judge, in the order the `lane` job's `[[job]]` lists them.
/// KIT-1 and KIT-3 are judged by a review in standards.toml instead.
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

/// The rules of the Rust standards that the `lane` job's clippy, tests,
/// `debug profile` and `rebuild` steps judge, in the order the `lane` job's
/// `[[job]]` lists them, after [`LANE_RULES`].
/// rust-standards.toml binds each of them, and BASE-58, whose pin trew
/// judges.
const RUST_LANE_RULES: [&str; 6] = [
    "BASE-5", "BASE-21", "BASE-50", "BASE-59", "BASE-60", "DUR-4",
];

/// The id of each rule that the `lane` job's result judges, in the order its
/// `[[job]]` lists them.
fn lane_ids() -> Vec<String> {
    let kit = LANE_RULES.iter().map(|rule| format!("crumbkit/{rule}"));
    let rust = RUST_LANE_RULES
        .iter()
        .map(|rule| format!("rust-standards/{rule}"));
    kit.chain(rust).collect()
}

/// The cases of the suite `gates`. Each is the job of ci.yml with that name,
/// which a `[[job]]` of standards.toml names, and the ruleset of main
/// requires both.
const GATES: [&str; 2] = ["lane", "macos"];

/// Each profile of crumbkit 0.10.0 with the prefix of its rule ids. The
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
        .unwrap_or_else(|| panic!("{rule} belongs to no profile of crumbkit 0.10.0"))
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
    let mut command = Command::new(env!("CARGO"));
    command.arg("-vV");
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
    let mut command = Command::new(env!("CARGO"));
    command
        .args(["metadata", "--format-version", "1", "--offline"])
        .args(args)
        .current_dir(root());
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

/// The ruleset requires `standards / compliance`, so the `standards` job
/// waits for the jobs that `compliance` waits for and passes their results
/// to trew's gate: a failed, cancelled or skipped `file-size` job fails
/// REPO-12 or leaves it unreadable, and the gate fails either way.
#[test]
fn the_standards_job_gates_each_pull_request_on_the_jobs_results_and_compliance_calls_the_same_trew_v0_9_0()
 {
    let call = "uses: crumbkit/trew/.github/workflows/compliance.yml@16e6aa0a8a2824a3da36bc54a9dad624fff3eac2";
    let standards = ci_job("standards");
    let needs = format!("    needs: [{}, file-size]\n", GATES.join(", "));
    assert!(
        standards.contains(&needs),
        "the `standards` job runs after the cases of the gates and `file-size`: {standards}"
    );
    assert!(
        standards.contains(
            "    if: >-\n      !cancelled()\n      && github.event_name == 'pull_request'\n    \
             permissions:\n"
        ),
        "the `standards` job runs on each pull request unless the run is cancelled: {standards}"
    );
    assert!(
        standards.contains(call),
        "the `standards` job calls trew's compliance.yml at v0.9.0: {standards}"
    );
    assert!(
        standards.contains("    with:\n      needs: ${{ toJSON(needs) }}\n      gate: true"),
        "the `standards` job passes GitHub's `needs` to trew's gate: {standards}"
    );
    let compliance = ci_job("compliance");
    assert!(
        compliance.contains(call),
        "the `compliance` job calls trew's compliance.yml at v0.9.0: {compliance}"
    );
}

#[test]
fn repo_standards_toml_binds_repo_1_to_agents_md_repo_12_to_the_file_size_job_and_both_secrets_rules_to_secrets_toml()
 {
    let map = table("repo-standards.toml");
    assert_eq!(string(&map, "schema"), "repo-standards/adoption/v1");
    let bindings = tables(&map, "binding");
    let [repo_1, repo_12, repo_10, repo_11] = bindings.as_slice() else {
        panic!("repo-standards.toml binds four rules: {bindings:?}");
    };
    assert_eq!(string(repo_1, "rule"), "REPO-1");
    assert_eq!(
        strings(repo_1, "owners"),
        BTreeSet::from(["AGENTS.md".to_owned()])
    );
    assert_eq!(string(repo_12, "rule"), "REPO-12");
    assert_eq!(
        strings(repo_12, "owners"),
        BTreeSet::from([
            ".github/workflows/ci.yml".to_owned(),
            "every source file".to_owned(),
        ])
    );
    // No workflow here reads a stored secret, so secrets.toml is absent and
    // both secrets rules pass; the first secret that a workflow reads needs
    // its record there.
    assert_eq!(string(repo_10, "rule"), "REPO-10");
    assert!(
        strings(repo_10, "owners").contains("secrets.toml"),
        "REPO-10 is owned by secrets.toml: {repo_10:?}"
    );
    assert_eq!(string(repo_11, "rule"), "REPO-11");
    assert_eq!(
        strings(repo_11, "owners"),
        BTreeSet::from(["secrets.toml".to_owned()])
    );
    assert!(
        tables(&map, "exception").is_empty(),
        "no binding of repo-standards.toml has an exception"
    );
}

/// REPO-12: the `file-size` job runs crumbkit/standards' file-size.yml on
/// each pull request and in each run on main, and its condition also admits
/// merge-queue runs, as file-size.yml's header asks of every caller. That
/// workflow downloads bin/file-size from the commit that
/// standards/repo-standards.toml names, so the job pins file-size.yml at the
/// same commit, and the index lists REPO-12.
#[test]
fn the_file_size_job_runs_on_pull_requests_and_on_main_at_the_index_commit() {
    let index = table("standards/repo-standards.toml");
    let commit = string(&index, "commit");
    assert!(
        index
            .get("rules")
            .and_then(toml::Value::as_table)
            .is_some_and(|rules| rules.contains_key("REPO-12")),
        "the index lists REPO-12"
    );
    let file_size = ci_job("file-size");
    assert!(
        file_size.contains(
            "    if: github.event_name == 'pull_request' || github.event_name == 'merge_group' \
             || github.ref == 'refs/heads/main'\n"
        ),
        "the `file-size` job's condition admits pull requests, merge-queue runs and runs on \
         main: {file_size}"
    );
    assert!(
        file_size.contains(&format!(
            "    uses: crumbkit/standards/.github/workflows/file-size.yml@{commit}"
        )),
        "the `file-size` job calls file-size.yml at the index's commit {commit}: {file_size}"
    );
}

#[test]
fn standards_toml_declares_the_suite_gates_with_a_case_for_each_required_job() {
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
fn ci() -> String {
    std::fs::read_to_string(root().join(".github/workflows/ci.yml")).expect("ci.yml is readable")
}

/// Returns the ids that the `[[job]]` of standards.toml named `name` judges,
/// in the order it lists them.
fn judges(name: &str) -> Vec<String> {
    let standards = table("standards.toml");
    let jobs = tables(&standards, "job");
    let found: Vec<&&toml::Table> = jobs
        .iter()
        .filter(|job| string(job, "name") == name)
        .collect();
    let [job] = found.as_slice() else {
        panic!("standards.toml has one `[[job]]` named `{name}`: {jobs:?}");
    };
    job.get("judges")
        .and_then(toml::Value::as_array)
        .unwrap_or_else(|| panic!("the `[[job]]` `{name}` lists its judges: {job:?}"))
        .iter()
        .map(|id| id.as_str().expect("each judged id is a string").to_owned())
        .collect()
}

#[test]
fn standards_toml_has_a_job_for_each_case_of_the_gates_and_for_file_size_and_no_other() {
    let standards = table("standards.toml");
    assert_eq!(
        string(&standards, "schema"),
        "trew/standards/v3",
        "`[[job]]` needs trew/standards/v3"
    );
    let names: Vec<&str> = tables(&standards, "job")
        .into_iter()
        .map(|job| string(job, "name"))
        .collect();
    assert_eq!(names, [GATES[0], GATES[1], "file-size"]);
}

#[test]
fn the_lane_job_judges_each_lane_checked_rule_and_its_own_case_of_the_gates() {
    let expected: Vec<String> = lane_ids()
        .into_iter()
        .chain(["gates/lane".to_owned()])
        .collect();
    assert_eq!(judges("lane"), expected);
}

#[test]
fn the_macos_job_judges_only_its_own_case_of_the_gates() {
    assert_eq!(judges("macos"), vec!["gates/macos".to_owned()]);
}

#[test]
fn the_file_size_job_judges_only_repo_12() {
    assert_eq!(
        judges("file-size"),
        vec!["repo-standards/REPO-12".to_owned()]
    );
}

/// Returns the text of the `if` of the job whose lines are `lines`: the
/// line of its `if:` key and each line indented further below it.
fn job_if(lines: &[&str]) -> String {
    let guard: Vec<&str> = lines
        .iter()
        .skip_while(|line| !line.starts_with("    if:"))
        .enumerate()
        .take_while(|(index, line)| *index == 0 || line.starts_with("     "))
        .map(|(_, line)| line.trim())
        .collect();
    assert!(!guard.is_empty(), "the job has no `if`: {lines:?}");
    guard.join(" ")
}

#[test]
fn the_compliance_job_needs_each_case_of_the_gates_and_file_size_and_passes_trew_its_needs() {
    let ci = ci();
    let compliance = job_lines(&ci, "compliance");
    let needs = format!("    needs: [{}, file-size]", GATES.join(", "));
    assert!(
        compliance.contains(&needs.as_str()),
        "no `{needs}`: {compliance:?}"
    );
    assert!(
        compliance
            .iter()
            .any(|line| line.trim() == "needs: ${{ toJSON(needs) }}"),
        "the `compliance` job passes trew no `toJSON(needs)`: {compliance:?}"
    );
    let guard = job_if(&compliance);
    assert!(
        guard.contains("!cancelled()") && !guard.contains(".result"),
        "the `compliance` job runs whatever the needed jobs' results, so a failing lane shows \
         as failing rules on the page: {guard}"
    );
    for exclusion in [
        "github.event_name != 'pull_request'",
        "github.event_name != 'merge_group'",
        "github.ref == 'refs/heads/main'",
    ] {
        assert!(
            guard.contains(exclusion),
            "the `compliance` job publishes the report only from runs on main that are not a \
             pull request or the merge queue, so its `if` holds `{exclusion}`: {guard}"
        );
    }
    assert!(
        !compliance
            .iter()
            .any(|line| line.contains("results-artifact")),
        "trew writes the jobs' results itself: {compliance:?}"
    );
    assert!(
        !ci.lines().any(|line| line == "  results:"),
        "ci.yml keeps the `results` job that trew replaced"
    );
    assert!(
        !root().join("scripts/compliance-results.sh").exists(),
        "scripts/compliance-results.sh is left although trew writes the jobs' results"
    );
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
    let mut command = Command::new(env!("CARGO_BIN_EXE_deadband"));
    command.args(args).env_clear();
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

/// The line at the library's root that lets code compiled only for tests
/// call the methods that clippy.toml refuses (BASE-5).
const TEST_CODE_ALLOWANCE: &str =
    r#"#![cfg_attr(test, allow(clippy::disallowed_methods, reason = "BASE-5: test code"))]"#;

/// Appends to `found` the path of each `.rs` file under `directory`, test
/// files included.
fn rust_files(directory: &Path, found: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("{} lists: {error}", directory.display()));
    for entry in entries {
        let path = entry
            .unwrap_or_else(|error| panic!("{} lists: {error}", directory.display()))
            .path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

#[test]
fn src_lib_rs_alone_lifts_the_effect_lint_and_only_for_test_code() {
    // rustfmt splits a long attribute over lines, so the search ignores
    // whitespace.
    let lifts = |text: &str| {
        let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        compact.matches("allow(clippy::disallowed_methods").count()
    };
    let src = root().join("crates/deadband/src");
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    let lifting: BTreeSet<PathBuf> = files
        .into_iter()
        .filter(|path| {
            let text = std::fs::read_to_string(path)
                .unwrap_or_else(|error| panic!("{} reads: {error}", path.display()));
            lifts(&text) > 0
        })
        .collect();
    assert_eq!(
        lifting,
        BTreeSet::from([src.join("lib.rs")]),
        "BASE-5: no file under crates/deadband/src but the library's root lifts disallowed_methods"
    );
    let lib = std::fs::read_to_string(src.join("lib.rs")).expect("lib.rs is readable");
    assert_eq!(lifts(&lib), 1, "lib.rs lifts disallowed_methods once");
    assert!(
        lib.lines().any(|line| line == TEST_CODE_ALLOWANCE),
        "lib.rs lifts disallowed_methods only for test code, with exactly {TEST_CODE_ALLOWANCE}"
    );
}
