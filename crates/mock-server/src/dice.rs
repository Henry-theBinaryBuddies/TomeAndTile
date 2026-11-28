//! Dice notation parsing and rolling for the mock server.
//!
//! The grammar and the way a roll is made follow `tt_rules::dice` (the mock
//! may not depend on that crate, so this is its own small copy): terms joined
//! by `+` and `-`, each a constant or `NdM` with an optional `khK` or `klK`,
//! `N` left out meaning 1. Parse errors carry the same `dice_*` codes.
//!
//! The random source here is NOT suitable for the real server. It is a tiny
//! non-cryptographic generator seeded from the clock, chosen only so the mock
//! needs no extra dependency. The real server must roll with a proper source
//! (ADR 0006).

use std::time::{SystemTime, UNIX_EPOCH};

use tt_contracts::v1::{Die, Modifier, RollMode, RollPurpose, RollResult, RollVisibility};

/// A source of random numbers. Tests inject a fixed seed.
pub trait Rng {
    fn next_u64(&mut self) -> u64;
}

/// xorshift64*: tiny, fast, and predictable. Mock use only.
pub struct XorShift64Star {
    state: u64,
}

impl XorShift64Star {
    /// A zero seed is replaced, since xorshift cannot leave the zero state.
    pub fn new(seed: u64) -> Self {
        Self {
            state: if seed == 0 {
                0x9E37_79B9_7F4A_7C15
            } else {
                seed
            },
        }
    }

    pub fn from_clock() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(1);
        Self::new(nanos)
    }
}

impl Rng for XorShift64Star {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
}

/// Allowed die sizes.
pub const ALLOWED_SIDES: [u32; 9] = [2, 3, 4, 6, 8, 10, 12, 20, 100];
/// Most dice (before any keep rule) in one expression.
pub const MAX_DICE: u32 = 100;
/// Most terms in one expression.
pub const MAX_TERMS: usize = 16;
/// Largest absolute value of a constant term.
pub const MAX_CONSTANT: i32 = 100_000;
/// Longest accepted input, in bytes.
pub const MAX_INPUT_LEN: usize = 1_000;

/// Why a dice expression was refused; [`ParseError::code`] is the rejection
/// code, the same strings as `tt_rules::dice::ParseError::code`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseError {
    Empty,
    Syntax,
    BadSides,
    BadCount,
    TooManyDice,
    TooManyTerms,
    BadKeep,
    NumberTooLarge,
    TooLong,
}

impl ParseError {
    pub fn code(&self) -> &'static str {
        match self {
            ParseError::Empty => "dice_empty",
            ParseError::Syntax => "dice_syntax",
            ParseError::BadSides => "dice_bad_sides",
            ParseError::BadCount => "dice_bad_count",
            ParseError::TooManyDice => "dice_too_many_dice",
            ParseError::TooManyTerms => "dice_too_many_terms",
            ParseError::BadKeep => "dice_bad_keep",
            ParseError::NumberTooLarge => "dice_number_too_large",
            ParseError::TooLong => "dice_too_long",
        }
    }

    pub fn message(&self) -> String {
        match self {
            ParseError::Empty => "the dice expression is empty".into(),
            ParseError::Syntax => "unexpected input in dice expression".into(),
            ParseError::BadSides => "die size must be one of 2, 3, 4, 6, 8, 10, 12, 20, 100".into(),
            ParseError::BadCount => "a dice term needs at least one die".into(),
            ParseError::TooManyDice => format!("at most {MAX_DICE} dice are allowed"),
            ParseError::TooManyTerms => format!("at most {MAX_TERMS} terms are allowed"),
            ParseError::BadKeep => "keep count must be between 1 and the dice count".into(),
            ParseError::NumberTooLarge => "a number in the expression is too large".into(),
            ParseError::TooLong => {
                format!("the dice expression is longer than {MAX_INPUT_LEN} bytes")
            }
        }
    }
}

