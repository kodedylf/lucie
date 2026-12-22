//! Finds a winning line from any position, so hints are always real progress.
//!
//! A best-first search over compact positions: it always explores the position
//! that looks closest to won, and never visits the same position twice.
//!
//! It looks no further than the current deal. The redeals are shuffled the
//! same way every time, so it could see the cards to come, but the player
//! cannot. Before the last deal it plays the deal out instead, leaving as many
//! cards home as it can, and then suggests the redeal.

use crate::game::{Card, FANS, Game, Move, Pile, Rules};
use std::collections::{BinaryHeap, HashSet};

#[derive(Clone, PartialEq, Debug)]
pub enum Outcome {
    /// The moves to play, in order.
    Solved(Vec<Move>),
    /// No win in this deal: the moves that play it out, ending with the redeal.
    Redeal(Vec<Move>),
    /// Every reachable position was tried, in the last deal.
    Impossible,
    /// Gave up after `LIMIT` positions.
    Unknown,
}

/// Positions to look at before giving up.
pub const LIMIT: usize = 400_000;

/// The cards still in play, fan after fan, bottom card first.
#[derive(Clone, Copy)]
struct Position {
    cards: [u8; 52],
    heights: [u8; FANS],
    home: [u8; 4],
    redeals: u8,
    merci: bool,
    /// The rank the foundations start with, and whether kings go on aces.
    base: u8,
    house: bool,
}

struct Node {
    position: Position,
    parent: u32,
    step: Option<Move>,
    depth: u32,
}

impl Position {
    fn new(game: &Game) -> Self {
        let mut p = Position {
            cards: [0; 52],
            heights: game.fans.each_ref().map(|f| f.len() as u8),
            home: std::array::from_fn(|s| game.foundations[s].len() as u8),
            redeals: game.redeals_left,
            merci: game.merci_available(),
            base: game.base,
            house: game.rules == Rules::House,
        };
        for (slot, card) in p.cards.iter_mut().zip(game.fans.iter().flatten()) {
            *slot = card.0;
        }
        p
    }

    fn total(&self) -> usize {
        self.heights.iter().map(|&h| h as usize).sum()
    }

    fn start(&self, fan: usize) -> usize {
        self.heights[..fan].iter().map(|&h| h as usize).sum()
    }

    fn fan(&self, fan: usize) -> &[u8] {
        let start = self.start(fan);
        &self.cards[start..start + self.heights[fan] as usize]
    }

    fn top(&self, fan: usize) -> Option<u8> {
        self.fan(fan).last().copied()
    }

    fn remove(&mut self, fan: usize, index: usize) -> u8 {
        let (at, total) = (self.start(fan) + index, self.total());
        let card = self.cards[at];
        self.cards.copy_within(at + 1..total, at);
        self.heights[fan] -= 1;
        card
    }

    fn push(&mut self, fan: usize, card: u8) {
        let (at, total) = (self.start(fan) + self.heights[fan] as usize, self.total());
        self.cards.copy_within(at..total, at + 1);
        self.cards[at] = card;
        self.heights[fan] += 1;
    }

    /// The same whichever order the fans are in, as that never matters.
    fn key(&self) -> u64 {
        let mix = |h: u64, v: u64| {
            let h = (h ^ v).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            h ^ (h >> 29)
        };
        let fans = (0..FANS)
            .map(|i| mix(self.fan(i).iter().fold(1, |h, &c| mix(h, c as u64 + 1)), 77))
            .fold(0u64, u64::wrapping_add);
        let flags = self.redeals as u64 * 2 + self.merci as u64;
        mix(mix(fans, flags), 5)
    }

    /// How far into its foundation a card comes, as `Game::order`.
    fn order(&self, card: u8) -> u8 {
        (card % 13 + 13 - self.base) % 13
    }

    fn fits_home(&self, card: u8) -> bool {
        self.home[card as usize / 13] == self.order(card)
    }

    /// Mirrors `Game::settle`.
    fn settle(&mut self) {
        while let Some(fan) = (0..FANS).find(|&f| self.top(f).is_some_and(|c| self.fits_home(c))) {
            let card = self.remove(fan, self.heights[fan] as usize - 1);
            self.home[card as usize / 13] += 1;
        }
    }

    fn won(&self) -> bool {
        self.home == [13; 4]
    }

