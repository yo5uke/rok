//! End-to-end tests of the `rok` binary. Most need the network and an installed R, so they are
//! ignored by default; run them with `cargo test -p rok-cli -- --ignored`.

use std::path::Path;
use std::process::{Command, Output};

fn rok(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rok"))
        .args(args)
        .current_dir(home)
        .env("ROK_CACHE_DIR", home.join("cache"))
        .env("ROK_DATA_DIR", home.join("data"))
        .env("NO_COLOR", "1")
        .output()
        .expect("rok runs")
}

/// Output with `/` between path parts and `\n` at line ends, as on Unix.
fn unix_text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .replace('\\', "/")
        .replace("\r\n", "\n")
}

fn json(out: &Output) -> serde_json::Value {
    assert!(
        out.status.success(),
        "rok failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("JSON on stdout")
}

/// The R package always passes `--project .`: the project is found from its subdirectories
/// too, as without `--project`.
#[test]
fn finds_the_project_above_a_relative_directory() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path();
    let sub = home.join("proj/code");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(
        home.join("proj/rok.toml"),
        "[project]\nname = \"proj\"\nr = \"4.5\"\nsnapshot = \"2026-10-01\"\n\n[dependencies]\n",
    )
    .unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_rok"))
            .args(args)
            .current_dir(&sub)
            .env("ROK_CACHE_DIR", home.join("cache"))
            .env("ROK_DATA_DIR", home.join("data"))
            .env("NO_COLOR", "1")
            .output()
            .expect("rok runs")
    };
    for args in [
        &["status", "--json"][..],
        &["--project", ".", "status", "--json"],
        &["--project", "../code", "status", "--json"],
    ] {
        assert_eq!(json(&run(args))["project"], "proj", "{args:?}");
    }
    // Outside a project, the message names the directory that was searched.
    let outside = rok(home, &["--project", ".", "status"]);
    assert_eq!(outside.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&outside.stderr).contains("No rok.toml found in"));
}

/// `rok init` that stops before writing the project (here at the question about a nested
/// project) leaves no directory it created, and keeps those that were there.
#[test]
fn init_removes_the_directories_it_created_when_it_stops() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path();
    std::fs::create_dir_all(home.join("proj/existing")).unwrap();
    std::fs::write(home.join("proj/rok.toml"), "").unwrap();

    // Handed to a program (--json), and refused without a terminal.
    let asked = rok(home, &["init", "proj/new/deeper", "--json"]);
    assert_eq!(asked.status.code(), Some(2));
    let refused = rok(home, &["init", "proj/new/deeper"]);
    assert_eq!(refused.status.code(), Some(1));
    assert!(!home.join("proj/new").exists());

    let kept = rok(home, &["init", "proj/existing"]);
    assert_eq!(kept.status.code(), Some(1));
    assert!(home.join("proj/existing").is_dir());
}

/// The R package waits for events, not for stderr: arguments that cannot be parsed end with
/// the message and the exit status in the events file.
#[test]
fn reports_unparsed_arguments_as_events() {
    let t = tempfile::tempdir().unwrap();
    let events = t.path().join("events");
    let out = rok(
        t.path(),
        &[
            "r",
            "pin",
            "4.5",
            "--strategy",
            "bogus",
            "--json",
            "--events",
            events.to_str().unwrap(),
        ],
    );
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stderr.is_empty(), "the message goes to the events file");
    let text = std::fs::read_to_string(&events).unwrap();
    assert!(text.contains("invalid value 'bogus'"), "{text}");
    assert!(text.ends_with("\x01exit 2\n"), "{text}");
    // Without --events, the message is on stderr as usual.
    let out = rok(t.path(), &["r", "pin", "4.5", "--strategy", "bogus"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("invalid value 'bogus'"));
}