/// Keep the K highest or K lowest dice of a term.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    Highest(u32),
    Lowest(u32),
}

impl Keep {
    fn count(self) -> u32 {
        match self {
            Keep::Highest(k) | Keep::Lowest(k) => k,
        }
    }
}

/// One signed term of an expression.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Term {
    Dice {
        negative: bool,
        count: u32,
        sides: u32,
        keep: Option<Keep>,
    },
    Constant(i32),
}

/// A parsed dice expression: signed terms in the order written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notation {
    terms: Vec<Term>,
}

struct Parser {
    toks: Vec<u8>,
    i: usize,
}

impl Parser {
    fn peek(&self) -> Option<u8> {
        self.toks.get(self.i).copied()
    }

    fn number(&mut self) -> Result<u32, ParseError> {
        if !self.peek().is_some_and(|b| b.is_ascii_digit()) {
            return Err(ParseError::Syntax);
        }
        let mut value: u64 = 0;
        let mut too_large = false;
        while let Some(b) = self.peek().filter(u8::is_ascii_digit) {
            value = value * 10 + u64::from(b - b'0');
            if value > 1_000_000_000 {
                too_large = true;
                value = 1_000_000_001;
            }
            self.i += 1;
        }
        if too_large {
            return Err(ParseError::NumberTooLarge);
        }
        Ok(value as u32)
    }

    /// One term, its sign already consumed.
    fn term(&mut self, negative: bool) -> Result<Term, ParseError> {
        let count = if self.peek() == Some(b'd') {
            1
        } else {
            let n = self.number()?;
            if self.peek() != Some(b'd') {
                if n > MAX_CONSTANT as u32 {
                    return Err(ParseError::NumberTooLarge);
                }
                let v = n as i32;
                return Ok(Term::Constant(if negative { -v } else { v }));
            }
            n
        };
        if count == 0 {
            return Err(ParseError::BadCount);
        }
        if count > MAX_DICE {
            return Err(ParseError::TooManyDice);
        }
        self.i += 1; // the 'd'
        let sides = self.number()?;
        if !ALLOWED_SIDES.contains(&sides) {
            return Err(ParseError::BadSides);
        }
        let keep = if self.peek() == Some(b'k') {
            self.i += 1;
            let highest = match self.peek() {
                Some(b'h') => true,
                Some(b'l') => false,
                _ => return Err(ParseError::Syntax),
            };
            self.i += 1;
            let k = self.number()?;
            if k < 1 || k > count {
                return Err(ParseError::BadKeep);
            }
            Some(if highest {
                Keep::Highest(k)
            } else {
                Keep::Lowest(k)
            })
        } else {
            None
        };
        Ok(Term::Dice {
            negative,
            count,
            sides,
            keep,
        })
    }
}

/// Parse dice notation; whitespace is allowed anywhere and case is ignored.
pub fn parse_notation(text: &str) -> Result<Notation, ParseError> {
    if text.len() > MAX_INPUT_LEN {
        return Err(ParseError::TooLong);
    }
    let mut toks = Vec::new();
    for b in text.bytes() {
        if !b.is_ascii() {
            return Err(ParseError::Syntax);
        }
        if !b.is_ascii_whitespace() {
            toks.push(b.to_ascii_lowercase());
        }
    }
    if toks.is_empty() {
        return Err(ParseError::Empty);
    }
    let mut p = Parser { toks, i: 0 };
    let mut terms: Vec<Term> = Vec::new();
    let mut total_dice: u32 = 0;
    let mut negative = false;
    if p.peek() == Some(b'-') {
        negative = true;
        p.i += 1;
    }
    loop {
        let term = p.term(negative)?;
        if let Term::Dice { count, .. } = term {
            total_dice += count;
            if total_dice > MAX_DICE {
                return Err(ParseError::TooManyDice);
            }
        }
        terms.push(term);
        if terms.len() > MAX_TERMS {
            return Err(ParseError::TooManyTerms);
        }
        match p.peek() {
            None => break,
            Some(b'+') => negative = false,
            Some(b'-') => negative = true,
            Some(_) => return Err(ParseError::Syntax),
        }
        p.i += 1;
    }
    Ok(Notation { terms })
}

