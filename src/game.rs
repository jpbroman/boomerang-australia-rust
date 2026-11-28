//! Game engine: drafting, scoring, regional bonuses and final ranking.

use std::fmt::Write as FmtWrite;
use std::io::Write as IoWrite;

use crate::deck::{
    ACTIVITIES, ANIMALS, COLLECTIONS, COLLECTION_POINTS, DECK, PAIR_POINTS, REGIONS,
};
use crate::rng::{self, Mt19937};

/// A null answer requests an update; returning false hands control to a bot.
pub trait Exchange {
    fn send(&mut self, message: &str, answer: Option<&mut String>) -> bool;
}

impl<F> Exchange for F
where
    F: FnMut(&str, Option<&mut String>) -> bool,
{
    fn send(&mut self, message: &str, answer: Option<&mut String>) -> bool {
        self(message, answer)
    }
}

type Cards = Vec<usize>;
type Points = [i32; 6];

const CATEGORIES: [&str; 6] = [
    "Throw and catch",
    "Tourist sites",
    "Collections",
    "Animals",
    "Activities",
    "Region bonus",
];
const ACTIVITY_POINTS: [i32; 7] = [0, 0, 2, 4, 7, 10, 15];

struct Player {
    exchange: Option<Box<dyn Exchange>>,
    replaced: bool,
    hand: Cards,
    draft: Cards,
    visited: [bool; 28],
    completed: [bool; 7],
    used: [bool; 5],
    totals: Points,
}

impl Player {
    fn new(exchange: Option<Box<dyn Exchange>>) -> Self {
        Self {
            exchange,
            replaced: false,
            hand: Vec::new(),
            draft: Vec::new(),
            visited: [false; 28],
            completed: [false; 7],
            used: [false; 5],
            totals: [0; 6],
        }
    }
}

pub fn trim(input: &str) -> String {
    input
        .trim_matches(|c| matches!(c, ' ' | '\t' | '\r' | '\n'))
        .to_owned()
}

pub fn number(input: &str) -> i32 {
    let value = trim(input);
    let value = value.strip_prefix('+').unwrap_or(&value);
    let bytes = value.as_bytes();
    if bytes.is_empty() || !bytes[0].is_ascii_digit() {
        return -1;
    }
    if !bytes.iter().all(|byte| byte.is_ascii_digit()) {
        return -1;
    }
    value.parse().unwrap_or(-1)
}

fn total(points: &Points) -> i32 {
    points.iter().sum()
}

fn player_name(id: usize) -> String {
    format!("Player {}", id)
}

fn show_cards(out: &mut String, cards: &[usize], start: usize) {
    for &id in &cards[start..] {
        let card = &DECK[id];
        writeln!(
            out,
            "  [{}] {} ({}), {} | {} | {} | {}",
            card.site,
            card.name,
            card.number,
            REGIONS[card.region],
            COLLECTIONS[card.collection],
            ANIMALS[card.animal],
            ACTIVITIES[card.activity]
        )
        .expect("writing to a String cannot fail");
    }
}

fn contact(player: &mut Player, message: &str, answer: Option<&mut String>) -> bool {
    let connected = match player.exchange.as_mut() {
        Some(exchange) => exchange.send(message, answer),
        None => return false,
    };
    if !connected {
        player.exchange = None;
        player.replaced = true;
    }
    connected
}

fn publish(players: &mut [Player], log: &mut dyn IoWrite, message: &str) {
    for index in 0..players.len() {
        if std::mem::replace(&mut players[index].replaced, false) {
            let notice = format!("{} disconnected. A bot takes over.\n", player_name(index));
            let _ = log.write_all(notice.as_bytes());
            for player in players.iter_mut() {
                contact(player, &notice, None);
            }
        }
    }
    for player in players.iter_mut() {
        contact(player, message, None);
    }
}