    /// Lower looks closer to won.
    fn distance(&self) -> u32 {
        let mut score = 4 * (52 - self.home.iter().map(|&h| h as u32).sum::<u32>());
        for i in 0..FANS {
            let fan = self.fan(i);
            for (at, &card) in fan.iter().enumerate() {
                let below = &fan[..at];
                // A card on a lower one of its own suit has to find somewhere
                // else to go before that one can get home.
                let order = self.order(card);
                if below.iter().any(|&b| b / 13 == card / 13 && self.order(b) < order) {
                    score += 15;
                } else if below.iter().any(|&b| self.order(b) < order) {
                    score += 2;
                }
            }
        }
        score + 3 * self.redeals as u32 + 2 * self.merci as u32
    }

    /// Calls `visit` for every move. Returns whether the player is stuck: no
    /// move left but ones that could be taken straight back, so a player
    /// would redeal here.
    fn successors(&self, mut visit: impl FnMut(Position, Move)) -> bool {
        let mut emit = |mut next: Position, step: Move| {
            next.settle();
            visit(next, step);
        };
        // Mirrors `Rules::stacks`.
        let house = self.house;
        let stacks = |card: u8, below: u8| {
            let next = |a: u8, b: u8| (a % 13 + 1) % 13 == b % 13;
            card / 13 == below / 13
                && if house {
                    next(card, below) || next(below, card)
                } else {
                    next(card, below) && !below.is_multiple_of(13)
                }
        };
        let onto = |card: u8, skip: usize| {
            (0..FANS).filter(move |&f| f != skip && self.top(f).is_some_and(|t| stacks(card, t)))
        };

        // Stuck means no move but ones that could be taken straight back.
        let mut stuck = true;
        for from in 0..FANS {
            let Some(top) = self.top(from) else { continue };
            for to in onto(top, from) {
                let mut next = *self;
                next.remove(from, self.heights[from] as usize - 1);
                stuck &= next.top(from).is_some_and(|under| stacks(top, under));
                next.push(to, top);
                emit(next, Move::Play { card: Card(top), to: Pile::Fan(to) });
            }
        }

        if self.merci {
            for from in 0..FANS {
                for index in 0..(self.heights[from] as usize).saturating_sub(1) {
                    let mut without = *self;
                    let card = without.remove(from, index);
                    without.merci = false;
                    let play = |to| Move::Play { card: Card(card), to };
                    if self.fits_home(card) {
                        let mut next = without;
                        next.home[card as usize / 13] += 1;
                        emit(next, play(Pile::Foundation(card as usize / 13)));
                    }
                    for to in onto(card, from) {
                        let mut next = without;
                        next.push(to, card);
                        emit(next, play(Pile::Fan(to)));
                    }
                    let mut next = without;
                    next.push(from, card);
                    emit(next, play(Pile::Fan(from)));
                }
            }
        }

        stuck
    }
}

pub fn solve(game: &Game) -> Outcome {
    let start = Position::new(game);
    if start.won() {
        return Outcome::Solved(Vec::new());
    }
    let mut seen = HashSet::from([start.key()]);
    let mut nodes = vec![Node { position: start, parent: 0, step: None, depth: 0 }];
    // Highest first: lowest score, then the most recently found.
    let mut queue = BinaryHeap::from([(0i64, 0u32)]);
    let mut winner = None;
    // The best place to redeal from: most cards home, then fewest moves.
    let mut redeal_from: Option<(u32, u32, u32)> = None;
    let path = |nodes: &[Node], mut at: u32| {
        let mut moves = Vec::new();
        while let Some(step) = nodes[at as usize].step {
            moves.push(step);
            at = nodes[at as usize].parent;
        }
        moves.reverse();
        moves
    };

    while let Some((_, at)) = queue.pop() {
        let node = &nodes[at as usize];
        let (position, depth) = (node.position, node.depth);
        let stuck = position.successors(|next, step| {
            if winner.is_some() || !seen.insert(next.key()) {
                return;
            }
            let id = nodes.len() as u32;
            nodes.push(Node { position: next, parent: at, step: Some(step), depth: depth + 1 });
            queue.push((-(next.distance() as i64 * 2 + depth as i64 + 1), id));
            if next.won() {
                winner = Some(id);
            }
        });
        if let Some(id) = winner {
            return Outcome::Solved(path(&nodes, id));
        }
        if stuck && position.redeals > 0 {
            let home = position.home.iter().map(|&h| h as u32).sum::<u32>();
            if redeal_from.is_none_or(|(h, d, _)| (home, std::cmp::Reverse(depth)) > (h, std::cmp::Reverse(d))) {
                redeal_from = Some((home, depth, at));
            }
        }
        if nodes.len() > LIMIT {
            break;
        }
    }
    let exhausted = queue.is_empty();
    match redeal_from {
        Some((_, _, at)) => {
            let mut moves = path(&nodes, at);
            moves.push(Move::Redeal);
            Outcome::Redeal(moves)
        }
        // Cards that only shuttle to and fro, with nowhere to settle.
        None if start.redeals > 0 && exhausted => Outcome::Redeal(vec![Move::Redeal]),
        None if exhausted => Outcome::Impossible,
        None => Outcome::Unknown,
    }
}

