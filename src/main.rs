#![forbid(unsafe_code)]
//! SigmaOS-configuration-diff — config diff CLI.
//!
//! Commands:
//!   cfgdiff FILE_A FILE_B           Unified diff of two files
//!   cfgdiff --dirs DIR_A DIR_B      Recursive directory comparison
//!   cfgdiff --status FILE_A FILE_B  Same/Added/Removed/Changed only
//!
//! Pure std implementation (LCS diff, no external diff tools).

use std::path::Path;
use std::process::ExitCode;

use configuration_diff::{diff_dirs, diff_text, render_unified, status_paths, EntryStatus};

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("sigmaos-configuration-diff: {msg}");
    ExitCode::FAILURE
}

const USAGE: &str = "usage: sigmaos-configuration-diff <command>\n\
         \n\
         commands:\n\
         \x20 FILE_A FILE_B              unified diff of two files\n\
         \x20 --dirs DIR_A DIR_B         recursive directory diff\n\
         \x20 --status PATH_A PATH_B     status only";

fn usage() -> ! {
    eprintln!("{USAGE}");
    std::process::exit(2);
}

fn help() -> ! {
    println!("{USAGE}");
    std::process::exit(0);
}

fn status_name(s: EntryStatus) -> &'static str {
    match s {
        EntryStatus::Same => "same",
        EntryStatus::Added => "added",
        EntryStatus::Removed => "removed",
        EntryStatus::Changed => "changed",
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args[0] == "-h" || args[0] == "--help" {
        help();
    }

    if args[0] == "--dirs" {
        let (Some(a), Some(b)) = (args.get(1), args.get(2)) else {
            usage()
        };
        return match diff_dirs(Path::new(a), Path::new(b)) {
            Ok(diffs) => {
                let mut changed = 0;
                for d in &diffs {
                    if d.status != EntryStatus::Same {
                        changed += 1;
                        println!("{}\t{}", status_name(d.status), d.rel.display());
                    }
                }
                println!("-- {} entries, {} differ", diffs.len(), changed);
                if changed == 0 {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::from(1)
                }
            }
            Err(e) => fail(e),
        };
    }

    if args[0] == "--status" {
        let (Some(a), Some(b)) = (args.get(1), args.get(2)) else {
            usage()
        };
        return match status_paths(Path::new(a), Path::new(b)) {
            Ok(s) => {
                println!("{}", status_name(s));
                if s == EntryStatus::Same {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::from(1)
                }
            }
            Err(e) => fail(e),
        };
    }

    let (Some(a), Some(b)) = (args.first(), args.get(1)) else {
        usage()
    };
    let pa = Path::new(a);
    let pb = Path::new(b);
    if pa.is_dir() || pb.is_dir() {
        return match diff_dirs(pa, pb) {
            Ok(diffs) => {
                for d in &diffs {
                    println!("{}\t{}", status_name(d.status), d.rel.display());
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(e),
        };
    }

    let a_bytes = match std::fs::read(pa) {
        Ok(b) => b,
        Err(e) => return fail(e),
    };
    let b_bytes = match std::fs::read(pb) {
        Ok(b) => b,
        Err(e) => return fail(e),
    };
    if a_bytes.contains(&0) || b_bytes.contains(&0) {
        return fail(format_args!("{} or {} looks binary", a, b));
    }
    let lines = diff_text(
        &String::from_utf8_lossy(&a_bytes),
        &String::from_utf8_lossy(&b_bytes),
    );
    if lines
        .iter()
        .all(|l| matches!(l, configuration_diff::DiffLine::Context { .. }))
    {
        println!("files identical");
        ExitCode::SUCCESS
    } else {
        print!("{}", render_unified(a, b, &lines));
        ExitCode::from(1)
    }
}