impl Notation {
    /// Canonical text: no whitespace, lowercase, explicit dice count, terms in
    /// written order (`d20` becomes `1d20`).
    pub fn canonical(&self) -> String {
        let mut out = String::new();
        for (i, term) in self.terms.iter().enumerate() {
            let (negative, body) = match *term {
                Term::Constant(v) => (v < 0, v.unsigned_abs().to_string()),
                Term::Dice {
                    negative,
                    count,
                    sides,
                    keep,
                } => {
                    let mut s = format!("{count}d{sides}");
                    match keep {
                        Some(Keep::Highest(k)) => s.push_str(&format!("kh{k}")),
                        Some(Keep::Lowest(k)) => s.push_str(&format!("kl{k}")),
                        None => {}
                    }
                    (negative, s)
                }
            };
            if negative {
                out.push('-');
            } else if i > 0 {
                out.push('+');
            }
            out.push_str(&body);
        }
        out
    }

    /// The expression for a single d20 plus `bonus`, as an attack roll
    /// (`1d20+0` for no bonus, as the real server writes it).
    pub fn attack(bonus: i32) -> Self {
        Self {
            terms: vec![
                Term::Dice {
                    negative: false,
                    count: 1,
                    sides: 20,
                    keep: None,
                },
                Term::Constant(bonus),
            ],
        }
    }

    /// A d20 plus `bonus` written the way the real server writes an
    /// initiative roll: `1d20` for 0, else `1d20+2` or `1d20-1`.
    pub fn initiative(bonus: i32) -> Self {
        let mut n = Self::attack(bonus);
        if bonus == 0 {
            n.terms.pop();
        }
        n
    }

    /// The critical-hit form: every dice count (and keep count) doubled,
    /// constants untouched. `None` when that would exceed the dice limit.
    pub fn doubled_dice(&self) -> Option<Self> {
        let mut total: u32 = 0;
        let mut terms = Vec::with_capacity(self.terms.len());
        for term in &self.terms {
            terms.push(match *term {
                Term::Constant(v) => Term::Constant(v),
                Term::Dice {
                    negative,
                    count,
                    sides,
                    keep,
                } => {
                    total += count * 2;
                    if total > MAX_DICE {
                        return None;
                    }
                    Term::Dice {
                        negative,
                        count: count * 2,
                        sides,
                        keep: keep.map(|k| match k {
                            Keep::Highest(n) => Keep::Highest(n * 2),
                            Keep::Lowest(n) => Keep::Lowest(n * 2),
                        }),
                    }
                }
            });
        }
        Some(Self { terms })
    }

    /// Exactly one dice term, a positive `1d20` with no keep (constants
    /// allowed). Only these honour advantage and can be critical or fumble.
    fn is_d20_test(&self) -> bool {
        let mut dice = self.terms.iter().filter(|t| matches!(t, Term::Dice { .. }));
        let first = dice.next();
        dice.next().is_none()
            && matches!(
                first,
                Some(Term::Dice {
                    negative: false,
                    count: 1,
                    sides: 20,
                    keep: None,
                })
            )
    }
}

/// Roll one die uniformly on `1..=sides`, by rejection sampling like the real
/// server, so one random source gives both the same dice.
fn roll_die(rng: &mut dyn Rng, sides: u32) -> u32 {
    if sides <= 1 {
        return 1;
    }
    let s = u64::from(sides);
    let rem = (u64::MAX % s + 1) % s;
    let max_accepted = u64::MAX - rem;
    loop {
        let x = rng.next_u64();
        if x <= max_accepted {
            return (x % s) as u32 + 1;
        }
    }
}

