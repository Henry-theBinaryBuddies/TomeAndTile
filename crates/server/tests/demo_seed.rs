//! Checks `contracts/fixtures/seeds/demo-campaign.json`, the class demo's
//! campaign (#159): the party copied from `anvil/`, the monsters exactly as
//! the Creature Cauldron importer makes them, every sheet accepted by the
//! server's import checks, every token linked and on the map, and every
//! picture present in `demo-assets/` under its own hash.

use std::fs;
use std::path::PathBuf;

use tt_contracts::v1::{
    event, intent, Creature, Event, Intent, MoveTokenIntent, Role, SetDoorIntent, Snapshot, Token,
    UseAbilityIntent, Vec2,
};
use tt_rules::dice::Rng;
use tt_server::campaign::{validate_import, Campaign, Rejection};
use tt_server::ids::SequentialIds;
use tt_server::rng::RollSource;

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

/// Moves against the seed's crypt walls (#220, ADR 0021). The crypt runs
/// from (770,840) to (1190,1190); its only way in is the closed door
/// `wall-crypt-door`, from (910,840) to (1050,840) on its north side.
fn move_aldric(path: &[(f32, f32)]) -> Intent {
    Intent {
        client_intent_id: "move-aldric".into(),
        kind: Some(intent::Kind::MoveToken(MoveTokenIntent {
            token_id: "token-aldric".into(),
            path: path.iter().map(|&(x, y)| Vec2 { x, y }).collect(),
            ..Default::default()
        })),
    }
}

/// `user` sends `intent`; no dice are rolled.
fn send(campaign: &mut Campaign, user: &str, intent: Intent) -> Result<Vec<Event>, Rejection> {
    campaign.apply(
        user,
        intent,
        0,
        &mut FixedRolls(vec![0], 0),
        &mut SequentialIds::new(),
    )
}

/// The GM puts Aldric at `at`; the GM is never checked against walls.
fn gm_places_aldric(campaign: &mut Campaign, at: (f32, f32)) {
    send(campaign, "mock-gm", move_aldric(&[at]))
        .unwrap_or_else(|e| panic!("the GM's move was refused: {e:?}"));
}

fn aldric_at(campaign: &Campaign) -> (f32, f32) {
    let p = token(&campaign_snapshot(campaign), "token-aldric")
        .position
        .expect("Aldric has a position");
    (p.x, p.y)
}

/// The player who controls Aldric moves him along `path`; returns the
/// result, and on a refusal checks that nothing changed.
fn player_moves_aldric(campaign: &mut Campaign, path: &[(f32, f32)]) -> Result<(), &'static str> {
    let player = player_for("creature-aldric");
    let (scenes, tokens, seq, logged) = (
        campaign.scenes.clone(),
        campaign.tokens.clone(),
        campaign.seq,
        campaign.log.len(),
    );
    match send(campaign, player, move_aldric(path)) {
        Ok(_) => Ok(()),
        Err(r) => {
            assert_eq!(campaign.scenes, scenes, "{}: scenes changed", r.code);
            assert_eq!(campaign.tokens, tokens, "{}: tokens changed", r.code);
            assert_eq!(campaign.seq, seq, "{}: seq changed", r.code);
            assert_eq!(campaign.log.len(), logged, "{}: the log grew", r.code);
            Err(r.code)
        }
    }
}

#[test]
fn a_players_drag_of_aldric_straight_into_the_crypt_is_blocked_by_its_wall() {
    let mut campaign = Campaign::from_snapshot(seed());
    assert_eq!(aldric_at(&campaign), (105.0, 175.0));
    assert_eq!(
        player_moves_aldric(&mut campaign, &[(945.0, 945.0)]),
        Err("blocked_by_wall")
    );
    assert_eq!(aldric_at(&campaign), (105.0, 175.0));
}

#[test]
fn the_gms_same_drag_into_the_crypt_is_accepted() {
    let mut campaign = Campaign::from_snapshot(seed());
    gm_places_aldric(&mut campaign, (945.0, 945.0));
    assert_eq!(aldric_at(&campaign), (945.0, 945.0));
}

#[test]
fn a_player_may_walk_round_the_crypt_in_two_straight_legs() {
    let mut campaign = Campaign::from_snapshot(seed());
    gm_places_aldric(&mut campaign, (945.0, 805.0));
    assert_eq!(
        player_moves_aldric(&mut campaign, &[(735.0, 805.0), (735.0, 1015.0)]),
        Ok(())
    );
    assert_eq!(aldric_at(&campaign), (735.0, 1015.0));
}