fn draft_card(player: &mut Player, is_throw: bool, rng: &mut Mt19937) {
    let mut prompt = if is_throw {
        "\nChoose your hidden Throw card.\n".to_owned()
    } else {
        "\nChoose a card to draft.\n".to_owned()
    };
    show_cards(&mut prompt, &player.hand, 0);
    prompt.push_str("Type a card letter or symbol: ");

    let mut question = prompt.clone();
    let mut answer = String::new();
    let mut chosen = None;
    while contact(player, &question, Some(&mut answer)) {
        let answer = trim(&answer);
        if answer.chars().count() == 1 {
            let site = answer.chars().next().unwrap().to_ascii_uppercase();
            if let Some(position) = player.hand.iter().position(|&id| DECK[id].site == site) {
                chosen = Some(position);
                break;
            }
        }
        question = format!("That card is not in your hand. {}", prompt);
    }

    let position = chosen.unwrap_or_else(|| rng::uniform(rng, player.hand.len() as u32) as usize);
    let card = player.hand.remove(position);
    player.draft.push(card);
}

fn score_activity(player: &mut Player, options: &[(usize, i32)]) -> i32 {
    if options.is_empty() {
        return 0;
    }
    let mut best = 0;
    for index in 1..options.len() {
        if options[index].1 > options[best].1 {
            best = index;
        }
    }
    let mut choice = if options[best].1 > 0 { best + 1 } else { 0 };

    let mut prompt = String::from(
        "\nChoose one activity to score. Each activity can be scored once per game.\n  0) Skip\n",
    );
    for (index, (activity, points)) in options.iter().enumerate() {
        writeln!(
            prompt,
            "  {}) {}, {} points",
            index + 1,
            ACTIVITIES[*activity],
            points
        )
        .expect("writing to a String cannot fail");
    }
    prompt.push_str("Type a number: ");

    let mut question = prompt.clone();
    let mut answer = String::new();
    while contact(player, &question, Some(&mut answer)) {
        let parsed = number(&answer);
        if parsed >= 0 && parsed <= options.len() as i32 {
            choice = parsed as usize;
            break;
        }
        question = format!("That number is not one of the choices. {}", prompt);
    }

    if choice == 0 {
        return 0;
    }
    let (activity, points) = options[choice - 1];
    player.used[activity] = true;
    points
}

fn score(player: &mut Player) -> Points {
    let mut points = [0i32; 6];
    points[0] = (DECK[player.draft[0]].number - DECK[*player.draft.last().unwrap()].number).abs();

    let mut animal_counts = [0i32; 6];
    let mut activity_counts = [0i32; 5];
    let mut activity_order = Vec::new();
    for &id in &player.draft {
        let card = &DECK[id];
        if !player.visited[id] {
            points[1] += 1;
        }
        player.visited[id] = true;
        points[2] += COLLECTION_POINTS[card.collection];
        animal_counts[card.animal] += 1;
        if activity_counts[card.activity] == 0 && card.activity != 0 {
            activity_order.push(card.activity);
        }
        activity_counts[card.activity] += 1;
    }
    if points[2] <= 7 {
        points[2] *= 2;
    }
    for animal in 1..animal_counts.len() {
        points[3] += (animal_counts[animal] / 2) * PAIR_POINTS[animal];
    }

    let mut options = Vec::new();
    for activity in activity_order {
        if !player.used[activity] {
            let count = activity_counts[activity].min(6) as usize;
            options.push((activity, ACTIVITY_POINTS[count]));
        }
    }
    points[4] = score_activity(player, &options);
    points
}

fn score_round(players: &mut [Player], claimed: &mut [bool; 7], round: i32, log: &mut dyn IoWrite) {
    let mut claimed_this_round = *claimed;
    let mut results = format!("\nScores for round {}:\n", round);

    for index in 0..players.len() {
        let mut points = score(&mut players[index]);
        let player = &mut players[index];
        let mut completed = Vec::new();
        for (region, region_name) in REGIONS.iter().enumerate() {
            if player.completed[region] {
                continue;
            }
            let all_visited = (0..DECK.len())
                .filter(|&id| DECK[id].region == region)
                .all(|id| player.visited[id]);
            if all_visited {
                player.completed[region] = true;
                completed.push(*region_name);
                claimed_this_round[region] = true;
                if !claimed[region] {
                    points[5] += 3;
                }
            }
        }
        results.push_str(&format!("{} drafted:\n", player_name(index)));
        show_cards(&mut results, &player.draft, 0);
        for (category, value) in CATEGORIES.iter().zip(points.iter()) {
            writeln!(results, "  {}: {}", category, value)
                .expect("writing to a String cannot fail");
        }
        writeln!(results, "  Round total: {}", total(&points))
            .expect("writing to a String cannot fail");
        for region in completed {
            writeln!(results, "  Completed region: {}", region)
                .expect("writing to a String cannot fail");
        }
        for (slot, value) in player.totals.iter_mut().zip(points.iter()) {
            *slot += value;
        }
    }

    *claimed = claimed_this_round;
    let _ = log.write_all(results.as_bytes());
    publish(players, log, &results);
}