/// Mark all but the kept dice (one term's dice) as dropped; ties keep the
/// earlier-rolled die.
fn apply_keep(dice: &mut [Die], keep: Keep) {
    let mut order: Vec<usize> = (0..dice.len()).collect();
    match keep {
        Keep::Highest(_) => {
            order.sort_by(|&a, &b| dice[b].value.cmp(&dice[a].value).then(a.cmp(&b)))
        }
        Keep::Lowest(_) => {
            order.sort_by(|&a, &b| dice[a].value.cmp(&dice[b].value).then(a.cmp(&b)))
        }
    }
    for &i in order.iter().skip(keep.count() as usize) {
        dice[i].dropped = true;
    }
}

/// Roll `notation` into a full `RollResult`, always PUBLIC. Advantage and
/// disadvantage apply only to a single d20 (the second die is the dropped one
/// on a tie); otherwise the mode is reported as NORMAL. A natural 20 or 1 is a
/// critical or fumble only on such a d20. Every constant term is listed as a
/// modifier with the source `modifier`.
pub fn roll(
    rng: &mut dyn Rng,
    notation: &Notation,
    requested: RollMode,
    roll_id: String,
    roller_user_id: &str,
    label: String,
) -> RollResult {
    let d20 = notation.is_d20_test();
    let mode = match requested {
        RollMode::Advantage | RollMode::Disadvantage if d20 => requested,
        _ => RollMode::Normal,
    };
    let two_d20 = d20 && mode != RollMode::Normal;
    let mut dice: Vec<Die> = Vec::new();
    let mut modifiers: Vec<Modifier> = Vec::new();
    let mut total: i32 = 0;
    for term in &notation.terms {
        match *term {
            Term::Constant(v) => {
                total = total.saturating_add(v);
                modifiers.push(Modifier {
                    source: "modifier".to_string(),
                    value: v,
                });
            }
            Term::Dice {
                negative,
                count,
                sides,
                keep,
            } => {
                let start = dice.len();
                let n = if two_d20 { 2 } else { count };
                for _ in 0..n {
                    dice.push(Die {
                        sides,
                        value: roll_die(rng, sides),
                        dropped: false,
                    });
                }
                if two_d20 {
                    let (first, second) = (dice[start].value, dice[start + 1].value);
                    let keep_first = if mode == RollMode::Advantage {
                        first >= second
                    } else {
                        first <= second
                    };
                    dice[start + usize::from(keep_first)].dropped = true;
                } else if let Some(k) = keep {
                    apply_keep(&mut dice[start..], k);
                }
                let sum: i32 = dice[start..]
                    .iter()
                    .filter(|d| !d.dropped)
                    .fold(0_i32, |acc, d| acc.saturating_add(d.value as i32));
                total = total.saturating_add(if negative { -sum } else { sum });
            }
        }
    }
    let kept_d20 = if d20 {
        dice.iter().find(|d| !d.dropped).map(|d| d.value)
    } else {
        None
    };
    RollResult {
        roll_id,
        notation: notation.canonical(),
        purpose: RollPurpose::Freeform as i32,
        mode: mode as i32,
        dice,
        modifiers,
        total,
        critical: kept_d20 == Some(20),
        fumble: kept_d20 == Some(1),
        visibility: RollVisibility::Public as i32,
        roller_user_id: roller_user_id.to_string(),
        roller_creature_id: String::new(),
        label,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canon(text: &str) -> String {
        parse_notation(text)
            .unwrap_or_else(|e| panic!("{text:?} should parse: {e:?}"))
            .canonical()
    }

    /// Plays back values; a die shows `value % sides + 1`.
    struct Script(Vec<u64>, usize);

    impl Rng for Script {
        fn next_u64(&mut self) -> u64 {
            let v = self.0[self.1 % self.0.len()];
            self.1 += 1;
            v
        }
    }

    fn rolled(text: &str, mode: RollMode, script: &[u64]) -> RollResult {
        roll(
            &mut Script(script.to_vec(), 0),
            &parse_notation(text).unwrap(),
            mode,
            "r".into(),
            "u",
            String::new(),
        )
    }

    #[test]
    fn parses_the_real_servers_forms() {
        for (input, canonical) in [
            ("1d20", "1d20"),
            ("d20+5", "1d20+5"),
            ("2d6+3", "2d6+3"),
            ("2d6 + 1d4 + 3", "2d6+1d4+3"),
            ("1d8-1", "1d8-1"),
            ("2d20kh1+5", "2d20kh1+5"),
            ("4d6kl3", "4d6kl3"),
            ("4D6KH3", "4d6kh3"),
            ("7", "7"),
            ("1d10 - 1d4", "1d10-1d4"),
            ("-1d4+2", "-1d4+2"),
            ("-3", "-3"),
            (" 2 D 6 K H 1 ", "2d6kh1"),
            ("D100", "1d100"),
            ("1d3+1d2", "1d3+1d2"),
            ("1d4+0", "1d4+0"),
            ("100d100", "100d100"),
        ] {
            assert_eq!(canon(input), canonical, "{input:?}");
            assert_eq!(canon(canonical), canonical, "round trip of {input:?}");
        }
    }

    #[test]
    fn refuses_what_the_real_server_refuses_with_its_codes() {
        let code = |t: &str| parse_notation(t).unwrap_err().code();
        assert_eq!(code(""), "dice_empty");
        assert_eq!(code("   "), "dice_empty");
        assert_eq!(code("banana"), "dice_syntax");
        assert_eq!(code("1d"), "dice_syntax");
        assert_eq!(code("1d20+"), "dice_syntax");
        assert_eq!(code("1d20++1"), "dice_syntax");
        assert_eq!(code("1d20*2"), "dice_syntax");
        assert_eq!(code("1d6x"), "dice_syntax");
        // Whitespace is dropped first: "1d6 3" is a d63.
        assert_eq!(code("1d6 3"), "dice_bad_sides");
        assert_eq!(code("1d7"), "dice_bad_sides");
        assert_eq!(code("0d6"), "dice_bad_count");
        assert_eq!(code("101d6"), "dice_too_many_dice");
        assert_eq!(code("60d6+60d6"), "dice_too_many_dice");
        assert_eq!(code(&["1d4"; 17].join("+")), "dice_too_many_terms");
        assert_eq!(code("4d6kh5"), "dice_bad_keep");
        assert_eq!(code("4d6kh0"), "dice_bad_keep");
        assert_eq!(code("4d6kx1"), "dice_syntax");
        assert_eq!(code("1d20+99999999999"), "dice_number_too_large");
        assert_eq!(code("1d20+100001"), "dice_number_too_large");
        assert_eq!(code(&"1".repeat(1001)), "dice_too_long");
    }

    #[test]
    fn attack_initiative_and_doubled_forms() {
        assert_eq!(Notation::attack(5).canonical(), "1d20+5");
        assert_eq!(Notation::attack(-1).canonical(), "1d20-1");
        assert_eq!(Notation::attack(0).canonical(), "1d20+0");
        assert_eq!(Notation::initiative(0).canonical(), "1d20");
        assert_eq!(Notation::initiative(2).canonical(), "1d20+2");
        let dmg = parse_notation("1d8+3").unwrap();
        assert_eq!(dmg.doubled_dice().unwrap().canonical(), "2d8+3");
        let kept = parse_notation("4d6kh3+1d4").unwrap();
        assert_eq!(kept.doubled_dice().unwrap().canonical(), "8d6kh6+2d4");
        assert_eq!(parse_notation("51d6").unwrap().doubled_dice(), None);
        assert!(parse_notation("50d6").unwrap().doubled_dice().is_some());
    }

    #[test]
    fn keep_highest_drops_the_lowest_and_ties_keep_the_earlier_die() {
        // Faces 2, 5, 5, 1: keep the three highest, drop the 1.
        let r = rolled("4d6kh3", RollMode::Normal, &[1, 4, 4, 0]);
        let shown: Vec<(u32, bool)> = r.dice.iter().map(|d| (d.value, d.dropped)).collect();
        assert_eq!(shown, [(2, false), (5, false), (5, false), (1, true)]);
        assert_eq!(r.total, 12);
        assert!(r.modifiers.is_empty());
        // Keep lowest two of 2, 2, 5: the 5 goes.
        let r = rolled("3d6kl2", RollMode::Normal, &[1, 1, 4]);
        let shown: Vec<bool> = r.dice.iter().map(|d| d.dropped).collect();
        assert_eq!(shown, [false, false, true]);
        assert_eq!(r.total, 4);
        // Keep the single highest of 3, 3: the later 3 is the tie loser.
        let r = rolled("2d6kh1", RollMode::Normal, &[2, 2]);
        let shown: Vec<bool> = r.dice.iter().map(|d| d.dropped).collect();
        assert_eq!(shown, [false, true]);
    }

    #[test]
    fn mixed_dice_and_constants_sum_with_signs_and_list_constants_as_modifiers() {
        // d20 shows 20, d4 shows 4: 20 + 4 + 2.
        let r = rolled("1d20+1d4+2", RollMode::Normal, &[19, 3]);
        assert_eq!(r.total, 26);
        assert_eq!(r.dice.len(), 2);
        assert_eq!(r.modifiers.len(), 1);
        let m = &r.modifiers[0];
        assert_eq!((m.source.as_str(), m.value), ("modifier", 2));
        // Two dice terms: not a d20 test, so no critical.
        assert!(!r.critical && !r.fumble);
        let r = rolled("1d10-1d4", RollMode::Normal, &[9, 3]);
        assert_eq!(r.total, 6);
    }

    #[test]
    fn only_a_single_d20_honours_advantage_and_crits() {
        let r = rolled("d20+5", RollMode::Normal, &[19]);
        assert!(r.critical && !r.fumble);
        assert_eq!(r.total, 25);
        let r = rolled("2d20kh1", RollMode::Advantage, &[19, 0]);
        assert_eq!(r.mode, RollMode::Normal as i32);
        assert_eq!(r.dice.len(), 2);
        assert!(!r.critical);
        // Advantage: two d20s, the lower one dropped.
        let r = rolled("1d20+3", RollMode::Advantage, &[4, 9]);
        assert_eq!(r.mode, RollMode::Advantage as i32);
        let shown: Vec<(u32, bool)> = r.dice.iter().map(|d| (d.value, d.dropped)).collect();
        assert_eq!(shown, [(5, true), (10, false)]);
        // A tie drops the second die.
        let r = rolled("1d20", RollMode::Disadvantage, &[5, 5]);
        let shown: Vec<bool> = r.dice.iter().map(|d| d.dropped).collect();
        assert_eq!(shown, [false, true]);
    }

    #[test]
    fn rng_is_deterministic_and_never_stuck_at_zero() {
        let mut a = XorShift64Star::new(7);
        let mut b = XorShift64Star::new(7);
        assert_eq!(a.next_u64(), b.next_u64());
        let mut z = XorShift64Star::new(0);
        assert_ne!(z.next_u64(), 0);
    }

    #[test]
    fn dice_stay_in_range() {
        let mut rng = XorShift64Star::new(42);
        let notation = parse_notation("100d100").unwrap();
        let result = roll(
            &mut rng,
            &notation,
            RollMode::Normal,
            "r".into(),
            "u",
            String::new(),
        );
        assert_eq!(result.dice.len(), 100);
        assert!(result.dice.iter().all(|d| (1..=100).contains(&d.value)));
        assert_eq!(
            result.total,
            result.dice.iter().map(|d| d.value as i32).sum::<i32>()
        );
    }
}