/// Follow the hints from here to the end of the game, as a player pressing H
/// and making each suggested move would. Returns the moves if they win.
#[cfg(test)]
pub fn follow(game: &Game) -> Option<Vec<Move>> {
    let mut game = game.clone();
    let mut line = Vec::new();
    loop {
        let (moves, done) = match solve(&game) {
            Outcome::Solved(moves) => (moves, true),
            Outcome::Redeal(moves) => (moves, false),
            Outcome::Impossible | Outcome::Unknown => return None,
        };
        for step in moves {
            assert!(
                step != Move::Redeal || !game.can_play(),
                "deal {} redeals with moves left",
                game.number
            );
            assert!(game.apply(step).is_some(), "illegal {step:?} in deal {}", game.number);
            line.push(step);
        }
        if done {
            assert!(game.is_won(), "deal {} not won", game.number);
            return Some(line);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hints_win_under_the_standard_rules() {
        follow_many(Rules::Aces);
    }

    #[test]
    fn hints_win_under_the_house_rules() {
        follow_many(Rules::House);
    }

    /// Follow the hints through many games. `follow` checks every move against
    /// the real rules, and that each win really is one.
    fn follow_many(rules: Rules) {
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let numbers: Vec<u32> = (0..400).map(|i| 1 + i * 250).collect();
        let mut results = Vec::new();
        std::thread::scope(|scope| {
            let workers: Vec<_> = numbers
                .chunks(numbers.len().div_ceil(threads))
                .map(|chunk| {
                    scope.spawn(move || {
                        let play = |&number: &u32| {
                            let clock = std::time::Instant::now();
                            let won = follow(&Game::deal(number, rules)).is_some();
                            (won, clock.elapsed().as_secs_f64())
                        };
                        chunk.iter().map(play).collect::<Vec<_>>()
                    })
                })
                .collect();
            for worker in workers {
                results.extend(worker.join().unwrap());
            }
        });
        let won = results.iter().filter(|r| r.0).count();
        let slowest = results.iter().map(|r| r.1).fold(0.0, f64::max);
        let total: f64 = results.iter().map(|r| r.1).sum();
        println!(
            "{rules:?}: won {won} of {}, slowest game {slowest:.2}s, mean {:.3}s",
            results.len(),
            total / results.len() as f64,
        );
        assert!(won > numbers.len() / 3);
    }

    #[test]
    fn hints_redeal_once_the_deal_is_played_out() {
        let game = Game::deal(3614, Rules::Aces);
        let Outcome::Redeal(moves) = solve(&game) else { panic!("no win in the first deal") };
        assert_eq!(moves.last(), Some(&Move::Redeal));
        assert!(moves.len() > 1, "plays the deal out first");
    }

    #[test]
    fn dead_positions_are_recognised() {
        // Each fan holds a suit with its ace buried under the king.
        let mut game = Game::deal(1, Rules::Aces);
        game.foundations = Default::default();
        game.fans = Default::default();
        for suit in 0..4u8 {
            game.fans[suit as usize] = (0..13).map(|r| Card(suit * 13 + r)).collect();
        }
        game.redeals_left = 0;
        game.merci_used = true;
        assert!(game.is_valid());
        assert!(!game.can_play());
        assert_eq!(solve(&game), Outcome::Impossible);
    }

    #[test]
    fn a_single_merci_can_save_the_game() {
        let mut game = Game::deal(1, Rules::Aces);
        game.foundations = Default::default();
        game.fans = Default::default();
        for suit in 0..4u8 {
            // Ace buried under the rest of its suit, in order; pulling it
            // out lets every card follow it home.
            let mut fan: Vec<Card> = (1..13).rev().map(|r| Card(suit * 13 + r)).collect();
            fan.insert(if suit == 0 { 0 } else { fan.len() }, Card(suit * 13));
            game.fans[suit as usize] = fan;
        }
        game.redeals_left = 0;
        let Outcome::Solved(moves) = solve(&game) else { panic!("should be solvable") };
        assert_eq!(moves.len(), 1);
    }
}

