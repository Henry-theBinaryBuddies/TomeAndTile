//! Checks the format of `fixtures/walls/crossings.txt`, the shared test
//! vectors for the wall movement rule (ADR 0021 section 3, #220). The answers
//! themselves are checked by each copy of the rule (rules crate, mock server,
//! renderer); this test only makes sure every copy can read every line.

use std::collections::HashSet;

use tt_contracts::v1::WallKind;

const VECTORS: &str = include_str!("../../fixtures/walls/crossings.txt");

/// `<name> <kind> <open> <ax> <ay> <bx> <by> <expect>`, then the points.
const HEAD_FIELDS: usize = 8;
/// Largest coordinate the server accepts in a path (`bad_coordinate`).
const MAX_COORDINATE: f32 = 1_000_000.0;

/// The non-comment lines, with their 1-based line numbers.
fn cases() -> Vec<(usize, Vec<&'static str>)> {
    VECTORS
        .lines()
        .enumerate()
        .map(|(i, line)| (i + 1, line.trim()))
        .filter(|(_, line)| !line.is_empty() && !line.starts_with('#'))
        .map(|(n, line)| (n, line.split_whitespace().collect()))
        .collect()
}

fn number(n: usize, field: &str) -> f32 {
    field
        .parse()
        .unwrap_or_else(|e| panic!("line {n}: {field:?} is not an f32: {e}"))
}

#[test]
fn every_case_has_a_name_kind_open_flag_wall_and_answer() {
    let mut names = HashSet::new();
    for (n, f) in cases() {
        assert!(
            f.len() >= HEAD_FIELDS + 4,
            "line {n}: {} fields; a case needs {HEAD_FIELDS} plus at least two points",
            f.len()
        );
        assert!(names.insert(f[0]), "line {n}: name {} is used twice", f[0]);
        let known_name = WallKind::from_str_name(&format!("WALL_KIND_{}", f[1])).is_some();
        assert!(
            known_name || f[1].parse::<i32>().is_ok(),
            "line {n}: kind {:?} is neither a WallKind name nor a number",
            f[1]
        );
        assert!(
            f[2] == "0" || f[2] == "1",
            "line {n}: open must be 0 or 1, not {:?}",
            f[2]
        );
        for field in &f[3..7] {
            number(n, field);
        }
        assert!(
            f[7] == "clear" || f[7] == "blocked",
            "line {n}: expected answer must be clear or blocked, not {:?}",
            f[7]
        );
    }
}

#[test]
fn every_case_has_whole_points_and_a_valid_path() {
    for (n, f) in cases() {
        let coords = &f[HEAD_FIELDS..];
        assert!(
            coords.len() % 2 == 0,
            "line {n}: {} coordinates is not a whole number of points",
            coords.len()
        );
        // P0 may be anything. The later points must be what the server lets
        // through bad_coordinate, which runs before the wall check.
        for field in &coords[2..] {
            let v = number(n, field);
            assert!(
                v.is_finite() && v.abs() <= MAX_COORDINATE,
                "line {n}: path coordinate {field} is not finite and within {MAX_COORDINATE}"
            );
        }
    }
}

#[test]
fn the_file_has_both_answers() {
    let all = cases();
    assert!(all.len() > 50, "only {} cases", all.len());
    assert!(all.iter().any(|(_, f)| f[7] == "clear"));
    assert!(all.iter().any(|(_, f)| f[7] == "blocked"));
}
