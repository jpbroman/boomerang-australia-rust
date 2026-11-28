use std::cell::RefCell;
use std::rc::Rc;

use boomerang_australia::deck::{DECK, REGIONS};
use boomerang_australia::game::{self, play, Exchange};
use boomerang_australia::protocol::{Prompt, PromptMode};
use boomerang_australia::rng::{self, Mt19937};

#[test]
fn trim_basic() {
    assert_eq!(game::trim("  abc  "), "abc");
    assert_eq!(game::trim(""), "");
    assert_eq!(game::trim("   "), "");
    assert_eq!(game::trim("\t\nx\r\n"), "x");
}

#[test]
fn number_basic() {
    assert_eq!(game::number("42"), 42);
    assert_eq!(game::number("  +7  "), 7);
    assert_eq!(game::number("abc"), -1);
    assert_eq!(game::number(""), -1);
    assert_eq!(game::number("12a"), -1);
    assert_eq!(game::number("+"), -1);
    assert_eq!(game::number("2147483648"), -1);
}

#[test]
fn deck_size_and_regions() {
    assert_eq!(DECK.len(), 28);
    for card in &DECK {
        assert!(card.region < REGIONS.len());
    }
}

#[test]
fn generator_matches_std_mt19937() {
    let mut random = Mt19937::new(12345);
    let values: Vec<u32> = (0..5).map(|_| random.next_u32()).collect();
    assert_eq!(
        values,
        [
            3_992_670_690,
            3_823_185_381,
            1_358_822_685,
            561_383_553,
            789_925_284
        ]
    );
}

#[test]
fn shuffle_matches_std_shuffle() {
    let mut random = Mt19937::new(12345);
    for _ in 0..5 {
        random.next_u32();
    }
    let mut cards: Vec<usize> = (0..28).collect();
    rng::shuffle(&mut cards, &mut random);
    assert_eq!(
        cards,
        [
            5, 0, 3, 6, 8, 23, 13, 16, 21, 25, 1, 10, 18, 11, 14, 17, 15, 26, 27, 20, 4, 19, 9, 2,
            7, 24, 22, 12
        ]
    );
}

#[test]
fn four_bots_complete() {
    let mut random = Mt19937::new(12345);
    let mut log = Vec::new();
    play(4, Vec::new(), &mut log, &mut random).unwrap();
    let output = String::from_utf8(log).unwrap();
    assert!(!output.is_empty());
    assert!(output.contains("winner"));
    assert!(output.contains("The winner is"));
}

struct FailingHuman;

impl Exchange for FailingHuman {
    fn send(&mut self, _message: &str, _answer: Option<&mut String>) -> bool {
        false
    }
}

#[test]
fn disconnected_human_is_replaced_by_bot() {
    let mut random = Mt19937::new(7);
    let mut log = Vec::new();
    play(3, vec![Box::new(FailingHuman)], &mut log, &mut random).unwrap();
    let output = String::from_utf8(log).unwrap();
    assert!(output.contains("Player 0 disconnected. A bot takes over."));
    assert!(output.contains("The winner is"));
}

#[test]
fn rejects_invalid_player_counts() {
    let mut random = Mt19937::new(1);
    let mut log = Vec::new();
    assert!(play(1, Vec::new(), &mut log, &mut random).is_err());
    assert!(play(5, Vec::new(), &mut log, &mut random).is_err());
}

#[derive(Default)]
struct Recorder {
    prompts: Vec<Prompt>,
}

struct RecorderHandle {
    inner: Rc<RefCell<Recorder>>,
}

impl Exchange for RecorderHandle {
    fn send(&mut self, _message: &str, _answer: Option<&mut String>) -> bool {
        true
    }

    fn ask(&mut self, prompt: &Prompt, _error: Option<&str>, answer: &mut String) -> bool {
        let mut recorder = self.inner.borrow_mut();
        recorder.prompts.push(prompt.clone());
        *answer = prompt
            .choices
            .first()
            .map(|choice| choice.id.clone())
            .unwrap_or_default();
        true
    }
}

#[test]
fn engine_emits_structured_prompts() {
    let recorder = Rc::new(RefCell::new(Recorder::default()));
    let mut random = Mt19937::new(3);
    let mut log = Vec::new();
    play(
        1,
        vec![Box::new(RecorderHandle {
            inner: Rc::clone(&recorder),
        })],
        &mut log,
        &mut random,
    )
    .unwrap();

    let borrowed = recorder.borrow();
    let prompts = &borrowed.prompts;
    assert!(!prompts.is_empty());
    assert!(prompts.iter().any(|prompt| prompt.mode == PromptMode::Cards));
    assert!(prompts.iter().any(|prompt| prompt.mode == PromptMode::Buttons));
    assert!(prompts.iter().all(|prompt| !prompt.choices.is_empty()));
}