fn finish(players: &mut [Player], log: &mut dyn IoWrite) {
    let mut order: Vec<usize> = (0..players.len()).collect();
    let ranking_key = |id: usize| (total(&players[id].totals), players[id].totals[0]);
    order.sort_by(|&a, &b| ranking_key(b).cmp(&ranking_key(a)));

    let mut output = String::from("\n================ Final scores ================\n");
    let mut winners = String::new();
    let mut rank = 1usize;
    for (position, &id) in order.iter().enumerate() {
        if position > 0 && ranking_key(id) != ranking_key(order[position - 1]) {
            rank = position + 1;
        }
        if rank == 1 {
            if !winners.is_empty() {
                winners.push_str(" and ");
            }
            winners.push_str(&player_name(id));
        }
        writeln!(
            output,
            "{}. {}: {} points",
            rank,
            player_name(id),
            total(&players[id].totals)
        )
        .expect("writing to a String cannot fail");
        for (category, value) in CATEGORIES.iter().zip(players[id].totals.iter()) {
            writeln!(output, "     {}: {}", category, value)
                .expect("writing to a String cannot fail");
        }
    }
    writeln!(output, "\nThe winner is {}!", winners).expect("writing to a String cannot fail");
    let _ = log.write_all(output.as_bytes());
    publish(players, log, &output);
}

pub fn play(
    bots: usize,
    humans: Vec<Box<dyn Exchange>>,
    log: &mut dyn IoWrite,
    rng: &mut Mt19937,
) -> Result<(), String> {
    let total_players = humans.len() + bots;
    if bots > 4 || total_players < 2 || total_players > 4 {
        return Err("The game requires 2–4 players.".to_owned());
    }

    let mut players: Vec<Player> = humans
        .into_iter()
        .map(|exchange| Player::new(Some(exchange)))
        .chain((0..bots).map(|_| Player::new(None)))
        .collect();

    let start = format!(
        "Boomerang Australia starts: {} players, 4 rounds.\n",
        players.len()
    );
    let _ = log.write_all(start.as_bytes());
    publish(&mut players, log, &start);

    let mut claimed = [false; 7];
    for round in 1..=4 {
        let message = format!("\nRound {} started.\n", round);
        let _ = log.write_all(message.as_bytes());
        publish(&mut players, log, &message);

        let mut shuffled: Vec<usize> = (0..DECK.len()).collect();
        rng::shuffle(&mut shuffled, rng);
        for (index, player) in players.iter_mut().enumerate() {
            player.hand = shuffled[index * 7..(index + 1) * 7].to_vec();
            player.draft.clear();
        }

        for player in players.iter_mut() {
            draft_card(player, true, rng);
        }

        for step in 1..=5 {
            // Rotating hands forward passes every hand simultaneously.
            for index in (1..players.len()).rev() {
                let (previous, current) = players.split_at_mut(index);
                std::mem::swap(&mut current[0].hand, &mut previous[index - 1].hand);
            }
            let mut drafts = format!(
                "\nDrafted cards after step {} (Throw cards are hidden):\n",
                step
            );
            for (index, player) in players.iter_mut().enumerate() {
                draft_card(player, false, rng);
                drafts.push_str(&format!("{}:\n", player_name(index)));
                show_cards(&mut drafts, &player.draft, 1);
            }
            publish(&mut players, log, &drafts);
        }

        let mut throws = String::from("\nThe Throw cards are revealed:\n");
        for index in 0..players.len() {
            let passed = players[(index + 1) % players.len()].hand[0];
            players[index].draft.push(passed);
            throws.push_str(&format!("{}:\n", player_name(index)));
            show_cards(&mut throws, &players[index].draft[0..1], 0);
        }
        publish(&mut players, log, &throws);

        score_round(&mut players, &mut claimed, round, log);
    }

    finish(&mut players, log);
    Ok(())
}
