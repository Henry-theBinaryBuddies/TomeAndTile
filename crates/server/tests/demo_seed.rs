//! Checks `contracts/fixtures/seeds/demo-campaign.json`, the class demo's
//! campaign (#159): the party copied from `anvil/`, the monsters exactly as
//! the Creature Cauldron importer makes them, every sheet accepted by the
//! server's import checks, every token linked and on the map, and every
//! picture present in `demo-assets/` under its own hash.

use std::fs;
use std::path::PathBuf;

use tt_contracts::v1::{Creature, Role, Snapshot, Token};
use tt_server::campaign::{validate_import, Campaign};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../contracts/fixtures")
}

fn read(relative: &str) -> Vec<u8> {
    let path = fixtures().join(relative);
    fs::read(&path).unwrap_or_else(|e| panic!("read {relative}: {e}"))
}

fn seed() -> Snapshot {
    serde_json::from_slice(&read("seeds/demo-campaign.json"))
        .unwrap_or_else(|e| panic!("the demo seed does not parse: {e}"))
}

fn anvil(file: &str) -> Creature {
    serde_json::from_slice(&read(&format!("anvil/{file}")))
        .unwrap_or_else(|e| panic!("anvil/{file} does not parse: {e}"))
}

fn creature<'a>(s: &'a Snapshot, id: &str) -> &'a Creature {
    s.creatures
        .iter()
        .find(|c| c.creature_id == id)
        .unwrap_or_else(|| panic!("no creature {id}"))
}

fn token<'a>(s: &'a Snapshot, id: &str) -> &'a Token {
    s.tokens
        .iter()
        .find(|t| t.token_id == id)
        .unwrap_or_else(|| panic!("no token {id}"))
}

/// (source file under anvil/, creature id in the seed)
const PARTY: [(&str, &str); 5] = [
    ("aldric-thorne-fighter-3.json", "creature-aldric"),
    ("borin-stonehelm-fighter-4-wizard-1.json", "creature-borin"),
    ("bronna-ironhearth-cleric-3.json", "creature-bronna"),
    ("kael-wren-ranger-3.json", "creature-kael"),
    ("mordecai-ash-warlock-3.json", "creature-mordecai"),
];

/// Which player controls each party member: two players, so two people can
/// each sign in, join the call and move only their own characters.
fn player_for(creature_id: &str) -> &'static str {
    match creature_id {
        "creature-borin" | "creature-bronna" => "mock-player-2",
        _ => "mock-player",
    }
}

/// (Creature Cauldron sample, creature id in the seed)
const MONSTERS: [(&str, &str); 3] = [
    ("monster-hollowvale-hexer.json", "creature-hexer"),
    ("monster-cinderkite.json", "creature-cinderkite"),
    ("monster-voidbloom-seer.json", "creature-voidbloom"),
];

#[test]
fn party_copies_match_their_anvil_sources() {
    let seed = seed();
    for (file, id) in PARTY {
        let source = anvil(file);
        let mut copy = creature(&seed, id).clone();
        copy.creature_id.clear();
        assert_eq!(
            copy, source,
            "{file}: the seed copy differs from its source"
        );
    }
}

#[test]
fn monsters_are_the_importers_output_unchanged() {
    let seed = seed();
    let samples = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../integrations/cauldron-import/tests/samples");
    for (file, id) in MONSTERS {
        let bytes = fs::read(samples.join(file)).unwrap_or_else(|e| panic!("read {file}: {e}"));
        let mut imported = tt_cauldron_import::import_monster(&bytes)
            .unwrap_or_else(|e| panic!("{file} does not import: {e:?}"))
            .creature;
        imported.creature_id = id.to_string();
        assert_eq!(
            creature(&seed, id),
            &imported,
            "{file}: the seed's sheet is not what the importer makes; re-run the importer"
        );
    }
}

#[test]
fn every_sheet_passes_the_servers_import_checks() {
    for c in &seed().creatures {
        validate_import(c).unwrap_or_else(|r| panic!("{}: {r:?}", c.name));
    }
}