#[test]
fn a_player_may_not_cut_the_crypts_corner_diagonally() {
    let mut campaign = Campaign::from_snapshot(seed());
    gm_places_aldric(&mut campaign, (805.0, 805.0));
    // The diagonal passes exactly through the corner (770,840).
    assert_eq!(
        player_moves_aldric(&mut campaign, &[(735.0, 875.0)]),
        Err("blocked_by_wall")
    );
    assert_eq!(aldric_at(&campaign), (805.0, 805.0));
}

#[test]
fn once_the_gm_opens_the_crypt_door_a_player_walks_through_it() {
    let mut campaign = Campaign::from_snapshot(seed());
    gm_places_aldric(&mut campaign, (945.0, 805.0));
    assert_eq!(
        player_moves_aldric(&mut campaign, &[(945.0, 945.0)]),
        Err("blocked_by_wall"),
        "the door starts closed"
    );
    let open = Intent {
        client_intent_id: "open-crypt".into(),
        kind: Some(intent::Kind::SetDoor(SetDoorIntent {
            scene_id: "scene-demo".into(),
            wall_id: "wall-crypt-door".into(),
            open: true,
        })),
    };
    send(&mut campaign, "mock-gm", open)
        .unwrap_or_else(|e| panic!("opening the door was refused: {e:?}"));
    assert_eq!(
        player_moves_aldric(&mut campaign, &[(945.0, 945.0)]),
        Ok(())
    );
    assert_eq!(aldric_at(&campaign), (945.0, 945.0));
}

/// Fixed dice: a d-N die shows `value % N + 1`.
struct FixedRolls(Vec<u64>, usize);

impl Rng for FixedRolls {
    fn next_u64(&mut self) -> u64 {
        let v = self.0[self.1 % self.0.len()];
        self.1 += 1;
        v
    }
}

impl RollSource for FixedRolls {
    fn take_failure(&mut self) -> bool {
        false
    }
}

/// Mordecai casts Hold Person on the Hollowvale Hexer with the d20 showing
/// `face`; returns the applied effects and the Hexer's resulting conditions.
fn hold_person(face: u64) -> (Vec<String>, Vec<String>) {
    let mut campaign = Campaign::from_snapshot(seed());
    let intent = Intent {
        client_intent_id: "hold".into(),
        kind: Some(intent::Kind::UseAbility(UseAbilityIntent {
            source_token_id: "token-mordecai".into(),
            ability_id: "spell-hold-person".into(),
            target_token_ids: vec!["token-hexer".into()],
            ..Default::default()
        })),
    };
    let events = campaign
        .apply(
            "mock-player",
            intent,
            0,
            &mut FixedRolls(vec![face - 1], 0),
            &mut SequentialIds::new(),
        )
        .unwrap_or_else(|e| panic!("Hold Person was refused: {e:?}"));
    let applied = events
        .iter()
        .find_map(|e| match e.kind.as_ref() {
            Some(event::Kind::ResolutionUpdated(u)) => u.resolution.as_ref(),
            _ => None,
        })
        .expect("a resolution event")
        .outcomes
        .iter()
        .flat_map(|o| o.effects_applied.clone())
        .collect();
    let conditions = token(&campaign_snapshot(&campaign), "token-hexer")
        .conditions
        .clone();
    (applied, conditions)
}

fn campaign_snapshot(c: &Campaign) -> Snapshot {
    Snapshot {
        tokens: c.tokens.clone(),
        creatures: c.creatures.clone(),
        ..Default::default()
    }
}

#[test]
fn hold_person_paralyzes_a_target_that_fails_its_save() {
    // Natural 1 against Wisdom DC 13: the save fails.
    let (applied, conditions) = hold_person(1);
    assert_eq!(applied, ["paralyzed"]);
    assert_eq!(conditions, ["paralyzed"]);
}

#[test]
fn hold_person_does_nothing_to_a_target_that_makes_its_save() {
    // Natural 20: the save succeeds whatever the target's modifier.
    let (applied, conditions) = hold_person(20);
    assert!(applied.is_empty());
    assert!(conditions.is_empty());
}

/// The real engine on the demo seed's spell levels and target limits
/// (#210, ADR 0020).
fn cast(source: &str, ability: &str, targets: &[&str]) -> Intent {
    Intent {
        client_intent_id: format!("cast-{ability}"),
        kind: Some(intent::Kind::UseAbility(UseAbilityIntent {
            source_token_id: source.into(),
            ability_id: ability.into(),
            target_token_ids: targets.iter().map(|t| t.to_string()).collect(),
            ..Default::default()
        })),
    }
}

