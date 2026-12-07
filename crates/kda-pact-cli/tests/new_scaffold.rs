//! Integration tests for `pact new` template layering, flag validation,
//! `--force` non-overwriting behavior, initial codegen, and `pact codegen --check`.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn scratch(tag: &str) -> std::io::Result<PathBuf> {
  let id = COUNTER.fetch_add(1, Ordering::Relaxed);
  let dir = std::env::temp_dir().join(format!("pact-new-scaffold-{tag}-{}-{id}", std::process::id()));
  let _ = std::fs::remove_dir_all(&dir);
  std::fs::create_dir_all(&dir)?;
  Ok(dir)
}

#[test]
fn all_four_first_release_templates_generate_valid_manifests_codegen_and_pass_repl_tests() {
  let matrix: &[(&str, &[&str], &str, &str)] = &[
    (
      "react_vite",
      &["--app", "--framework", "react", "--bundler", "vite", "--test", "vitest"],
      "vite.config.ts",
      "vitest.config.ts",
    ),
    (
      "react_rsbuild",
      &[
        "--app",
        "--framework",
        "react",
        "--bundler",
        "rsbuild",
        "--test",
        "rstest",
      ],
      "rsbuild.config.ts",
      "rstest.config.ts",
    ),
    (
      "next_app",
      &["--app", "--framework", "next", "--test", "vitest"],
      "next.config.ts",
      "vitest.config.ts",
    ),
    (
      "vanilla_vite",
      &[
        "--app",
        "--framework",
        "vanilla",
        "--bundler",
        "vite",
        "--test",
        "vitest",
      ],
      "vite.config.ts",
      "vitest.config.ts",
    ),
  ];

  for (name, extra_args, bundler_file, test_file) in matrix {
    let dir = scratch(name).unwrap();
    let mut args = vec!["new", name];
    args.extend_from_slice(extra_args);
    args.extend_from_slice(&["--no-install", "--no-git"]);

    let out = Command::new(env!("CARGO_BIN_EXE_pact"))
      .args(&args)
      .current_dir(&dir)
      .output()
      .unwrap();
    assert!(
      out.status.success(),
      "pact new {name} failed: {}",
      String::from_utf8_lossy(&out.stderr)
    );

    let root = dir.join(name);
    assert!(root.join("pact.toml").is_file(), "{name}: missing pact.toml");
    assert!(root.join("package.json").is_file(), "{name}: missing package.json");
    assert!(root.join(bundler_file).is_file(), "{name}: missing {bundler_file}");
    assert!(root.join(test_file).is_file(), "{name}: missing {test_file}");
    assert!(
      root.join("src/pact/index.ts").is_file(),
      "{name}: missing initial codegen"
    );

    // package.json must parse as valid JSON with expected scripts and dependencies.
    let pkg: serde_json::Value =
      serde_json::from_str(&std::fs::read_to_string(root.join("package.json")).unwrap()).unwrap();
    assert_eq!(pkg["name"], *name);
    assert_eq!(pkg["scripts"]["test"], "pact test");
    assert_eq!(pkg["scripts"]["codegen"], "pact codegen");
    assert!(pkg["devDependencies"]["@pact-toolbox/toolchain"].is_string());
    assert!(pkg["devDependencies"]["@pact-toolbox/unplugin"].is_string());

    // `pact codegen --check` must pass right out of the box.
    let check = Command::new(env!("CARGO_BIN_EXE_pact"))
      .args(["codegen", "--check"])
      .current_dir(&root)
      .output()
      .unwrap();
    assert!(
      check.status.success(),
      "{name}: codegen --check failed: {}",
      String::from_utf8_lossy(&check.stderr)
    );

    // `pact test --repl` must pass right out of the box.
    let test = Command::new(env!("CARGO_BIN_EXE_pact"))
      .args(["test", "--repl"])
      .current_dir(&root)
      .output()
      .unwrap();
    assert!(
      test.status.success(),
      "{name}: pact test --repl failed: {}",
      String::from_utf8_lossy(&test.stderr)
    );

    let _ = std::fs::remove_dir_all(&dir);
  }
}