#[test]
fn tokens_are_linked_on_the_scene_and_inside_the_map() {
    let seed = seed();
    let scene = &seed.scenes[0];
    assert_eq!(seed.active_scene_id, scene.scene_id);
    let level = &scene.levels[0];
    let map = level.background.as_ref().expect("the level has a map");
    assert_eq!((map.width, map.height), (1680, 1260));
    assert_eq!(seed.tokens.len(), PARTY.len() + 4);
    for t in &seed.tokens {
        assert_eq!(t.scene_id, scene.scene_id, "{}", t.token_id);
        assert_eq!(t.level_id, level.level_id, "{}", t.token_id);
        let c = creature(&seed, &t.creature_id);
        assert_eq!(t.hp_max, Some(c.hp_max), "{}", t.token_id);
        let p = t.position.as_ref().expect("position");
        assert!(
            p.x > 0.0 && p.x < map.width as f32 && p.y > 0.0 && p.y < map.height as f32,
            "{} is off the map",
            t.token_id
        );
    }
    for (_, id) in PARTY {
        let t = seed
            .tokens
            .iter()
            .find(|t| t.creature_id == id)
            .unwrap_or_else(|| panic!("no token for {id}"));
        assert_eq!(
            t.controller_user_ids,
            vec![player_for(id).to_string()],
            "{id}"
        );
        assert!(t.image.is_some(), "{id} has a portrait");
    }
    let kites = seed
        .tokens
        .iter()
        .filter(|t| t.creature_id == "creature-cinderkite")
        .count();
    assert_eq!(kites, 2, "two Cinderkites share one sheet");
}

#[test]
fn one_gm_and_two_players_each_with_their_own_characters() {
    let seed = seed();
    let members: Vec<(&str, Role)> = seed
        .members
        .iter()
        .map(|m| (m.user_id.as_str(), m.role()))
        .collect();
    assert_eq!(
        members,
        vec![
            ("mock-gm", Role::Gm),
            ("mock-player", Role::Player),
            ("mock-player-2", Role::Player),
        ]
    );
    for player in ["mock-player", "mock-player-2"] {
        let own = seed
            .tokens
            .iter()
            .filter(|t| t.controller_user_ids.iter().any(|u| u == player))
            .count();
        assert!(own >= 2, "{player} controls {own} party members");
    }
}

#[test]
fn only_the_voidbloom_seer_is_hidden() {
    let seed = seed();
    let hidden: Vec<&str> = seed
        .tokens
        .iter()
        .filter(|t| t.hidden)
        .map(|t| t.token_id.as_str())
        .collect();
    assert_eq!(hidden, vec!["token-voidbloom"]);
    assert!(token(&seed, "token-voidbloom")
        .controller_user_ids
        .is_empty());
}

#[test]
fn every_picture_is_in_demo_assets_under_its_own_hash() {
    let seed = seed();
    let refs = seed
        .scenes
        .iter()
        .flat_map(|s| s.levels.iter().filter_map(|l| l.background.as_ref()))
        .chain(seed.tokens.iter().filter_map(|t| t.image.as_ref()));
    let mut count = 0;
    for r in refs {
        assert!(
            r.url.is_empty(),
            "{}: the seed must not fix a url",
            r.asset_id
        );
        let bytes = read(&format!("seeds/demo-assets/{}.png", r.asset_id));
        let stored = tt_asset_pipeline::inspect(&bytes)
            .unwrap_or_else(|e| panic!("{}: {}", r.asset_id, e.code()));
        assert_eq!(stored.asset_id, r.asset_id);
        assert_eq!(stored.media_type, r.media_type);
        assert_eq!((stored.width, stored.height), (r.width, r.height));
        count += 1;
    }
    assert_eq!(count, 1 + PARTY.len());
}

#[test]
fn the_server_loads_it() {
    let campaign = Campaign::from_snapshot(seed());
    assert_eq!(campaign.tokens.len(), PARTY.len() + 4);
    assert_eq!(campaign.creatures.len(), PARTY.len() + MONSTERS.len());
}
