//! Tests of `mark-pr-as-locally-selected-for-work`: the pick file path it prints.
#![cfg(unix)]

use std::{env, fs, process::Command};

const BIN: &str = env!("CARGO_BIN_EXE_mark-pr-as-locally-selected-for-work");

#[test]
fn no_arguments_is_a_usage_error() {
    let out = Command::new(BIN).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn prints_the_pick_file_path_in_the_state_folder() {
    let dir = env::temp_dir().join(format!("mark-pr-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let out = Command::new(BIN)
        .arg("tupe12334")
        .env("REIN_PROJECT_CLEANUP_STATE", &dir)
        .output()
        .unwrap();
    assert!(out.status.success());
    let printed = String::from_utf8(out.stdout).unwrap();
    assert_eq!(printed.trim_end(), dir.join("pick-547327487.json").to_str().unwrap());
    assert!(dir.is_dir(), "the state folder is created");
    fs::remove_dir_all(&dir).unwrap();
}
