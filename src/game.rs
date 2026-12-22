//! La Belle Lucie rules. Knows nothing about drawing or input.
//!
//! The 52 cards are dealt face up into fans of three. Only the top card of a
//! fan moves, onto the next higher card of its suit or home to its foundation.
//! Twice the fans may be gathered, shuffled and dealt again in threes, and
//! after the last deal one covered card may be pulled out: the merci.
//!
//! The foundations start either with the aces, or, as some families play it,
//! with the rank of the card left over after the fans of three are dealt.

use serde::{Deserialize, Serialize};

pub const FANS: usize = 18;
pub const REDEALS: u8 = 2;
pub const LAST_DEAL: u32 = 100_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, Serialize, Deserialize)]
pub struct Card(pub u8);

impl Card {
    /// 0 = ace … 12 = king.
    pub fn rank(self) -> u8 {
        self.0 % 13
    }
    /// 0 = spades, 1 = hearts, 2 = clubs, 3 = diamonds.
    pub fn suit(self) -> u8 {
        self.0 / 13
    }
    pub fn is_red(self) -> bool {
        self.suit() % 2 == 1
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash, Serialize, Deserialize)]
pub enum Rules {
    /// The classic game: the foundations start with the aces, and a card goes
    /// on the next higher card of its suit in the fans.
    #[default]
    Aces,
    /// The Roed house rules. The card left over after seventeen fans of three
    /// goes home first and sets the starting rank for every suit, which runs on
    /// from king to ace. In the fans a card goes on the next higher or the next
    /// lower card of its suit, and kings and aces are neighbours. No merci.
    #[serde(alias = "Leftover")]
    House,
}

