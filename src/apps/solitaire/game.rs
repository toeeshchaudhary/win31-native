//! Klondike rules, drawing one card at a time.

use crate::apps::rng::Rng;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Card {
    /// Ace is 1, king is 13.
    pub rank: u8,
    /// Clubs, diamonds, hearts, spades.
    pub suit: u8,
    pub up: bool,
}

impl Card {
    pub fn is_red(self) -> bool {
        matches!(self.suit, 1 | 2)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pile {
    Stock,
    Waste,
    Foundation(usize),
    Tableau(usize),
}

#[derive(Clone)]
pub struct Game {
    stock: Vec<Card>,
    waste: Vec<Card>,
    foundations: [Vec<Card>; 4],
    tableau: [Vec<Card>; 7],
    pub score: i32,
}

fn deck() -> Vec<Card> {
    (0..4).flat_map(|suit| (1..=13).map(move |rank| Card { rank, suit, up: false })).collect()
}

impl Game {
    pub fn deal(rng: &mut Rng) -> Self {
        let mut stock = deck();
        rng.shuffle(&mut stock);
        let mut tableau: [Vec<Card>; 7] = Default::default();
        for (i, column) in tableau.iter_mut().enumerate() {
            *column = stock.split_off(stock.len() - i - 1);
            column[i].up = true;
        }
        Self { stock, waste: Vec::new(), foundations: Default::default(), tableau, score: 0 }
    }

    pub fn pile(&self, pile: Pile) -> &Vec<Card> {
        match pile {
            Pile::Stock => &self.stock,
            Pile::Waste => &self.waste,
            Pile::Foundation(i) => &self.foundations[i],
            Pile::Tableau(i) => &self.tableau[i],
        }
    }

    fn pile_mut(&mut self, pile: Pile) -> &mut Vec<Card> {
        match pile {
            Pile::Stock => &mut self.stock,
            Pile::Waste => &mut self.waste,
            Pile::Foundation(i) => &mut self.foundations[i],
            Pile::Tableau(i) => &mut self.tableau[i],
        }
    }

    /// Turns over the next card, or the whole waste once the stock is empty. Returns false if
    /// there are no cards left in either.
    pub fn draw(&mut self) -> bool {
        if let Some(card) = self.stock.pop() {
            self.waste.push(Card { up: true, ..card });
        } else if self.waste.is_empty() {
            return false;
        } else {
            let waste = std::mem::take(&mut self.waste);
            self.stock = waste.into_iter().rev().map(|c| Card { up: false, ..c }).collect();
            self.score = (self.score - 100).max(0);
        }
        true
    }

    /// Whether the cards from `index` to the top of a pile can be picked up.
    pub fn can_take(&self, from: Pile, index: usize) -> bool {
        let cards = self.pile(from);
        match from {
            Pile::Stock => false,
            Pile::Waste | Pile::Foundation(_) => index + 1 == cards.len(),
            // Face-up cards in a column are always in sequence.
            Pile::Tableau(_) => cards.get(index).is_some_and(|c| c.up),
        }
    }

    pub fn can_move(&self, from: Pile, index: usize, to: Pile) -> bool {
        if from == to || !self.can_take(from, index) {
            return false;
        }
        let card = self.pile(from)[index];
        let single = index + 1 == self.pile(from).len();
        let top = self.pile(to).last();
        match to {
            Pile::Stock | Pile::Waste => false,
            Pile::Foundation(_) => {
                single
                    && match top {
                        None => card.rank == 1,
                        Some(top) => top.suit == card.suit && top.rank + 1 == card.rank,
                    }
            }
            Pile::Tableau(_) => match top {
                None => card.rank == 13,
                Some(top) => top.up && top.is_red() != card.is_red() && card.rank + 1 == top.rank,
            },
        }
    }

    /// Moves cards if the rules allow it, turning up the card below them.
    pub fn try_move(&mut self, from: Pile, index: usize, to: Pile) -> bool {
        if !self.can_move(from, index, to) {
            return false;
        }
        let cards = self.pile_mut(from).split_off(index);
        self.pile_mut(to).extend(cards);
        self.score += match (from, to) {
            (Pile::Foundation(_), Pile::Tableau(_)) => -15,
            (Pile::Foundation(_), _) | (Pile::Tableau(_), Pile::Tableau(_)) => 0,
            (_, Pile::Foundation(_)) => 10,
            _ => 5,
        };
        if let Pile::Tableau(i) = from
            && let Some(card) = self.tableau[i].last_mut()
            && !card.up
        {
            card.up = true;
            self.score += 5;
        }
        self.score = self.score.max(0);
        true
    }

    /// The foundation that accepts the top card of a pile.
    pub fn foundation_for(&self, from: Pile) -> Option<Pile> {
        let index = self.pile(from).len().checked_sub(1)?;
        (0..4).map(Pile::Foundation).find(|to| self.can_move(from, index, *to))
    }

    pub fn won(&self) -> bool {
        self.foundations.iter().all(|f| f.len() == 13)
    }

    /// A finished game but for one king, for tests.
    #[cfg(test)]
    pub fn nearly_won() -> Self {
        let mut game = Self::deal(&mut Rng::new(0));
        let mut deck = deck();
        deck.iter_mut().for_each(|c| c.up = true);
        game.stock.clear();
        game.tableau = Default::default();
        game.foundations = std::array::from_fn(|i| deck[i * 13..(i + 1) * 13].to_vec());
        let king = game.foundations[3].pop();
        game.tableau[0].extend(king);
        game
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLUBS: u8 = 0;
    const DIAMONDS: u8 = 1;
    const HEARTS: u8 = 2;
    const SPADES: u8 = 3;

    fn card(rank: u8, suit: u8) -> Card {
        Card { rank, suit, up: true }
    }

    fn down(rank: u8, suit: u8) -> Card {
        Card { rank, suit, up: false }
    }

    fn empty() -> Game {
        Game {
            stock: Vec::new(),
            waste: Vec::new(),
            foundations: Default::default(),
            tableau: Default::default(),
            score: 0,
        }
    }

    fn all_cards(g: &Game) -> Vec<(u8, u8)> {
        let piles = g.foundations.iter().chain(&g.tableau).chain([&g.stock, &g.waste]);
        let mut cards: Vec<_> = piles.flatten().map(|c| (c.suit, c.rank)).collect();
        cards.sort();
        cards
    }

    #[test]
    fn deals_all_52_cards() {
        for seed in 0..20 {
            let g = Game::deal(&mut Rng::new(seed));
            let mut cards = all_cards(&g);
            cards.dedup();
            assert_eq!(cards.len(), 52);
            assert_eq!((g.stock.len(), g.waste.len()), (24, 0));
            for (i, column) in g.tableau.iter().enumerate() {
                assert_eq!(column.len(), i + 1);
                assert!(column.iter().enumerate().all(|(j, c)| c.up == (j == i)));
            }
        }
        let order = |seed| all_piles(&Game::deal(&mut Rng::new(seed)));
        assert_eq!(order(1), order(1));
        assert_ne!(order(1), order(2));
    }

    fn all_piles(g: &Game) -> Vec<Card> {
        g.tableau.concat()
    }

    #[test]
    fn tableau_moves() {
        let mut g = empty();
        g.tableau[0] = vec![down(2, CLUBS), card(9, SPADES), card(8, HEARTS)];
        g.tableau[1] = vec![card(10, DIAMONDS)];
        g.tableau[2] = vec![card(10, SPADES)];
        g.tableau[3] = vec![card(9, CLUBS)];
        let at = Pile::Tableau;
        assert!(!g.can_move(at(0), 0, at(1)), "face down");
        assert!(!g.can_move(at(0), 1, at(2)), "same colour");
        assert!(!g.can_move(at(0), 2, at(1)), "wrong rank");
        assert!(!g.can_move(at(0), 1, at(4)), "only kings on empty columns");
        assert!(!g.can_move(at(0), 1, at(0)) && !g.can_move(at(0), 9, at(1)));
        assert!(g.can_move(at(0), 2, at(3)));
        // The whole run moves and the card below is turned up.
        assert!(g.try_move(at(0), 1, at(1)));
        assert_eq!((g.tableau[0].as_slice(), g.score), (&[card(2, CLUBS)][..], 5));
        assert_eq!(g.tableau[1], [card(10, DIAMONDS), card(9, SPADES), card(8, HEARTS)]);
        g.tableau[5] = vec![card(13, HEARTS), card(12, CLUBS)];
        assert!(g.try_move(at(5), 0, at(6)));
        assert_eq!((g.tableau[5].len(), g.tableau[6].len()), (0, 2));
    }

    #[test]
    fn foundation_moves() {
        let mut g = empty();
        g.waste = vec![card(2, HEARTS), card(2, DIAMONDS), card(1, HEARTS)];
        g.tableau[0] = vec![card(3, CLUBS), card(2, HEARTS)];
        let (waste, home) = (Pile::Waste, Pile::Foundation(0));
        assert!(!g.can_move(waste, 1, home), "only the top card");
        assert_eq!(g.foundation_for(Pile::Tableau(0)), None);
        assert!(g.try_move(waste, 2, home));
        assert!(!g.can_move(waste, 1, home), "wrong suit");
        assert!(!g.can_move(Pile::Tableau(0), 0, home), "not on top");
        assert_eq!(g.foundation_for(Pile::Tableau(0)), Some(home));
        assert!(g.try_move(Pile::Tableau(0), 1, home));
        assert_eq!(g.score, 20);
        // And back again, at a price.
        assert!(g.try_move(home, 1, Pile::Tableau(0)));
        assert_eq!(g.score, 5);
        assert!(!g.can_move(home, 0, Pile::Stock) && !g.can_move(home, 0, waste));
    }

    #[test]
    fn stock_goes_round() {
        let mut g = Game::deal(&mut Rng::new(7));
        let before = g.stock.clone();
        for _ in 0..24 {
            assert!(g.draw());
        }
        assert!(g.stock.is_empty() && g.waste.iter().all(|c| c.up));
        assert!(!g.can_take(Pile::Waste, 0) && g.can_take(Pile::Waste, 23));
        assert!(g.draw());
        assert_eq!((g.stock.as_slice(), g.waste.len()), (before.as_slice(), 0));
        assert!(!empty().draw());
    }

    #[test]
    fn winning() {
        let mut g = Game::nearly_won();
        assert_eq!(all_cards(&g).len(), 52);
        assert!(!g.won());
        let home = g.foundation_for(Pile::Tableau(0)).unwrap();
        assert!(g.try_move(Pile::Tableau(0), 0, home));
        assert!(g.won());
    }

    #[test]
    fn random_play_never_loses_a_card() {
        let mut rng = Rng::new(3);
        let mut g = Game::deal(&mut rng);
        let all = all_cards(&g);
        let piles: Vec<Pile> = (0..7)
            .map(Pile::Tableau)
            .chain((0..4).map(Pile::Foundation))
            .chain([Pile::Waste, Pile::Stock])
            .collect();
        for _ in 0..20_000 {
            let (from, to) = (piles[rng.below(13)], piles[rng.below(13)]);
            let index = rng.below(g.pile(from).len() + 1);
            if !g.try_move(from, index, to) && rng.below(20) == 0 {
                g.draw();
            }
        }
        assert_eq!(all_cards(&g), all);
        assert!(g.tableau.iter().all(|c| c.last().is_none_or(|c| c.up)));
    }
}