#[test]
fn rejects_missing_explicit_project_and_marks_optional_questions() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path();

    // Explicit non-`.` `--project` that is not a project must fail rather than run outside.
    let bad = rok(home, &["--project", "missing", "run", "--prepare"]);
    assert_eq!(bad.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&bad.stderr).contains("No rok.toml found in"));

    // `--project .` outside a project still works for commands allowed outside a project.
    let ok = json(&rok(
        home,
        &["--project", ".", "run", "--prepare", "--json"],
    ));
    assert_eq!(ok["prepared"], false);

    // Optional `init` prompts (`import-renv`) set `optional: true` in JSON mode.
    let renv_dir = home.join("has-renv");
    std::fs::create_dir_all(&renv_dir).unwrap();
    std::fs::write(renv_dir.join("renv.lock"), "{}").unwrap();
    let asked = rok(home, &["init", "has-renv", "--json"]);
    assert_eq!(asked.status.code(), Some(2));
    let needs: serde_json::Value = serde_json::from_slice(&asked.stdout).unwrap();
    assert_eq!(needs["needs"]["id"], "import-renv");
    assert_eq!(needs["needs"]["optional"], true);
}

#[test]
#[ignore = "needs the network and R"]
fn init_add_sync_remove() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path();

    let init = json(&rok(home, &["init", "proj", "--json"]));
    assert_eq!(init["name"], "proj");
    let proj = home.join("proj");
    for f in ["rok.toml", "rok.lock", ".Rprofile", ".rok/activate.R"] {
        assert!(proj.join(f).is_file(), "{f} was not created");
    }

    let added = json(&rok(home, &["--project", "proj", "add", "R6", "--json"]));
    assert_eq!(added["changes"][0]["name"], "R6");
    let lib = std::fs::read_dir(proj.join(".rok/library"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let lib = std::fs::read_dir(&lib)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(
        lib.join("R6/DESCRIPTION").is_file(),
        "R6 is not in {}",
        lib.display()
    );
    // The R package compares these with the loaded packages, to prompt to restart R (the
    // library is relative to where rok ran, as `--project` is).
    assert_eq!(added["linked"][0], "R6");
    assert_eq!(
        std::fs::canonicalize(home.join(added["library"].as_str().unwrap())).unwrap(),
        std::fs::canonicalize(&lib).unwrap()
    );

    // status: in sync (exit 0); why and tree read the lockfile.
    assert!(rok(&proj, &["status", "--check"]).status.success());
    let why = rok(&proj, &["why", "R6"]);
    assert_eq!(
        String::from_utf8_lossy(&why.stdout).trim(),
        "R6 2.6.1 (declared)"
    );
    let tree = rok(&proj, &["tree"]);
    assert!(String::from_utf8_lossy(&tree.stdout).starts_with("R6 "));

    // In sync: `--locked` passes. After a hand edit it fails without touching rok.lock.
    assert!(rok(&proj, &["sync", "--locked"]).status.success());
    let lock_before = std::fs::read_to_string(proj.join("rok.lock")).unwrap();
    let mut manifest = std::fs::read_to_string(proj.join("rok.toml")).unwrap();
    manifest.push_str("jsonlite = \"*\"\n");
    std::fs::write(proj.join("rok.toml"), manifest).unwrap();
    let locked = rok(&proj, &["sync", "--locked"]);
    assert!(!locked.status.success());
    assert!(String::from_utf8_lossy(&locked.stderr).contains("out of date"));
    assert_eq!(
        std::fs::read_to_string(proj.join("rok.lock")).unwrap(),
        lock_before
    );
    let synced = json(&rok(&proj, &["sync", "--json"]));
    assert_eq!(synced["changes"][0]["name"], "jsonlite");

    let removed = json(&rok(&proj, &["remove", "R6", "jsonlite", "--json"]));
    assert_eq!(removed["changes"].as_array().unwrap().len(), 2);
    assert!(!lib.join("R6").exists());
    assert!(proj.join(".rok/undo/rok.toml").is_file());

    let not_declared = rok(&proj, &["remove", "R6"]);
    assert!(!not_declared.status.success());

    // undo restores the state before `remove`.
    let undone = json(&rok(&proj, &["undo", "--json"]));
    assert_eq!(undone["changes"].as_array().unwrap().len(), 2);
    assert!(lib.join("R6/DESCRIPTION").is_file());
    assert!(
        !rok(&proj, &["undo"]).status.success(),
        "a second undo has nothing to undo"
    );
}

#[test]
#[ignore = "needs the network (GitHub, R-multiverse) and R"]
fn github_and_repository_packages() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path();
    json(&rok(home, &["init", "proj", "--json"]));
    let proj = home.join("proj");
    let read = |f: &str| std::fs::read_to_string(proj.join(f)).unwrap();

    // A GitHub package: declared with its repository, locked at a commit, built from source.
    let added = json(&rok(
        &proj,
        &["add", "gaborcsardi/praise", "--yes", "--json"],
    ));
    assert_eq!(added["changes"][0]["name"], "praise");
    assert!(
        added["changes"][0]["note"]
            .as_str()
            .unwrap()
            .starts_with("gaborcsardi/praise@")
    );
    assert!(read("rok.toml").contains(r#"praise = { github = "gaborcsardi/praise" }"#));
    assert!(read("rok.lock").contains(r#"source = { github = "gaborcsardi/praise", commit = ""#));

    // A package from a CRAN-like repository, by its URL: the repository is declared under a
    // name, and the URL and its Git origin are locked.
    let added = json(&rok(
        &proj,
        &[
            "add",
            "rcheology",
            "--repo",
            "https://community.r-multiverse.org/",
            "--yes",
            "--json",
        ],
    ));
    assert_eq!(added["changes"][0]["name"], "rcheology");
    assert!(read("rok.toml").contains(r#"rcheology = { repo = "multiverse" }"#));
    assert!(read("rok.toml").contains(r#"multiverse = "https://community.r-multiverse.org""#));
    assert!(read("rok.lock").contains(
        r#"repository = "multiverse", url = "https://community.r-multiverse.org", remote-url = ""#
    ));
    assert!(rok(&proj, &["sync", "--locked"]).status.success());
    assert!(rok(&proj, &["status", "--check"]).status.success());

    // CRAN's own URL means CRAN.
    json(&rok(
        &proj,
        &[
            "add",
            "R6",
            "--repo",
            "https://cloud.r-project.org",
            "--json",
        ],
    ));
    assert!(read("rok.toml").contains("R6 = \"*\""));

    // GitHub packages can be named by their repository.
    let removed = json(&rok(&proj, &["remove", "gaborcsardi/praise", "--json"]));
    assert_eq!(removed["changes"][0]["name"], "praise");
}

#[test]
#[ignore = "needs the network and R"]
fn runs_scripts_with_the_project_library() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path();
    json(&rok(home, &["init", "proj", "--json"]));
    let proj = home.join("proj");
    json(&rok(&proj, &["add", "R6", "--json"]));
    std::fs::write(
        proj.join("s.R"),
        "library(R6)\ncat(.libPaths(), commandArgs(TRUE), sep = '\\n')\nquit(status = 3)\n",
    )
    .unwrap();
    // Where rok's own R package is kept for this R (requirements chapter 4; rok() puts the data
    // directory in the directory it runs in).
    let minor = std::fs::read_dir(proj.join(".rok/library"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .file_name();
    std::fs::create_dir_all(proj.join("data/library").join(&minor)).unwrap();

    // The R package prepares the run first (with --json, so that questions come back to it);
    // outside a project there is nothing to prepare.
    let prepared = json(&rok(&proj, &["run", "--prepare", "--json"]));
    assert_eq!(prepared["prepared"], true);
    let outside = json(&rok(home, &["run", "--prepare", "--json"]));
    assert_eq!(outside["prepared"], false);

    // The script sees the project library first, then rok's own, gets its arguments, and its
    // exit status becomes rok's.
    let out = rok(&proj, &["run", "s.R", "--flag", "x"]);
    assert_eq!(
        out.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = unix_text(&out.stdout);
    let libs: Vec<&str> = stdout.lines().collect();
    assert!(libs[0].contains("/.rok/library/R-"), "{stdout}");
    assert!(libs[1].contains("/data/library/R-"), "{stdout}");
    assert!(stdout.contains("--flag\nx"), "{stdout}");

    let list = json(&rok(&proj, &["r", "list", "--json"]));
    assert!(!list["installed"].as_array().unwrap().is_empty());
    assert!(!list["available"].as_array().unwrap().is_empty());
}

#[test]
#[ignore = "needs the network and R"]
fn records_unmanaged_packages_installed_later() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path();
    json(&rok(home, &["init", "proj", "--json"]));
    let proj = home.join("proj");
    let manifest = proj.join("rok.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(&manifest, text + "\n[unmanaged]\npackages = [\"mypkg\"]\n").unwrap();
    json(&rok(&proj, &["sync", "--json"]));
    let lock = || std::fs::read_to_string(proj.join("rok.lock")).unwrap();
    assert!(!lock().contains("name = \"mypkg\""));

    // The person installs it (as BiocManager::install() would) after rok.lock was written.
    let lib = std::fs::read_dir(proj.join(".rok/library"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let lib = std::fs::read_dir(&lib)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let install = |version: &str| {
        std::fs::create_dir_all(lib.join("mypkg")).unwrap();
        std::fs::write(
            lib.join("mypkg/DESCRIPTION"),
            format!("Package: mypkg\nVersion: {version}\n"),
        )
        .unwrap();
    };
    install("1.0");
    let status = rok(&proj, &["status", "--check"]);
    assert!(!status.status.success());
    let text = unix_text(&status.stderr);
    assert!(
        text.contains("mypkg 1.0 is installed but not recorded in rok.lock"),
        "{text}"
    );
    assert!(!rok(&proj, &["sync", "--locked"]).status.success());

    // sync records it, and records an update.
    json(&rok(&proj, &["sync", "--json"]));
    assert!(
        lock().contains("name = \"mypkg\"\nversion = \"1.0\""),
        "{}",
        lock()
    );
    assert!(rok(&proj, &["status", "--check"]).status.success());
    install("1.1");
    json(&rok(&proj, &["sync", "--json"]));
    assert!(
        lock().contains("name = \"mypkg\"\nversion = \"1.1\""),
        "{}",
        lock()
    );
}

#[test]
#[ignore = "needs the network and R"]
fn hands_questions_back_to_programs() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path();
    json(&rok(home, &["init", "proj", "--json"]));
    let proj = home.join("proj");

    // A nested project needs confirmation: with --json and no terminal, rok changes nothing
    // and returns the question with exit status 2 (the R package asks it, then runs again).
    let asked = rok(&proj, &["init", "sub", "--json"]);
    assert_eq!(asked.status.code(), Some(2));
    let needs: serde_json::Value = serde_json::from_slice(&asked.stdout).unwrap();
    assert_eq!(needs["needs"]["id"], "init-nested");
    assert_eq!(needs["needs"]["default"], false);
    assert!(!proj.join("sub/rok.toml").exists());

    let answered = json(&rok(
        &proj,
        &["init", "sub", "--json", "--confirmed", "init-nested"],
    ));
    assert_eq!(answered["name"], "sub");
    assert!(proj.join("sub/rok.toml").is_file());

    // Installing R asks first, saying which version and where, even when asked for by name
    // (4.3.3: a version that the machine running the tests is unlikely to have).
    let asked = rok(home, &["r", "install", "4.3.3", "--json"]);
    assert_eq!(asked.status.code(), Some(2));
    let needs: serde_json::Value = serde_json::from_slice(&asked.stdout).unwrap();
    assert_eq!(needs["needs"]["id"], "install-r");
    let question = unix_text(needs["needs"]["question"].as_str().unwrap().as_bytes());
    assert!(
        question.starts_with("Install R 4.3.3 (as requested) in "),
        "{question}"
    );
    assert!(
        question.contains("R-4.3.3") || question.contains("/4.3.3"),
        "{question}"
    );
    // Without a terminal or --yes, no one can answer: nothing is installed.
    let refused = rok(home, &["r", "install", "4.3.3"]);
    assert_eq!(refused.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("--yes"));
    assert!(!home.join("data/r").exists());
}

#[test]
#[ignore = "needs the network and R"]
fn activates_projects_at_r_startup() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path();
    json(&rok(home, &["init", "proj", "--json"]));
    let proj = home.join("proj");
    json(&rok(&proj, &["add", "R6", "--json"]));
    let r_home = String::from_utf8(
        Command::new("Rscript")
            .args(["-e", "cat(R.home())"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let activate = |extra: &[&str]| {
        let mut args = vec!["activate", "--r-home", r_home.as_str()];
        args.extend_from_slice(extra);
        rok(&proj, &args)
    };

    // In sync: one line for people, the library and the lines for missing packages for R.
    let out = activate(&["--interactive"]);
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.starts_with("library=") && unix_text(&out.stdout).contains("/.rok/library/R-"));
    assert!(stdout.contains("\nhint_add=") && stdout.contains("\nhint_sync="));
    assert!(String::from_utf8_lossy(&out.stderr).contains("rok: proj (R "));

    // In R, an error about a package nothing handles gets the line; a handled one does not.
    // R for Windows has no --interactive; its --ess implies it.
    let interactive = if cfg!(windows) {
        "--ess"
    } else {
        "--interactive"
    };
    let r = Command::new("R")
        .args(["-q", "--no-save", interactive])
        .current_dir(&proj)
        .env("ROK_BINARY", env!("CARGO_BIN_EXE_rok"))
        .env("ROK_CACHE_DIR", home.join("cache"))
        .env("ROK_DATA_DIR", home.join("data"))
        .env("NO_COLOR", "1")
        .stdin(
            std::fs::File::open({
                let script = home.join("missing.R");
                std::fs::write(
                    &script,
                    "library(nopkg)\ntryCatch(library(nopkg2), error = function(e) NULL)\n\
                 cat('rlib:', getOption('rlib_restart_package_not_found'), '\\n')\n",
                )
                .unwrap();
                script
            })
            .unwrap(),
        )
        .output()
        .unwrap();
    let console = String::from_utf8_lossy(&r.stderr);
    assert!(console.contains("run `rok::add(\"nopkg\")`."), "{console}");
    assert!(!console.contains("nopkg2"), "{console}");
    // rlang::check_installed() raises an error instead of offering install.packages().
    assert!(String::from_utf8_lossy(&r.stdout).contains("rlib: FALSE"));

    // Out of sync in a non-interactive session: a warning, nothing synced (the default).
    let lib = stdout
        .lines()
        .next()
        .unwrap()
        .strip_prefix("library=")
        .unwrap()
        .to_string();
    rok_core::fsutil::remove_link(&std::path::Path::new(&lib).join("R6")).unwrap();
    let out = activate(&[]);
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("not synced"));
    assert!(!std::path::Path::new(&lib).join("R6").exists());

    // Interactive: a light sync happens by itself.
    let out = activate(&["--interactive"]);
    assert!(out.status.success());
    assert!(std::path::Path::new(&lib).join("R6/DESCRIPTION").is_file());

    // Strict mode stops R (exit status 3).
    let mut manifest = std::fs::read_to_string(proj.join("rok.toml")).unwrap();
    manifest.push_str("\n[sync]\nnoninteractive = \"error\"\n");
    std::fs::write(proj.join("rok.toml"), manifest).unwrap();
    assert_eq!(
        activate(&[]).status.code(),
        Some(0),
        "in sync: nothing to stop for"
    );
    rok_core::fsutil::remove_link(&std::path::Path::new(&lib).join("R6")).unwrap();
    assert_eq!(activate(&[]).status.code(), Some(3));
}

#[test]
#[ignore = "needs the network and R"]
fn scans_the_code_for_packages() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path();
    json(&rok(home, &["init", "proj", "--json"]));
    let proj = home.join("proj");
    json(&rok(&proj, &["add", "R6", "--json"]));
    std::fs::create_dir_all(proj.join("code")).unwrap();
    std::fs::write(
        proj.join("code/a.R"),
        "library(R6)\n# library(commented)\np <- ggplot2::ggplot() + geom_sf()\n",
    )
    .unwrap();

    // status: the undeclared packages, with where; nothing about the comment.
    let status = json(&rok(&proj, &["status", "--json"]));
    let undeclared = status["problems"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["code"] == "undeclared")
        .expect("undeclared packages reported");
    let details: Vec<&str> = undeclared["details"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d.as_str().unwrap())
        .collect();
    assert_eq!(
        details,
        [
            "ggplot2 (code/a.R:3)",
            "sf (for geom_sf()/coord_sf() in code/a.R:3)"
        ]
    );

    // why: where the code uses it.
    let why = rok(&proj, &["why", "R6"]);
    assert!(String::from_utf8_lossy(&why.stdout).contains("code/a.R:1"));

    // remove: a package the code uses needs an answer, and the default keeps it.
    let asked = rok(&proj, &["remove", "R6", "--json"]);
    assert_eq!(asked.status.code(), Some(2));
    let needs: serde_json::Value = serde_json::from_slice(&asked.stdout).unwrap();
    assert_eq!(needs["needs"]["id"], "remove-used");
    assert_eq!(needs["needs"]["default"], false);
    assert!(
        std::fs::read_to_string(proj.join("rok.toml"))
            .unwrap()
            .contains("R6")
    );
    json(&rok(
        &proj,
        &["remove", "R6", "--json", "--confirmed", "remove-used"],
    ));
    assert!(
        !std::fs::read_to_string(proj.join("rok.toml"))
            .unwrap()
            .contains("R6")
    );
}

#[test]
#[ignore = "needs the network and R"]
fn migrates_from_renv_and_back() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path();
    let proj = home.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    std::fs::write(
        proj.join("renv.lock"),
        r#"{
  "R": { "Version": "4.6.1", "Repositories": [ { "Name": "CRAN", "URL": "https://cloud.r-project.org" } ] },
  "Packages": {
    "R6": { "Package": "R6", "Version": "2.6.1", "Source": "Repository", "Repository": "CRAN" },
    "praise": { "Package": "praise", "Version": "1.0.0", "Source": "GitHub", "RemoteUsername": "gaborcsardi",
      "RemoteRepo": "praise", "RemoteRef": "HEAD", "RemoteSha": "094469afaf033af00aeb46527970f1db22f4d49d" },
    "limma": { "Package": "limma", "Version": "3.60.0", "Source": "Bioconductor" },
    "renv": { "Package": "renv", "Version": "1.0.7", "Source": "Repository", "Repository": "CRAN" }
  }
}"#,
    )
    .unwrap();
    std::fs::write(proj.join(".Rprofile"), "source(\"renv/activate.R\")\n").unwrap();

    // Bioconductor needs an answer; with it, the same versions, the GitHub commit, and limma
    // left to the user.
    let asked = rok(&proj, &["import", "renv", "--json", "--yes"]);
    assert!(
        asked.status.success(),
        "{}",
        String::from_utf8_lossy(&asked.stderr)
    );
    let lock = std::fs::read_to_string(proj.join("rok.lock")).unwrap();
    assert!(
        lock.contains("name = \"R6\"\nversion = \"2.6.1\""),
        "{lock}"
    );
    assert!(lock.contains("commit = \"094469afaf033af00aeb46527970f1db22f4d49d\""));
    let manifest = std::fs::read_to_string(proj.join("rok.toml")).unwrap();
    assert!(
        manifest.contains("[unmanaged]\npackages = [\"limma\"]"),
        "{manifest}"
    );
    assert_eq!(
        std::fs::read_to_string(proj.join(".Rprofile")).unwrap(),
        "source(\".rok/activate.R\")\n"
    );

    // And back: renv.lock from rok.lock, without Hash.
    let out = home.join("exported.lock");
    json(&rok(
        &proj,
        &[
            "export",
            "renv",
            "--output",
            out.to_str().unwrap(),
            "--json",
        ],
    ));
    let exported: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(exported["Packages"]["R6"]["Version"], "2.6.1");
    assert!(exported["Packages"]["R6"].get("Hash").is_none());
    assert_eq!(
        exported["Packages"]["praise"]["RemoteSha"],
        "094469afaf033af00aeb46527970f1db22f4d49d"
    );

    // undo reverts the migration.
    json(&rok(&proj, &["undo", "--json"]));
    assert!(!proj.join("rok.toml").exists() && !proj.join("rok.lock").exists());
    assert_eq!(
        std::fs::read_to_string(proj.join(".Rprofile")).unwrap(),
        "source(\"renv/activate.R\")\n"
    );
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs the network and R"]
fn writes_positron_settings_for_rok_s_r() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path();
    // An R that rok "installed": its default place under a temporary home, linking to the
    // installed R (no download).
    let out = Command::new("Rscript")
        .args(["-e", "cat(R.home('bin'), as.character(getRversion()))"])
        .output()
        .unwrap();
    let out = String::from_utf8(out.stdout).unwrap();
    let (bin, version) = out.rsplit_once(' ').unwrap();
    let managed = home.join(".local/share/R/rok/r").join(version).join("bin");
    std::fs::create_dir_all(&managed).unwrap();
    std::os::unix::fs::symlink(Path::new(bin).join("R"), managed.join("R")).unwrap();
    let minor = version.rsplit_once('.').unwrap().0;
    let run = |dir: &Path, args: &[&str], positron: bool| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_rok"));
        cmd.args(args)
            .current_dir(dir)
            .env("HOME", home)
            .env("ROK_CACHE_DIR", home.join("cache"))
            .env("NO_COLOR", "1")
            .env_remove("ROK_DATA_DIR")
            .env_remove("R_USER_DATA_DIR")
            .env_remove("XDG_DATA_HOME")
            .env_remove("POSITRON")
            .env_remove("TERM_PROGRAM");
        if positron {
            cmd.env("POSITRON", "1");
        }
        cmd.output().unwrap()
    };

    // Inside Positron: asked first (nothing written), then written with paths from ~.
    let asked = run(home, &["init", "proj", "--r", minor, "--json"], true);
    assert_eq!(
        asked.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&asked.stderr)
    );
    let needs: serde_json::Value = serde_json::from_slice(&asked.stdout).unwrap();
    assert_eq!(needs["needs"]["id"], "ide-settings");
    assert!(!home.join("proj/rok.toml").exists());
    let done = run(
        home,
        &[
            "init",
            "proj",
            "--r",
            minor,
            "--json",
            "--confirmed",
            "ide-settings",
        ],
        true,
    );
    assert_eq!(json(&done)["ide_settings"], true);
    let settings = std::fs::read_to_string(home.join("proj/.vscode/settings.json")).unwrap();
    assert!(
        settings.contains(&format!(
            "\"positron.r.interpreters.default\": \"~/.local/share/R/rok/r/{version}/bin/R\""
        )),
        "{settings}"
    );
    assert!(settings.contains("\"positron.r.customRootFolders\": [\"~/.local/share/R/rok/r\"]"));

    // Outside Positron: no settings.
    let other = run(home, &["init", "other", "--r", minor, "--json"], false);
    assert_eq!(json(&other)["ide_settings"], false);
    assert!(!home.join("other/.vscode").exists());
}