impl Rules {
    pub fn name(self) -> &'static str {
        match self {
            Rules::Aces => "Standard rules",
            Rules::House => "Roed house rules",
        }
    }

    /// Whether `card` may be placed on `below` in a fan.
    pub fn stacks(self, card: Card, below: Card) -> bool {
        let next = |a: Card, b: Card| (a.rank() + 1) % 13 == b.rank();
        card.suit() == below.suit()
            && match self {
                Rules::Aces => next(card, below) && below.rank() != 0,
                Rules::House => next(card, below) || next(below, card),
            }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Pile {
    Foundation(usize),
    Fan(usize),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Move {
    Play { card: Card, to: Pile },
    Redeal,
}

/// SplitMix64.
pub fn random_step(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Shuffles cards, given in ascending order, the same way every time for a
/// deal number and round (0 for the first deal), so restarts and the solver
/// see the same redeals as the player.
pub fn shuffle(number: u32, round: u8, cards: &mut [Card]) {
    let mut state = (number as u64) << 8 | round as u64;
    for i in (1..cards.len()).rev() {
        let j = (random_step(&mut state) % (i as u64 + 1)) as usize;
        cards.swap(i, j);
    }
}

/// Lays the cards out in threes; the last fan gets whatever is left over.
pub fn deal_fans(cards: &[Card]) -> [Vec<Card>; FANS] {
    let mut fans: [Vec<Card>; FANS] = Default::default();
    for (fan, three) in fans.iter_mut().zip(cards.chunks(3)) {
        fan.extend_from_slice(three);
    }
    fans
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Game {
    pub number: u32,
    #[serde(default)]
    pub rules: Rules,
    /// The rank every foundation starts with: 0 for aces.
    #[serde(default)]
    pub base: u8,
    /// Indexed by suit.
    pub foundations: [Vec<Card>; 4],
    pub fans: [Vec<Card>; FANS],
    pub redeals_left: u8,
    pub merci_used: bool,
}

impl Game {
    /// Deal a numbered game. Cards that fit their foundations go straight home.
    /// Both rules deal the same cards, so a number is the same deal in each.
    pub fn deal(number: u32, rules: Rules) -> Self {
        let mut deck: Vec<Card> = (0..52).map(Card).collect();
        shuffle(number, 0, &mut deck);
        let mut game = Game {
            number,
            rules,
            base: 0,
            foundations: Default::default(),
            fans: deal_fans(&deck),
            redeals_left: REDEALS,
            merci_used: false,
        };
        if rules == Rules::House {
            let leftover = game.fans[FANS - 1].pop().expect("52 cards leave one over");
            game.base = leftover.rank();
            game.foundations[leftover.suit() as usize].push(leftover);
        }
        game.settle();
        game
    }

    /// How far into its foundation a card comes: 0 for the first, 12 for the last.
    pub fn order(&self, card: Card) -> u8 {
        (card.rank() + 13 - self.base) % 13
    }

    pub fn fits_home(&self, card: Card) -> bool {
        self.order(card) as usize == self.foundations[card.suit() as usize].len()
    }

    pub fn cards(&self, pile: Pile) -> &[Card] {
        match pile {
            Pile::Foundation(i) => &self.foundations[i],
            Pile::Fan(i) => &self.fans[i],
        }
    }

    pub fn piles() -> impl Iterator<Item = Pile> {
        (0..4).map(Pile::Foundation).chain((0..FANS).map(Pile::Fan))
    }

    pub fn locate(&self, card: Card) -> (Pile, usize) {
        Self::piles()
            .find_map(|p| Some((p, self.cards(p).iter().position(|&c| c == card)?)))
            .expect("every card is always in some pile")
    }

    /// The one covered card may be pulled out once the last deal is in play.
    /// The house rules have no merci.
    pub fn merci_available(&self) -> bool {
        self.rules == Rules::Aces && self.redeals_left == 0 && !self.merci_used
    }

    /// Whether the player may pick this card up at all.
    pub fn is_movable(&self, card: Card) -> bool {
        match self.locate(card) {
            (Pile::Fan(f), index) => index + 1 == self.fans[f].len() || self.merci_available(),
            (Pile::Foundation(_), _) => false,
        }
    }

    pub fn can_move(&self, card: Card, to: Pile) -> bool {
        let (Pile::Fan(from), index) = self.locate(card) else {
            return false;
        };
        let top = index + 1 == self.fans[from].len();
        if !top && !self.merci_available() {
            return false;
        }
        match to {
            Pile::Foundation(i) => card.suit() as usize == i && self.fits_home(card),
            // The merci may simply bring a card to the top of its own fan.
            Pile::Fan(i) if i == from => !top,
            Pile::Fan(i) => {
                self.fans[i].last().is_some_and(|&below| self.rules.stacks(card, below))
            }
        }
    }

    /// Make a move, then send home every card that fits. Nothing in a fan can
    /// ever need a card that fits its foundation, so that is always safe.
    /// Returns the cards sent home in order, or `None` if the move is illegal.
    pub fn play(&mut self, card: Card, to: Pile) -> Option<Vec<Card>> {
        if !self.can_move(card, to) {
            return None;
        }
        let (Pile::Fan(from), index) = self.locate(card) else { unreachable!() };
        if index + 1 != self.fans[from].len() {
            self.merci_used = true;
        }
        self.fans[from].remove(index);
        match to {
            Pile::Foundation(i) => self.foundations[i].push(card),
            Pile::Fan(i) => self.fans[i].push(card),
        }
        Some(self.settle())
    }

    /// Gather the fans, shuffle them and deal them again in threes.
    pub fn redeal(&mut self) -> Option<Vec<Card>> {
        if self.redeals_left == 0 {
            return None;
        }
        self.redeals_left -= 1;
        let mut cards: Vec<Card> = self.fans.iter().flatten().copied().collect();
        cards.sort_by_key(|c| c.0);
        shuffle(self.number, REDEALS - self.redeals_left, &mut cards);
        self.fans = deal_fans(&cards);
        Some(self.settle())
    }

    #[cfg(test)]
    pub fn apply(&mut self, step: Move) -> Option<Vec<Card>> {
        match step {
            Move::Play { card, to } => self.play(card, to),
            Move::Redeal => self.redeal(),
        }
    }

    fn settle(&mut self) -> Vec<Card> {
        let mut sent = Vec::new();
        loop {
            let ready = self
                .fans
                .iter()
                .enumerate()
                .filter_map(|(i, fan)| Some((i, *fan.last()?)))
                .filter(|&(_, c)| self.fits_home(c))
                .min_by_key(|&(_, c)| self.order(c));
            let Some((i, card)) = ready else { return sent };
            self.fans[i].pop();
            self.foundations[card.suit() as usize].push(card);
            sent.push(card);
        }
    }

    /// Where a single click should send this card.
    pub fn best_target(&self, card: Card) -> Option<Pile> {
        let (from, _) = self.locate(card);
        std::iter::once(Pile::Foundation(card.suit() as usize))
            .chain((0..FANS).map(Pile::Fan).filter(|&p| p != from))
            .chain(std::iter::once(from))
            .find(|&to| self.can_move(card, to))
    }

    /// Whether any card can make a move that gets somewhere, leaving redeals
    /// aside. Under the house rules a card can shuttle between its two
    /// neighbours; a move that could simply be taken back does not count.
    pub fn can_play(&self) -> bool {
        self.fans.iter().any(|fan| {
            fan.iter().enumerate().any(|(i, &card)| {
                let top = i + 1 == fan.len();
                let back = top && i > 0 && self.rules.stacks(card, fan[i - 1]);
                Self::piles().any(|to| self.can_move(card, to) && !(back && matches!(to, Pile::Fan(_))))
            })
        })
    }

    pub fn is_won(&self) -> bool {
        self.foundations.iter().all(|f| f.len() == 13)
    }

    /// Guards against a damaged save file: exactly one of each card.
    pub fn is_valid(&self) -> bool {
        let mut seen = [false; 52];
        for card in Self::piles().flat_map(|p| self.cards(p)) {
            match seen.get_mut(card.0 as usize) {
                Some(s) if !*s => *s = true,
                _ => return false,
            }
        }
        seen.iter().all(|&s| s)
            && self.redeals_left <= REDEALS
            && self.base < 13
            && (self.base == 0 || self.rules == Rules::House)
            && self.foundations.iter().enumerate().all(|(s, f)| {
                f.iter().enumerate().all(|(i, &c)| c.suit() as usize == s && self.order(c) as usize == i)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: u8 = 0;
    const H: u8 = 1;
    const C: u8 = 2;

    fn card(suit: u8, rank: u8) -> Card {
        Card(suit * 13 + rank - 1)
    }

    fn empty() -> Game {
        Game {
            number: 1,
            rules: Rules::Aces,
            base: 0,
            foundations: Default::default(),
            fans: Default::default(),
            redeals_left: REDEALS,
            merci_used: false,
        }
    }

    #[test]
    fn deals_are_fixed_by_their_number() {
        let game = Game::deal(1, Rules::Aces);
        assert!(game.is_valid());
        assert_eq!(game, Game::deal(1, Rules::Aces));
        assert_ne!(game.fans, Game::deal(2, Rules::Aces).fans);
        let mut raw: Vec<Card> = (0..52).map(Card).collect();
        shuffle(1, 0, &mut raw);
        let sizes = deal_fans(&raw).map(|f| f.len());
        assert_eq!(sizes, [3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 1]);
    }

    #[test]
    fn cards_build_down_in_suit_and_only_from_the_top() {
        let mut g = empty();
        g.fans[0] = vec![card(S, 9), card(H, 7)];
        g.fans[1] = vec![card(H, 8)];
        g.fans[2] = vec![card(C, 8), card(S, 2)];
        assert!(g.can_move(card(H, 7), Pile::Fan(1)));
        assert!(!g.can_move(card(S, 9), Pile::Fan(1)), "covered");
        assert!(!g.can_move(card(C, 8), Pile::Fan(0)), "covered, and wrong suit");
        assert!(!g.can_move(card(S, 2), Pile::Fan(3)), "empty fans stay empty");
        let aces = Rules::Aces;
        assert!(aces.stacks(card(C, 7), card(C, 8)));
        assert!(!aces.stacks(card(C, 7), card(S, 8)));
        assert!(!aces.stacks(card(H, 13), card(H, 1)), "no going round the corner");
        assert!(!aces.stacks(card(H, 13), card(C, 1)));
    }

    #[test]
    fn cards_that_fit_go_home_by_themselves() {
        let mut g = empty();
        g.fans[0] = vec![card(S, 2), card(H, 5)];
        g.fans[1] = vec![card(H, 6), card(S, 1)];
        let sent = g.settle();
        assert_eq!(sent, [card(S, 1)]);
        let sent = g.play(card(H, 5), Pile::Fan(1)).unwrap();
        assert_eq!(sent, [card(S, 2)]);
        assert!(g.fans[0].is_empty());
    }

    #[test]
    fn two_redeals_then_one_merci() {
        let mut g = Game::deal(7, Rules::Aces);
        let before: Vec<Card> = g.fans.iter().flatten().copied().collect();
        assert!(!g.merci_available());
        assert!(g.redeal().is_some());
        assert!(g.redeal().is_some());
        assert!(g.redeal().is_none());
        assert!(g.is_valid());
        assert!(g.fans.iter().all(|f| f.len() <= 3));
        assert_ne!(before, g.fans.iter().flatten().copied().collect::<Vec<_>>());

        assert!(g.merci_available());
        let (fan, covered) = (0..FANS)
            .find_map(|f| Some((f, *g.fans[f].first().filter(|_| g.fans[f].len() > 1)?)))
            .unwrap();
        assert!(g.is_movable(covered));
        assert!(g.best_target(covered).is_some());
        assert!(g.play(covered, Pile::Fan(fan)).is_some());
        assert!(g.merci_used && !g.merci_available());
        let covered = *g.fans.iter().find(|f| f.len() > 1).unwrap().first().unwrap();
        assert!(!g.is_movable(covered), "only one merci");
    }

    #[test]
    fn redeals_depend_only_on_which_cards_are_left() {
        let mut a = Game::deal(3, Rules::Aces);
        let mut b = a.clone();
        b.fans.reverse();
        a.redeal();
        b.redeal();
        assert_eq!(a.fans, b.fans);
    }

    #[test]
    fn house_rules_start_at_the_leftover_card_and_build_both_ways() {
        let aces = Game::deal(3614, Rules::Aces);
        let game = Game::deal(3614, Rules::House);
        assert!(game.is_valid());
        let leftover = aces.fans[FANS - 1][0];
        assert_eq!(leftover.rank(), 9, "game 3614 has a 10 left over");
        assert_eq!(game.base, 9);
        assert_eq!(game.foundations[leftover.suit() as usize][0], leftover);
        assert!(game.fans[FANS - 1].is_empty());

        let mut g = empty();
        g.rules = Rules::House;
        g.base = 9;
        g.foundations[S as usize] = vec![card(S, 10), card(S, 11), card(S, 12)];
        g.fans[0] = vec![card(H, 5), card(S, 13)];
        g.fans[1] = vec![card(C, 5), card(H, 1)];
        g.fans[2] = vec![card(C, 2), card(H, 13)];
        assert_eq!(g.settle(), [card(S, 13)], "the king follows the queen home");
        assert!(g.can_move(card(H, 13), Pile::Fan(1)), "round the corner from king to ace");
        assert!(g.rules.stacks(card(C, 5), card(C, 4)), "upwards too");
        assert!(g.rules.stacks(card(H, 1), card(H, 13)));
        assert!(!g.rules.stacks(card(C, 5), card(S, 4)));
        assert!(!g.rules.stacks(card(C, 5), card(C, 7)));
        assert!(!g.can_move(card(H, 13), Pile::Foundation(H as usize)));
        g.rules = Rules::Aces;
        assert!(!g.can_move(card(H, 13), Pile::Fan(1)));
    }

    #[test]
    fn house_rules_have_no_merci() {
        let mut g = Game::deal(7, Rules::House);
        g.redeal();
        g.redeal();
        assert!(!g.merci_available());
        let covered = *g.fans.iter().find(|f| f.len() > 1).unwrap().first().unwrap();
        assert!(!g.is_movable(covered));
    }
}