#[test]
fn all_self_contained_starter_templates_pass_check_codegen_and_repl_tests() {
  let starters = ["todo", "token", "escrow", "crowdfund", "multisig", "amm"];
  for template in starters {
    let name = format!("demo_{template}");
    let dir = scratch(&format!("starter-{template}")).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_pact"))
      .args([
        "new",
        &name,
        "--app",
        "--template",
        template,
        "--no-install",
        "--no-git",
      ])
      .current_dir(&dir)
      .output()
      .unwrap();
    assert!(
      out.status.success(),
      "pact new --template {template} failed: {}",
      String::from_utf8_lossy(&out.stderr)
    );

    let root = dir.join(&name);
    assert!(
      root.join("src/dapp/AppView.tsx").is_file(),
      "{template}: missing AppView.tsx"
    );
    assert!(root.join("src/dapp/ui.tsx").is_file(), "{template}: missing ui.tsx");
    assert!(
      root.join("src/pact/index.ts").is_file(),
      "{template}: missing initial codegen"
    );

    for cmd_args in [&["check"][..], &["codegen", "--check"][..], &["test", "--repl"][..]] {
      let res = Command::new(env!("CARGO_BIN_EXE_pact"))
        .args(cmd_args)
        .current_dir(&root)
        .output()
        .unwrap();
      assert!(
        res.status.success(),
        "{template}: `pact {}` failed:\nstdout: {}\nstderr: {}",
        cmd_args.join(" "),
        String::from_utf8_lossy(&res.stdout),
        String::from_utf8_lossy(&res.stderr)
      );
    }

    let _ = std::fs::remove_dir_all(&dir);
  }
}

#[test]
fn contradictory_flags_fail_with_exit_code_2() {
  let dir = scratch("contradictions").unwrap();
  for bad in [
    &["new", "bad", "--framework", "next", "--bundler", "rsbuild"][..],
    &["new", "bad", "--framework", "vanilla", "--bundler", "rsbuild"][..],
    &["new", "bad", "--template", "token", "--framework", "vanilla"][..],
    &["new", "bad", "--contracts", "--framework", "react"][..],
  ] {
    let out = Command::new(env!("CARGO_BIN_EXE_pact"))
      .args(bad)
      .current_dir(&dir)
      .output()
      .unwrap();
    assert_eq!(
      out.status.code(),
      Some(2),
      "expected exit 2 for {bad:?}, got {:?}: {}",
      out.status.code(),
      String::from_utf8_lossy(&out.stderr)
    );
  }
  let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn force_adds_missing_files_without_overwriting_existing_ones() {
  let dir = scratch("force").unwrap();
  let target = dir.join("my_app");
  std::fs::create_dir_all(&target).unwrap();
  std::fs::write(target.join("pact.toml"), "# custom manifest\n").unwrap();

  // Refused without --force.
  let refused = Command::new(env!("CARGO_BIN_EXE_pact"))
    .args(["new", "my_app", "--contracts", "--no-git"])
    .current_dir(&dir)
    .output()
    .unwrap();
  assert!(!refused.status.success());

  // Allowed with --force, preserving existing pact.toml and listing it as skipped.
  let forced = Command::new(env!("CARGO_BIN_EXE_pact"))
    .args(["new", "my_app", "--contracts", "--force", "--no-git"])
    .current_dir(&dir)
    .output()
    .unwrap();
  assert!(forced.status.success());
  assert_eq!(
    std::fs::read_to_string(target.join("pact.toml")).unwrap(),
    "# custom manifest\n"
  );
  assert!(target.join("pact/my_app.pact").is_file());
  let stdout = String::from_utf8_lossy(&forced.stdout);
  assert!(stdout.contains("Skipped existing files:"), "{stdout}");
  assert!(stdout.contains("pact.toml"), "{stdout}");

  let _ = std::fs::remove_dir_all(&dir);
}