/// The player who controls `source` casts; returns the events.
fn cast_ok(campaign: &mut Campaign, source: &str, ability: &str, targets: &[&str]) -> Vec<Event> {
    let player = player_for(&token(&campaign_snapshot(campaign), source).creature_id);
    campaign
        .apply(
            player,
            cast(source, ability, targets),
            0,
            &mut FixedRolls(vec![0], 0),
            &mut SequentialIds::new(),
        )
        .unwrap_or_else(|e| panic!("{ability} was refused: {e:?}"))
}

/// The cast is refused with `code`: no die rolled, no token or creature
/// changed (so no slot spent).
fn refused(campaign: &mut Campaign, source: &str, ability: &str, targets: &[&str], code: &str) {
    let player = player_for(&token(&campaign_snapshot(campaign), source).creature_id);
    let before = campaign_snapshot(campaign);
    let mut rolls = FixedRolls(vec![0], 0);
    let r = campaign
        .apply(
            player,
            cast(source, ability, targets),
            0,
            &mut rolls,
            &mut SequentialIds::new(),
        )
        .expect_err("expected a refusal");
    assert_eq!(r.code, code, "{}", r.message);
    assert_eq!(rolls.1, 0, "{code}: a die was rolled");
    assert_eq!(campaign_snapshot(campaign), before, "{code}: state changed");
}

fn slot(campaign: &Campaign, token_id: &str, key: &str) -> i32 {
    token(&campaign_snapshot(campaign), token_id)
        .resources
        .iter()
        .find(|r| r.key == key)
        .unwrap_or_else(|| panic!("{token_id} has no {key}"))
        .current
}

fn outcomes(events: &[Event]) -> usize {
    events
        .iter()
        .find_map(|e| match e.kind.as_ref() {
            Some(event::Kind::ResolutionUpdated(u)) => u.resolution.as_ref(),
            _ => None,
        })
        .expect("a resolution event")
        .outcomes
        .len()
}

#[test]
fn hold_person_on_two_targets_is_refused() {
    let mut campaign = Campaign::from_snapshot(seed());
    refused(
        &mut campaign,
        "token-mordecai",
        "spell-hold-person",
        &["token-hexer", "token-cinderkite-1"],
        "over_target_limit",
    );
    assert_eq!(slot(&campaign, "token-mordecai", "pact_slot_2"), 2);
}

#[test]
fn hold_person_on_one_target_spends_a_pact_slot() {
    let mut campaign = Campaign::from_snapshot(seed());
    let events = cast_ok(
        &mut campaign,
        "token-mordecai",
        "spell-hold-person",
        &["token-hexer"],
    );
    assert_eq!(outcomes(&events), 1);
    assert_eq!(slot(&campaign, "token-mordecai", "pact_slot_2"), 1);
}

#[test]
fn charm_person_from_a_2nd_level_pact_slot_takes_two_targets_not_three() {
    let mut campaign = Campaign::from_snapshot(seed());
    refused(
        &mut campaign,
        "token-mordecai",
        "spell-charm-person",
        &["token-hexer", "token-cinderkite-1", "token-cinderkite-2"],
        "over_target_limit",
    );
    let events = cast_ok(
        &mut campaign,
        "token-mordecai",
        "spell-charm-person",
        &["token-hexer", "token-cinderkite-1"],
    );
    assert_eq!(outcomes(&events), 2);
    assert_eq!(slot(&campaign, "token-mordecai", "pact_slot_2"), 1);
}

#[test]
fn magic_missile_on_three_targets_is_refused() {
    let mut campaign = Campaign::from_snapshot(seed());
    refused(
        &mut campaign,
        "token-borin",
        "spell-magic-missile",
        &["token-hexer", "token-cinderkite-1", "token-cinderkite-2"],
        "over_target_limit",
    );
    assert_eq!(slot(&campaign, "token-borin", "spell_slot_1"), 2);
}

#[test]
fn magic_missile_with_no_1st_level_slot_left_is_refused() {
    let mut campaign = Campaign::from_snapshot(seed());
    for _ in 0..2 {
        cast_ok(
            &mut campaign,
            "token-borin",
            "spell-magic-missile",
            &["token-hexer"],
        );
    }
    assert_eq!(slot(&campaign, "token-borin", "spell_slot_1"), 0);
    refused(
        &mut campaign,
        "token-borin",
        "spell-magic-missile",
        &["token-hexer"],
        "bad_slot_level",
    );
}
